//! Server information, settings, background jobs and reports.

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::AppState;
use super::auth::AdminUser;
use super::error::{ApiError, ApiResult, Problem};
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
}

/// Partial settings update: only fields present are changed.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsPatch {
    pub background_subtitle_extraction: Option<bool>,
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
pub async fn get_settings(State(s): State<AppState>, _admin: AdminUser) -> Json<Settings> {
    Json(Settings {
        background_subtitle_extraction: s.subs.background_enabled(),
    })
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
    if let Some(on) = patch.background_subtitle_extraction {
        db::set_setting(&s.pool, subs::SETTING_BACKGROUND, &on).await?;
        s.subs.set_background_enabled(on);
        tracing::info!(on, "background subtitle extraction switched");
    }
    Ok(get_settings(State(s), admin).await)
}

/// Progress of background subtitle extraction.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SubtitleExtractionJob {
    pub enabled: bool,
    /// Files queued in the current pass.
    pub total: usize,
    /// Files processed in the current pass.
    pub done: usize,
    pub failed: usize,
    /// Title of the file being processed, if any.
    pub current: Option<String>,
    /// Waiting because something is playing or a player needs another file's subtitles.
    pub paused: bool,
}

/// Active streams and their limits.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct StreamStatus {
    pub active_transcodes: usize,
    pub max_transcodes: usize,
    pub active_remuxes: usize,
    pub max_remuxes: usize,
    /// True when nothing is playing.
    pub idle: bool,
}

/// Background work and active streams.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Jobs {
    pub subtitle_extraction: SubtitleExtractionJob,
    pub streams: StreamStatus,
}

/// What the server is doing: background jobs and active streams.
#[utoipa::path(
    get, path = "/api/v1/system/jobs", operation_id = "getJobs", tag = "system",
    security(("bearer" = []), ("cookie" = [])),
    responses(
        (status = 200, body = Jobs),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn jobs(State(s): State<AppState>, _admin: AdminUser) -> Json<Jobs> {
    let p = s.subs.progress.lock().unwrap().clone();
    let l = &s.limits;
    Json(Jobs {
        subtitle_extraction: SubtitleExtractionJob {
            enabled: s.subs.background_enabled(),
            total: p.total,
            done: p.done,
            failed: p.failed,
            current: p.current,
            paused: p.paused_for_playback,
        },
        streams: StreamStatus {
            active_transcodes: l.transcode_max() - l.transcode.available_permits(),
            max_transcodes: l.transcode_max(),
            active_remuxes: l.remux_max() - l.remux.available_permits(),
            max_remuxes: l.remux_max(),
            idle: l.playback_idle(),
        },
    })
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
