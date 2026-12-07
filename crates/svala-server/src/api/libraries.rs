//! Libraries: listing for everyone, management for admins.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::auth::{AdminUser, CurrentUser, rfc3339};
use super::error::{ApiError, ApiResult, ErrorCode, Problem};
use super::jobs::{Job, job_response};
use super::library::ListQuery;
use super::{AppState, LibraryPage};
use crate::db::{self, Access, LibraryRow};

/// Kind of media in a library. Decides how folders and file names are interpreted.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LibraryKind {
    /// One folder per show, e.g. `Show (2020)/Season 01/Show.S01E02.mkv`.
    Tv,
    /// One file, or one folder, per movie, e.g. `Film (2001)/Film.2001.mkv`.
    Movies,
    /// Series and movies side by side: a folder with season folders or `S01E02`-named files is a
    /// series, any other video a movie.
    Mixed,
}

impl LibraryKind {
    fn from_db(s: &str) -> Self {
        match s {
            "tv" => LibraryKind::Tv,
            "mixed" => LibraryKind::Mixed,
            _ => LibraryKind::Movies,
        }
    }
    fn db(self) -> &'static str {
        match self {
            LibraryKind::Tv => "tv",
            LibraryKind::Movies => "movies",
            LibraryKind::Mixed => "mixed",
        }
    }
}

/// A media library: one folder on the server, scanned for videos.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Library {
    pub id: i64,
    pub name: String,
    pub kind: LibraryKind,
    /// Folder on the server.
    pub path: String,
    /// Language of titles and plots from TMDB, and of the titles searched for when identifying
    /// (e.g. `sv-SE` for a folder named in Swedish). Null: the server-wide `metadata_language`.
    pub metadata_language: Option<String>,
    /// Movies or episodes found.
    pub item_count: i64,
    /// RFC 3339 time the last successful scan finished (null if never).
    pub last_scanned_at: Option<String>,
    /// The scan job queued or running for this library, if any (see `GET /system/jobs/{id}`).
    pub active_scan_job_id: Option<i64>,
}

async fn library_responses(s: &AppState, rows: Vec<LibraryRow>) -> ApiResult<Vec<Library>> {
    let counts = db::library_item_counts(&s.pool).await?;
    let scans = s.jobs.last_scans().await?;
    Ok(rows
        .into_iter()
        .map(|l| Library {
            item_count: counts.get(&l.id).copied().unwrap_or(0),
            last_scanned_at: scans.get(&l.id).copied().map(rfc3339),
            active_scan_job_id: s.jobs.active_job_for(l.id),
            kind: LibraryKind::from_db(&l.kind),
            id: l.id,
            name: l.name,
            path: l.path,
            metadata_language: l.metadata_language,
        })
        .collect())
}

async fn library_response(s: &AppState, row: LibraryRow) -> ApiResult<Library> {
    Ok(library_responses(s, vec![row]).await?.remove(0))
}

async fn load(s: &AppState, id: i64, a: Access) -> ApiResult<LibraryRow> {
    db::library(&s.pool, id, a)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Library {id} does not exist.")))
}

fn validate_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(ApiError::bad_request("Library names are 1–60 characters."));
    }
    Ok(name.to_owned())
}

/// Libraries visible to the signed-in user.
#[utoipa::path(
    get, path = "/api/v1/libraries", tag = "library", operation_id = "listLibraries",
    security(("bearer" = []), ("cookie" = [])),
    params(ListQuery),
    responses(
        (status = 200, body = LibraryPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_libraries(
    State(s): State<AppState>,
    me: CurrentUser,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<LibraryPage>> {
    let p = q.params()?;
    let rows = db::libraries(&s.pool, me.access()).await?;
    let total = rows.len() as i64;
    let page: Vec<LibraryRow> = rows
        .into_iter()
        .skip(p.offset as usize)
        .take(p.limit as usize)
        .collect();
    Ok(Json(LibraryPage {
        items: library_responses(&s, page).await?,
        total,
    }))
}

/// Get a library.
#[utoipa::path(
    get, path = "/api/v1/libraries/{id}", tag = "library", operation_id = "getLibrary",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Library id")),
    responses(
        (status = 200, body = Library),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_library(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Library>> {
    let row = load(&s, id, me.access()).await?;
    Ok(Json(library_response(&s, row).await?))
}

/// New library.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateLibraryRequest {
    /// Absolute folder path on the server. Use `GET /system/directories` to browse.
    pub path: String,
    pub kind: LibraryKind,
    /// Defaults to the folder name.
    pub name: Option<String>,
    /// Defaults to null: the server-wide setting.
    pub metadata_language: Option<String>,
}

fn validate_language(l: Option<&str>) -> ApiResult<()> {
    match l {
        Some(l) if !crate::identify::valid_language(l) => Err(ApiError::bad_request(
            "metadata_language must look like `en` or `en-US`.",
        )),
        _ => Ok(()),
    }
}

/// Add a library. Its first scan starts right away.
///
/// Libraries can't overlap: a folder inside another library (or containing one) is rejected.
/// New libraries are visible to users with access to all libraries; grant others access per user.
#[utoipa::path(
    post, path = "/api/v1/libraries", tag = "library", operation_id = "createLibrary",
    security(("bearer" = []), ("cookie" = [])),
    request_body = CreateLibraryRequest,
    responses(
        (status = 201, body = Library),
        (status = 400, description = "Folder doesn't exist or isn't readable", body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Name taken, or the folder overlaps another library", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn create_library(
    State(s): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<CreateLibraryRequest>,
) -> ApiResult<Response> {
    if !req.path.starts_with('/') {
        return Err(ApiError::bad_request(
            "path must be an absolute folder path.",
        ));
    }
    let path = tokio::fs::canonicalize(&req.path).await.map_err(|_| {
        ApiError::bad_request(format!(
            "The folder {} doesn't exist or can't be read.",
            req.path
        ))
    })?;
    if !tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_dir()) {
        return Err(ApiError::bad_request(format!(
            "{} is not a folder.",
            path.display()
        )));
    }
    let path = path.to_string_lossy().into_owned();
    if let Some(other) = db::overlapping_library(&s.pool, &path).await? {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!(
                "{path} overlaps the library '{}' ({}). Libraries can't contain each other.",
                other.name, other.path
            ),
        ));
    }
    let default_name = std::path::Path::new(&path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    let name = validate_name(req.name.as_deref().unwrap_or(&default_name))?;
    validate_language(req.metadata_language.as_deref())?;
    if db::library_name_taken(&s.pool, &name, None).await? {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!("A library named '{name}' already exists."),
        ));
    }
    let id = db::create_library(&s.pool, &name, req.kind.db(), &path).await?;
    if let Some(l) = &req.metadata_language {
        db::set_library_language(&s.pool, id, Some(l)).await?;
    }
    tracing::info!(library = id, %path, "library added");
    s.jobs.enqueue_scan(id, "library_added").await?;
    let row = load(&s, id, Access::ALL).await?;
    Ok((StatusCode::CREATED, Json(library_response(&s, row).await?)).into_response())
}

/// Library changes. The folder can't change: add a new library instead.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateLibraryRequest {
    pub name: Option<String>,
    /// A change rescans the library (without re-analysing files) to sort its videos into
    /// series and movies again; videos that change kind are identified again.
    pub kind: Option<LibraryKind>,
    /// Null to follow the server-wide setting again. A change re-fetches the library's metadata.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<String>)]
    pub metadata_language: Option<Option<String>>,
}

