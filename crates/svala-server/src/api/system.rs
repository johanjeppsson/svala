//! Server information, settings, background jobs and reports.

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::AppState;
use super::auth::AdminUser;
use super::error::{ApiError, ApiResult, ErrorCode, Problem};
use crate::plan::{self, Mode};
use crate::{db, report, subs};

/// Basic server information.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ServerInfo {
    #[schema(example = "Svala")]
    pub name: String,
    /// Server version.
    pub version: String,
    /// Major API version served under `/api/<api_version>`.
    #[schema(example = "v1")]
    pub api_version: String,
    /// True on a fresh server: create the first admin with `POST /setup`.
    pub setup_required: bool,
}

/// Basic server information. Useful for clients to check they're talking to a Svala server.
#[utoipa::path(get, path = "/api/v1/system/info", operation_id = "getServerInfo", tag = "system", responses((status = 200, body = ServerInfo)))]
pub async fn info(State(s): State<AppState>) -> ApiResult<Json<ServerInfo>> {
    Ok(Json(ServerInfo {
        name: "Svala".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: "v1".into(),
        setup_required: crate::accounts::user_count(&s.pool).await? == 0,
    }))
}

/// Server settings. All fields are present in responses.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Settings {
    /// Pre-extract embedded subtitles in the background (default: true).
    pub background_subtitle_extraction: bool,
    /// Minutes between automatic rescans of all libraries; 0 turns them off (default: 60).
    /// Network shares don't report file changes, so this is how new files are found.
    pub library_scan_interval_minutes: u32,
    /// Most full (video) transcodes at once. Each can keep a CPU core or more busy; further
    /// playback that needs one is refused until one ends. 0 means only direct play, remux and
    /// audio conversion. Lowering it doesn't stop running streams.
    pub max_transcodes: u32,
    /// Most remux / audio-only conversions at once. These are light: mostly reading and repackaging.
    pub max_remux: u32,
    /// Use titles, plots and ids from NFO files next to the media (default: true). Off means
    /// names come from file and folder names only (and, once identified, from the metadata
    /// provider). Applies immediately, without a rescan.
    pub use_nfo_metadata: bool,
    /// Whether a TMDB access token is set. The token itself is never returned.
    pub tmdb_token_set: bool,
    /// Language for titles and plots from TMDB, e.g. `en-US` or `sv-SE`.
    pub metadata_language: String,
}

/// Partial settings update: only fields present are changed.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsPatch {
    pub background_subtitle_extraction: Option<bool>,
    /// 0–10080 (one week).
    pub library_scan_interval_minutes: Option<u32>,
    /// 0–16.
    pub max_transcodes: Option<u32>,
    /// 1–64.
    pub max_remux: Option<u32>,
    pub use_nfo_metadata: Option<bool>,
    /// TMDB "API Read Access Token" (from themoviedb.org → Settings → API). Checked with TMDB
    /// before saving; an empty string removes it. Setting one starts identifying all libraries.
    pub tmdb_token: Option<String>,
    /// e.g. `en-US`. Changing it re-fetches metadata for everything identified.
    pub metadata_language: Option<String>,
}

