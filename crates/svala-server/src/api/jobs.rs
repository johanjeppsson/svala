//! Background work: jobs (finite, e.g. library scans) and continuous background tasks.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::auth::{AdminUser, rfc3339};
use super::error::{ApiError, ApiResult, Problem};
use super::watch::PageQuery;
use super::{AppState, JobPage};
use crate::db::{self, Access};
use crate::jobs::JobRow;

/// What a job does.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// Find new, changed and removed files in a library.
    LibraryScan,
    /// Match a library's shows and movies to TMDB and fetch their metadata.
    Identify,
}

/// Lifecycle of a job: `queued` → `running` → `succeeded` | `failed` | `cancelled`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// Why a job was started.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobTrigger {
    /// An admin asked for it.
    Manual,
    /// Periodic rescan (see the `library_scan_interval_minutes` setting).
    Scheduled,
    /// First scan of a newly added library.
    LibraryAdded,
    /// Identification of what a scan found.
    AfterScan,
}

/// Outcome of a library scan.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ScanResult {
    /// Video files found.
    pub files: usize,
    /// Files skipped because they hadn't changed since the last scan.
    pub unchanged: usize,
    /// New or changed files analysed.
    pub probed: usize,
    /// Files that couldn't be analysed (they're listed but can't be played).
    pub errors: usize,
    /// Items dropped because their files are gone.
    pub removed: u64,
}

/// Outcome of identifying a library.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct IdentifyResult {
    /// Shows or movies matched automatically.
    pub matched: usize,
    /// Waiting for a person to pick the right match (see `listMatches`).
    pub review: usize,
    /// Nothing similar found.
    pub not_found: usize,
    /// Already matched; metadata fetched again (new episodes, or a refresh).
    pub updated: usize,
    /// Couldn't be processed (e.g. network errors); retried next time.
    pub failed: usize,
}

/// A unit of background work.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Job {
    pub id: i64,
    pub kind: JobKind,
    pub state: JobState,
    pub trigger: JobTrigger,
    /// For library scans (null if the library has since been removed).
    pub library_id: Option<i64>,
    pub library_name: Option<String>,
    /// Units of work done (files, for scans).
    pub progress_done: i64,
    /// Units of work in total; null while unknown (e.g. still listing the folder).
    pub progress_total: Option<i64>,
    /// What's being worked on right now (e.g. a file name), while running.
    pub current: Option<String>,
    /// Why the job failed, in plain language.
    pub error: Option<String>,
    /// Set when a library scan succeeded.
    pub scan_result: Option<ScanResult>,
    /// Set when an identification succeeded.
    pub identify_result: Option<IdentifyResult>,
    /// RFC 3339 timestamps.
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

fn parse<T: serde::de::DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.to_owned())).ok()
}

fn to_job(r: JobRow, names: &HashMap<i64, String>) -> Job {
    Job {
        id: r.id,
        kind: parse(&r.kind).unwrap_or(JobKind::LibraryScan),
        state: parse(&r.state).unwrap_or(JobState::Failed),
        trigger: parse(&r.trigger).unwrap_or(JobTrigger::Manual),
        library_name: r.library_id.and_then(|id| names.get(&id).cloned()),
        library_id: r.library_id,
        progress_done: r.progress_done,
        progress_total: r.progress_total,
        current: r.current,
        error: r.error,
        scan_result: r
            .result
            .as_deref()
            .filter(|_| r.kind == "library_scan")
            .and_then(|j| serde_json::from_str(j).ok()),
        identify_result: r
            .result
            .as_deref()
            .filter(|_| r.kind == "identify")
            .and_then(|j| serde_json::from_str(j).ok()),
        created_at: rfc3339(r.created_at),
        started_at: r.started_at.map(rfc3339),
        finished_at: r.finished_at.map(rfc3339),
    }
}

async fn library_names(s: &AppState) -> ApiResult<HashMap<i64, String>> {
    Ok(db::libraries(&s.pool, Access::ALL)
        .await?
        .into_iter()
        .map(|l| (l.id, l.name))
        .collect())
}

