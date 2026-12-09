//! Admin dashboard: what's playing (and how), server health, and recent problems.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::AppState;
use super::auth::{AdminUser, rfc3339};
use super::error::{ApiError, ApiResult, ErrorCode, Problem};
use crate::plan::Mode;
use crate::{activity, logs, status};

/// Free space below this fraction (or `LOW_DISK_BYTES`) counts as low.
const LOW_DISK_FRACTION: f64 = 0.05;
const LOW_DISK_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Someone watching something.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PlaybackSession {
    /// Identifies the session for `stopPlayback`. Not stable across server restarts.
    pub id: i64,
    pub user_id: i64,
    pub user_name: String,
    #[schema(example = "#e5a50a")]
    pub avatar_color: String,
    /// The device name given at sign-in, if any.
    pub device_name: Option<String>,
    pub item_id: i64,
    pub title: String,
    /// Set for episodes.
    pub series_title: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub mode: Mode,
    /// One line on how it's played, e.g. "Full transcode".
    pub summary: String,
    /// Why the server couldn't play it more directly, in plain language.
    pub reasons: Vec<String>,
    /// Last position the client reported.
    pub position_seconds: Option<f64>,
    pub duration_seconds: Option<f64>,
    pub started_at: String,
    pub last_active_at: String,
    /// False when the client has gone quiet (paused, or closed without saying so).
    pub playing: bool,
    /// True for server-side streams (remux / transcode). Direct play reads the file and can't be
    /// stopped from the server.
    pub stoppable: bool,
}

impl From<activity::Session> for PlaybackSession {
    fn from(s: activity::Session) -> Self {
        let playing = s.is_playing();
        PlaybackSession {
            id: s.id as i64,
            user_id: s.user_id,
            user_name: s.user_name,
            avatar_color: s.avatar_color,
            device_name: s.device_name,
            item_id: s.item_id,
            title: s.title,
            series_title: s.series_title,
            season: s.season,
            episode: s.episode,
            mode: s.mode,
            summary: s.summary,
            reasons: s.reasons,
            position_seconds: s.position_seconds,
            duration_seconds: s.duration_seconds,
            started_at: rfc3339(s.started_at),
            last_active_at: rfc3339(s.last_active_at),
            playing,
            stoppable: s.streams > 0,
        }
    }
}

/// Current playback sessions.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct NowPlaying {
    /// Most recently started first. Sessions idle for 10 minutes drop off.
    pub sessions: Vec<PlaybackSession>,
}

/// Who is watching what, and whether it's played directly or converted (and why).
#[utoipa::path(
    get, path = "/api/v1/system/now-playing", operation_id = "getNowPlaying", tag = "system",
    security(("bearer" = []), ("cookie" = [])),
    responses(
        (status = 200, body = NowPlaying),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn now_playing(State(s): State<AppState>, _admin: AdminUser) -> Json<NowPlaying> {
    Json(NowPlaying {
        sessions: s.activity.list().into_iter().map(Into::into).collect(),
    })
}

/// Stop a remux or transcode stream (frees its CPU). The client sees its stream end.
#[utoipa::path(
    post, path = "/api/v1/system/now-playing/{id}/stop", operation_id = "stopPlayback", tag = "system",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Playback session id")),
    responses(
        (status = 204, description = "Stopped"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Direct play: nothing to stop on the server", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn stop_playback(
    State(s): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    match u64::try_from(id).ok().and_then(|id| s.activity.stop(id)) {
        Some(true) => {
            tracing::info!(id, "playback stopped by an admin");
            Ok(StatusCode::NO_CONTENT)
        }
        Some(false) => Err(ApiError::new(
            ErrorCode::Conflict,
            "This is direct play: the device reads the file itself, so there's no server stream to stop.",
        )),
        None => Err(ApiError::not_found(format!(
            "Playback session {id} isn't active."
        ))),
    }
}

/// The daily copies of the database.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct BackupStatus {
    /// The folder they're in.
    pub dir: String,
    /// How many there are (the newest 7 are kept).
    pub count: usize,
    /// When the newest was made; null if there is none yet.
    pub last_at: Option<String>,
    pub last_bytes: Option<u64>,
}

/// Free and total space of one filesystem.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct DiskUsage {
    /// What lives there, e.g. "Database, Cache" or "Library: Movies, Library: TV".
    pub label: String,
    pub path: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    /// Under 5% or 2 GB free.
    pub low: bool,
}