/// Get server settings.
#[utoipa::path(
    get, path = "/api/v1/system/settings", operation_id = "getSettings", tag = "system",
    security(("bearer" = []), ("cookie" = [])),
    responses(
        (status = 200, body = Settings),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_settings(
    State(s): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<Settings>> {
    Ok(Json(Settings {
        background_subtitle_extraction: s.subs.background_enabled(),
        library_scan_interval_minutes: crate::jobs::scan_interval_minutes(&s.pool).await?,
        max_transcodes: s.limits.transcode.max() as u32,
        max_remux: s.limits.remux.max() as u32,
        use_nfo_metadata: db::use_nfo(&s.pool).await?,
        tmdb_token_set: db::get_setting::<String>(&s.pool, crate::identify::SETTING_TOKEN)
            .await?
            .is_some_and(|t| !t.is_empty()),
        metadata_language: db::get_setting(&s.pool, crate::identify::SETTING_LANGUAGE)
            .await?
            .unwrap_or_else(|| crate::identify::DEFAULT_LANGUAGE.into()),
    }))
}

/// Change server settings. Changes apply immediately and persist across restarts.
#[utoipa::path(
    patch, path = "/api/v1/system/settings", operation_id = "updateSettings", tag = "system",
    security(("bearer" = []), ("cookie" = [])),
    request_body = SettingsPatch,
    responses(
        (status = 200, body = Settings),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn patch_settings(
    State(s): State<AppState>,
    admin: AdminUser,
    Json(patch): Json<SettingsPatch>,
) -> ApiResult<Json<Settings>> {
    if let Some(m) = patch.library_scan_interval_minutes {
        if m > 7 * 24 * 60 {
            return Err(ApiError::bad_request(
                "library_scan_interval_minutes must be 0–10080.",
            ));
        }
        db::set_setting(&s.pool, crate::jobs::SETTING_SCAN_INTERVAL, &m).await?;
    }
    use crate::stream::{
        MAX_REMUX_LIMIT, MAX_TRANSCODES_LIMIT, SETTING_MAX_REMUX, SETTING_MAX_TRANSCODES,
    };
    if patch
        .max_transcodes
        .is_some_and(|n| n > MAX_TRANSCODES_LIMIT)
    {
        return Err(ApiError::bad_request(format!(
            "max_transcodes must be 0–{MAX_TRANSCODES_LIMIT}."
        )));
    }
    if patch
        .max_remux
        .is_some_and(|n| n == 0 || n > MAX_REMUX_LIMIT)
    {
        return Err(ApiError::bad_request(format!(
            "max_remux must be 1–{MAX_REMUX_LIMIT}."
        )));
    }
    let language_ok = |l: &str| {
        let b = l.as_bytes();
        (b.len() == 2 || b.len() == 5 && b[2] == b'-' && b[3..].iter().all(u8::is_ascii_uppercase))
            && b[..2].iter().all(u8::is_ascii_lowercase)
    };
    if let Some(l) = &patch.metadata_language
        && !language_ok(l)
    {
        return Err(ApiError::bad_request(
            "metadata_language must look like `en` or `en-US`.",
        ));
    }
    use crate::identify::{SETTING_LANGUAGE, SETTING_TOKEN};
    let mut identify_all = None;
    if let Some(token) = patch.tmdb_token.as_deref().map(str::trim) {
        if token.is_empty() {
            db::set_setting(&s.pool, SETTING_TOKEN, &"").await?;
            tracing::info!("TMDB access token removed");
        } else {
            let c = crate::tmdb::Client::new(s.jobs.identify.endpoints.clone(), token, "en-US")
                .map_err(|e| ApiError::bad_request(e.to_string()))?;
            c.check().await.map_err(|e| match e {
                crate::tmdb::Error::BadToken => ApiError::new(
                    ErrorCode::InvalidToken,
                    "TMDB rejected this access token. Use the \"API Read Access Token\", not the API key.",
                ),
                e => ApiError::new(ErrorCode::ProviderUnavailable, format!("Couldn't check the token: {e}")),
            })?;
            db::set_setting(&s.pool, SETTING_TOKEN, &token).await?;
            tracing::info!("TMDB access token set");
            identify_all = Some(false);
        }
    }
    if let Some(l) = &patch.metadata_language {
        let old: Option<String> = db::get_setting(&s.pool, SETTING_LANGUAGE).await?;
        if old.as_deref().unwrap_or(crate::identify::DEFAULT_LANGUAGE) != l {
            db::set_setting(&s.pool, SETTING_LANGUAGE, l).await?;
            identify_all = Some(true);
        }
    }
    if let Some(refresh) = identify_all
        && crate::identify::client(&s.pool, &s.jobs.identify)
            .await?
            .is_some()
    {
        for lib in db::libraries(&s.pool, db::Access::ALL).await? {
            s.jobs.enqueue_identify(lib.id, "manual", refresh).await?;
        }
    }
    if let Some(n) = patch.max_transcodes {
        db::set_setting(&s.pool, SETTING_MAX_TRANSCODES, &n).await?;
        s.limits.transcode.set_max(n as usize);
    }
    if let Some(n) = patch.max_remux {
        db::set_setting(&s.pool, SETTING_MAX_REMUX, &n).await?;
        s.limits.remux.set_max(n as usize);
    }
    if let Some(on) = patch.use_nfo_metadata {
        db::set_setting(&s.pool, db::SETTING_USE_NFO, &on).await?;
        db::refresh_display(&s.pool, on).await?;
        tracing::info!(on, "NFO metadata switched");
    }
    if let Some(on) = patch.background_subtitle_extraction {
        db::set_setting(&s.pool, subs::SETTING_BACKGROUND, &on).await?;
        s.subs.set_background_enabled(on);
        tracing::info!(on, "background subtitle extraction switched");
    }
    get_settings(State(s), admin).await
}

/// Query for browsing server folders.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DirectoryQuery {
    /// Absolute folder path; defaults to `/`.
    pub path: Option<String>,
}

/// A subfolder.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct DirectoryEntry {
    pub name: String,
    /// Absolute path, to browse into or use as a library folder.
    pub path: String,
}

/// The subfolders of a folder on the server.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct DirectoryListing {
    /// The folder listed (absolute, with symlinks resolved).
    pub path: String,
    /// The folder above; null at `/`.
    pub parent: Option<String>,
    /// Subfolders sorted by name. Hidden folders and NAS system folders are left out.
    pub directories: Vec<DirectoryEntry>,
}