/// Tells a field set to `null` (`Some(None)`) from one left out (`None`).
fn nullable<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// Change a library's name, kind or metadata language.
#[utoipa::path(
    patch, path = "/api/v1/libraries/{id}", tag = "library", operation_id = "updateLibrary",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Library id")),
    request_body = UpdateLibraryRequest,
    responses(
        (status = 200, body = Library),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Name taken", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn update_library(
    State(s): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
    Json(req): Json<UpdateLibraryRequest>,
) -> ApiResult<Json<Library>> {
    let old = load(&s, id, Access::ALL).await?;
    if let Some(l) = &req.metadata_language {
        validate_language(l.as_deref())?;
    }
    if let Some(name) = &req.name {
        let name = validate_name(name)?;
        if db::library_name_taken(&s.pool, &name, Some(id)).await? {
            return Err(ApiError::new(
                ErrorCode::Conflict,
                format!("A library named '{name}' already exists."),
            ));
        }
        db::rename_library(&s.pool, id, &name).await?;
    }
    if let Some(kind) = req.kind
        && kind.db() != old.kind
    {
        // Not while a scan is sorting files the old way: that one is cancelled first.
        let pool = s.pool.clone();
        s.jobs
            .with_library_idle(id, async || {
                db::set_library_kind(&pool, id, kind.db()).await
            })
            .await?;
        tracing::info!(library = id, kind = kind.db(), "library kind changed");
        s.jobs.enqueue_scan(id, "manual").await?;
    }
    if let Some(l) = &req.metadata_language
        && *l != old.metadata_language
    {
        db::set_library_language(&s.pool, id, l.as_deref()).await?;
        if crate::identify::client(&s.pool, &s.jobs.identify, None)
            .await?
            .is_some()
        {
            s.jobs.enqueue_identify(id, "manual", true).await?;
        }
    }
    let row = load(&s, id, Access::ALL).await?;
    Ok(Json(library_response(&s, row).await?))
}

/// Remove a library from Svala, with its items and everyone's watch state for them.
/// Files on disk are not touched. A running scan of the library is cancelled first.
#[utoipa::path(
    delete, path = "/api/v1/libraries/{id}", tag = "library", operation_id = "deleteLibrary",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Library id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn delete_library(
    State(s): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let lib = load(&s, id, Access::ALL).await?;
    let pool = s.pool.clone();
    s.jobs
        .with_library_idle(id, async || db::delete_library(&pool, &lib).await)
        .await?;
    tracing::info!(library = id, "library removed");
    Ok(StatusCode::NO_CONTENT)
}

/// Scan a library now.
///
/// Scans are incremental: only new and changed files are analysed, and removed files are dropped.
/// If a scan of this library is already queued or running, that job is returned instead.
#[utoipa::path(
    post, path = "/api/v1/libraries/{id}/scans", tag = "library", operation_id = "scanLibrary",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Library id")),
    responses(
        (status = 202, body = Job, description = "Scan queued; follow it at the `Location` header"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn scan_library(
    State(s): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    load(&s, id, Access::ALL).await?;
    let job = s.jobs.enqueue_scan(id, "manual").await?;
    let location = format!("/api/v1/system/jobs/{}", job.id);
    let mut resp = (StatusCode::ACCEPTED, Json(job_response(&s, job).await?)).into_response();
    resp.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(&location).map_err(anyhow::Error::from)?,
    );
    Ok(resp)
}