/// Concurrent stream slots in use.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct StreamUsage {
    pub transcodes_active: usize,
    /// Setting `max_transcodes`.
    pub transcodes_max: usize,
    pub remux_active: usize,
    /// Setting `max_remux`.
    pub remux_max: usize,
}

/// Server health.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ServerStatus {
    pub version: String,
    pub started_at: String,
    pub uptime_seconds: i64,
    /// Null when ffmpeg can't be run: nothing but direct play will work.
    pub ffmpeg_version: Option<String>,
    pub cpu_count: usize,
    /// 1, 5 and 15 minute load averages; null where unavailable.
    pub load_average: Option<Vec<f64>>,
    /// Memory used by the server process (not counting ffmpeg).
    pub memory_bytes: Option<u64>,
    /// Database file including its write-ahead log.
    pub database_bytes: u64,
    /// Extracted subtitles and other cached files.
    pub cache_bytes: u64,
    /// One entry per filesystem in use (database, cache, library folders).
    pub disks: Vec<DiskUsage>,
    pub streams: StreamUsage,
    /// Null when the server wasn't given a backup folder (e.g. in tests).
    pub backups: Option<BackupStatus>,
    /// Things an admin should look at, in plain language. Empty when all is well.
    pub warnings: Vec<String>,
}