/// Browse folders on the server, e.g. to pick a library folder.
#[utoipa::path(
    get, path = "/api/v1/system/directories", operation_id = "browseDirectory", tag = "system",
    security(("bearer" = []), ("cookie" = [])),
    params(DirectoryQuery),
    responses(
        (status = 200, body = DirectoryListing),
        (status = 400, description = "Not an absolute path, or not a readable folder", body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn browse_directory(
    _admin: AdminUser,
    Query(q): Query<DirectoryQuery>,
) -> ApiResult<Json<DirectoryListing>> {
    let raw = q.path.unwrap_or_else(|| "/".into());
    if !raw.starts_with('/') {
        return Err(ApiError::bad_request("path must be absolute."));
    }
    let unreadable = || ApiError::bad_request(format!("{raw} isn't a readable folder."));
    let path = tokio::fs::canonicalize(&raw)
        .await
        .map_err(|_| unreadable())?;
    let mut rd = tokio::fs::read_dir(&path).await.map_err(|_| unreadable())?;
    let mut directories = vec![];
    while let Ok(Some(e)) = rd.next_entry().await {
        let name = e.file_name().to_string_lossy().into_owned();
        let lower = name.to_lowercase();
        if name.starts_with('.')
            || name.starts_with('@')
            || lower == "#recycle"
            || lower == "lost+found"
        {
            continue;
        }
        // Follows symlinks, so linked folders show up too.
        if tokio::fs::metadata(e.path())
            .await
            .is_ok_and(|m| m.is_dir())
        {
            directories.push(DirectoryEntry {
                path: e.path().to_string_lossy().into_owned(),
                name,
            });
        }
    }
    directories.sort_by_key(|d| d.name.to_lowercase());
    Ok(Json(DirectoryListing {
        parent: path.parent().map(|p| p.to_string_lossy().into_owned()),
        path: path.to_string_lossy().into_owned(),
        directories,
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReportQuery {
    /// Built-in client profile: `chrome` or `android-tv`.
    #[param(example = "chrome")]
    pub profile: String,
}

/// Number of items that would play in a given mode.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ModeCount {
    pub mode: Mode,
    pub count: usize,
}

/// Number of items not direct-played for a given reason.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CauseCount {
    pub mode: Mode,
    pub cause: String,
    pub count: usize,
}

/// How a client profile would play the whole library.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PlaybackReport {
    pub client: String,
    pub total_items: usize,
    /// Items that couldn't be analysed.
    pub unprobed_items: usize,
    pub modes: Vec<ModeCount>,
    /// Why items aren't direct-played, most common first.
    pub causes: Vec<CauseCount>,
}

/// Dry run: how would a client profile play the whole library, and why?
#[utoipa::path(
    get, path = "/api/v1/system/reports/playback", operation_id = "getPlaybackReport", tag = "system",
    security(("bearer" = []), ("cookie" = [])),
    params(ReportQuery),
    responses(
        (status = 200, body = PlaybackReport),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn playback_report(
    State(s): State<AppState>,
    _admin: AdminUser,
    Query(q): Query<ReportQuery>,
) -> ApiResult<Json<PlaybackReport>> {
    let caps = plan::builtin_profile(&q.profile).ok_or_else(|| {
        ApiError::bad_request(format!(
            "Unknown profile '{}'; use chrome or android-tv.",
            q.profile
        ))
    })?;
    let r = report::build(&s.pool, &caps).await?;
    let mut causes: Vec<CauseCount> = r
        .causes
        .into_iter()
        .filter(|((m, _), _)| *m != Mode::DirectPlay)
        .map(|((mode, cause), count)| CauseCount { mode, cause, count })
        .collect();
    causes.sort_by_key(|c| std::cmp::Reverse(c.count));
    Ok(Json(PlaybackReport {
        client: r.client,
        total_items: r.total,
        unprobed_items: r.unprobed,
        modes: r
            .modes
            .into_iter()
            .map(|(mode, count)| ModeCount { mode, count })
            .collect(),
        causes,
    }))
}