pub async fn job_response(s: &AppState, r: JobRow) -> ApiResult<Job> {
    Ok(to_job(r, &library_names(s).await?))
}

/// Jobs, newest first: queued and running ones with live progress, then recent history.
#[utoipa::path(
    get, path = "/api/v1/system/jobs", tag = "system", operation_id = "listJobs",
    security(("bearer" = []), ("cookie" = [])),
    params(PageQuery),
    responses(
        (status = 200, body = JobPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_jobs(
    State(s): State<AppState>,
    _admin: AdminUser,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<JobPage>> {
    let (rows, total) = s.jobs.list(&q.params()?).await?;
    let names = library_names(&s).await?;
    Ok(Json(JobPage {
        items: rows.into_iter().map(|r| to_job(r, &names)).collect(),
        total,
    }))
}

async fn load(s: &AppState, id: i64) -> ApiResult<JobRow> {
    s.jobs
        .get(id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Job {id} does not exist.")))
}

/// Get a job.
#[utoipa::path(
    get, path = "/api/v1/system/jobs/{id}", tag = "system", operation_id = "getJob",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Job id")),
    responses(
        (status = 200, body = Job),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_job(
    State(s): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Job>> {
    let job = load(&s, id).await?;
    Ok(Json(job_response(&s, job).await?))
}

/// Cancel a queued or running job. Finished jobs are returned unchanged.
///
/// Cancelling a running scan keeps what it found so far; the next scan continues from there.
#[utoipa::path(
    post, path = "/api/v1/system/jobs/{id}/cancel", tag = "system", operation_id = "cancelJob",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Job id")),
    responses(
        (status = 200, body = Job, description = "Cancelled (running jobs stop within a few seconds)"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn cancel_job(
    State(s): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Job>> {
    load(&s, id).await?;
    let job = s
        .jobs
        .cancel(id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Job {id} does not exist.")))?;
    Ok(Json(job_response(&s, job).await?))
}

/// Background subtitle extraction (see the `background_subtitle_extraction` setting).
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SubtitleExtractionStatus {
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

/// Automatic library rescans (see the `library_scan_interval_minutes` setting).
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ScheduledScanStatus {
    pub enabled: bool,
    pub interval_minutes: u32,
    /// RFC 3339 time of the next automatic rescan (null when disabled).
    pub next_run_at: Option<String>,
}

/// Continuous background work.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct BackgroundTasks {
    pub subtitle_extraction: SubtitleExtractionStatus,
    pub scheduled_scans: ScheduledScanStatus,
    pub artwork: ArtworkStatus,
}

/// Preparing resized copies of artwork, so browsing doesn't wait on resizing.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ArtworkStatus {
    /// Images being prepared in the current round (0 when all are ready).
    pub total: usize,
    pub done: usize,
    /// Waiting because something is playing.
    pub paused: bool,
}

/// Status of continuous background work: subtitle extraction and automatic rescans.
#[utoipa::path(
    get, path = "/api/v1/system/background-tasks", tag = "system", operation_id = "getBackgroundTasks",
    security(("bearer" = []), ("cookie" = [])),
    responses(
        (status = 200, body = BackgroundTasks),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn background_tasks(
    State(s): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<BackgroundTasks>> {
    let p = s.subs.progress.lock().unwrap().clone();
    let interval = crate::jobs::scan_interval_minutes(&s.pool).await?;
    let next = *s.jobs.next_scheduled_scan.lock().unwrap();
    Ok(Json(BackgroundTasks {
        subtitle_extraction: SubtitleExtractionStatus {
            enabled: s.subs.background_enabled(),
            total: p.total,
            done: p.done,
            failed: p.failed,
            current: p.current,
            paused: p.paused_for_playback,
        },
        artwork: {
            let a = s.images.progress.lock().unwrap().clone();
            ArtworkStatus {
                total: a.total,
                done: a.done,
                paused: a.paused_for_playback,
            }
        },
        scheduled_scans: ScheduledScanStatus {
            enabled: interval > 0,
            interval_minutes: interval,
            next_run_at: if interval > 0 {
                next.map(rfc3339)
            } else {
                None
            },
        },
    }))
}