/// Server health: versions, load, disk space and stream slots, with warnings.
#[utoipa::path(
    get, path = "/api/v1/system/status", operation_id = "getServerStatus", tag = "system",
    security(("bearer" = []), ("cookie" = [])),
    responses(
        (status = 200, body = ServerStatus),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn server_status(
    State(s): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<ServerStatus>> {
    let mut warnings = vec![];
    let ffmpeg_version = status::ffmpeg_version().await;
    if ffmpeg_version.is_none() {
        warnings.push(
            "ffmpeg can't be run. Files that need converting won't play, and new files can't be analysed."
                .to_owned(),
        );
    }

    // Filesystems in use, each listed once (under the first thing found on it).
    let mut places: Vec<(String, std::path::PathBuf)> = vec![];
    if let Some(db) = &s.paths.db {
        let dir = db
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(std::path::Path::new("."));
        places.push(("Database".into(), dir.to_path_buf()));
    }
    if let Some(cache) = &s.paths.cache_dir {
        places.push(("Cache".into(), cache.clone()));
    }
    for lib in crate::db::libraries(
        &s.pool,
        crate::db::Access {
            user_id: 0,
            all: true,
        },
    )
    .await?
    {
        places.push((format!("Library: {}", lib.name), lib.path.into()));
    }
    // Things on the same filesystem share one entry, labelled with all of them.
    let mut devs: Vec<u64> = vec![];
    let mut disks: Vec<DiskUsage> = vec![];
    for (label, path) in places {
        let Some(dev) = std::fs::metadata(&path)
            .ok()
            .map(|m| std::os::unix::fs::MetadataExt::dev(&m))
        else {
            if label.starts_with("Library") {
                warnings.push(format!(
                    "{label}: folder {} isn't reachable. Is the share mounted?",
                    path.display()
                ));
            }
            continue;
        };
        if let Some(i) = devs.iter().position(|d| *d == dev) {
            disks[i].label = format!("{}, {label}", disks[i].label);
            continue;
        }
        let Some((free, total)) = status::disk_space(&path) else {
            continue;
        };
        devs.push(dev);
        disks.push(DiskUsage {
            label,
            path: path.display().to_string(),
            free_bytes: free,
            total_bytes: total,
            low: (free as f64) < total as f64 * LOW_DISK_FRACTION || free < LOW_DISK_BYTES,
        });
    }
    for d in disks.iter().filter(|d| d.low) {
        warnings.push(format!(
            "Low disk space: only {} free on {} ({}).",
            human_bytes(d.free_bytes),
            d.path,
            d.label
        ));
    }

    let backups = s.paths.backup_dir.as_ref().map(|dir| {
        let list = crate::backup::list(dir);
        let newest = list.first();
        // A day between copies, plus a day of slack before it's worth a warning.
        let stale = newest
            .is_none_or(|b| crate::accounts::now() - b.made_at > 2 * crate::backup::EVERY_SECS);
        if stale && crate::accounts::now() - s.started_at > 3600 {
            warnings.push(format!(
                "No recent database backup in {}. See recent log messages for why.",
                dir.display()
            ));
        }
        BackupStatus {
            dir: dir.display().to_string(),
            count: list.len(),
            last_at: newest.map(|b| rfc3339(b.made_at)),
            last_bytes: newest.map(|b| b.bytes),
        }
    });

    let errors = logs::recent()
        .iter()
        .filter(|e| e.level == tracing::Level::ERROR)
        .count();
    if errors > 0 {
        warnings.push(format!(
            "{errors} error{} logged since the server started; see recent log messages.",
            if errors == 1 { "" } else { "s" }
        ));
    }

    let now = crate::accounts::now();
    Ok(Json(ServerStatus {
        version: env!("CARGO_PKG_VERSION").into(),
        started_at: rfc3339(s.started_at),
        uptime_seconds: now - s.started_at,
        ffmpeg_version,
        cpu_count: std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
        load_average: status::load_average().map(|l| l.to_vec()),
        memory_bytes: status::memory_rss_bytes(),
        database_bytes: s.paths.db.as_deref().map(status::sqlite_size).unwrap_or(0),
        cache_bytes: match &s.paths.cache_dir {
            Some(c) => status::dir_size_cached(c.clone()).await,
            None => 0,
        },
        disks,
        backups,
        streams: StreamUsage {
            transcodes_active: s.limits.transcode.active(),
            transcodes_max: s.limits.transcode.max(),
            remux_active: s.limits.remux.active(),
            remux_max: s.limits.remux.max(),
        },
        warnings,
    }))
}

fn human_bytes(b: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if b as f64 >= GB {
        format!("{:.1} GB", b as f64 / GB)
    } else {
        format!("{} MB", b / (1024 * 1024))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Warn,
    Error,
}

/// One log message.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct LogEntry {
    /// RFC 3339 with milliseconds.
    pub time: String,
    pub level: LogLevel,
    /// The part of the server that logged it, e.g. `svala_server::jobs`.
    pub source: String,
    pub message: String,
}

/// Recent warnings and errors, kept in memory.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct RecentLogs {
    /// Newest first; at most the last 200 since the server started.
    pub entries: Vec<LogEntry>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LogQuery {
    /// Only this level and worse (`warn` = everything kept, `error` = errors only).
    pub level: Option<LogLevel>,
}

/// Recent warnings and errors from the server log.
#[utoipa::path(
    get, path = "/api/v1/system/logs", operation_id = "getRecentLogs", tag = "system",
    security(("bearer" = []), ("cookie" = [])),
    params(LogQuery),
    responses(
        (status = 200, body = RecentLogs),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn recent_logs(_admin: AdminUser, Query(q): Query<LogQuery>) -> Json<RecentLogs> {
    let errors_only = q.level == Some(LogLevel::Error);
    let entries = logs::recent()
        .into_iter()
        .filter(|e| !errors_only || e.level == tracing::Level::ERROR)
        .map(|e| LogEntry {
            time: time::OffsetDateTime::from_unix_timestamp_nanos(e.time_ms as i128 * 1_000_000)
                .ok()
                .and_then(|t| {
                    t.format(&time::format_description::well_known::Rfc3339)
                        .ok()
                })
                .unwrap_or_default(),
            level: if e.level == tracing::Level::ERROR {
                LogLevel::Error
            } else {
                LogLevel::Warn
            },
            source: e.target,
            message: e.message,
        })
        .collect();
    Json(RecentLogs { entries })
}
