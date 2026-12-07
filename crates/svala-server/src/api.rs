//! HTTP API and the (temporary) embedded web page.

use std::collections::BTreeMap;
use std::path::PathBuf;

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::plan::{self, ClientCaps, Mode, Plan};
use crate::probe::MediaInfo;
use crate::stream::{self, AudioOut, Limits, SidecarCache, VideoOut};
use crate::subs::{self, SubStore};
use crate::{db, report};

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub limits: Limits,
    pub sidecars: SidecarCache,
    pub subs: std::sync::Arc<SubStore>,
}

pub struct AppError(StatusCode, String);

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(e: E) -> Self {
        AppError(StatusCode::INTERNAL_SERVER_ERROR, format!("{:#}", e.into()))
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

fn not_found() -> AppError {
    AppError(StatusCode::NOT_FOUND, "not found".into())
}

type R<T> = Result<T, AppError>;

pub fn router(state: AppState) -> axum::Router {
    axum::Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../web/index.html")) }),
        )
        .route("/api/shows", get(shows))
        .route("/api/shows/{id}/episodes", get(episodes))
        .route("/api/movies", get(movies))
        .route("/api/items/{id}/plan", post(plan_item))
        .route("/api/items/{id}/file", get(file))
        .route("/api/items/{id}/stream", get(stream_item))
        .route("/api/items/{id}/subs/{key}", get(subtitle))
        .route("/api/report/{profile}", get(report_json))
        .route("/api/jobs", get(jobs))
        .route("/api/settings", get(get_settings).patch(patch_settings))
        .with_state(state)
}

#[derive(Serialize)]
struct ItemSummary {
    id: i64,
    kind: String,
    title: String,
    season: Option<i64>,
    episode: Option<i64>,
    year: Option<i64>,
    plot: Option<String>,
    file_name: String,
    duration: Option<f64>,
    video: Option<String>,
    error: Option<String>,
}

fn summary(r: &db::ItemRow) -> ItemSummary {
    let media = r.media();
    ItemSummary {
        id: r.id,
        kind: r.kind.clone(),
        title: r.title.clone(),
        season: r.season,
        episode: r.episode,
        year: r.year,
        plot: r.plot.clone(),
        file_name: PathBuf::from(&r.path)
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default(),
        duration: media.as_ref().and_then(|m| m.duration),
        video: media
            .as_ref()
            .and_then(|m| m.video.as_ref())
            .map(|v| format!("{} {}p", plan::pretty_codec(&v.codec), v.height)),
        error: r.probe_error.clone(),
    }
}

async fn shows(State(s): State<AppState>) -> R<Json<Vec<db::ShowRow>>> {
    Ok(Json(db::shows(&s.pool).await?))
}

async fn episodes(State(s): State<AppState>, Path(id): Path<i64>) -> R<Json<Vec<ItemSummary>>> {
    Ok(Json(
        db::episodes(&s.pool, id)
            .await?
            .iter()
            .map(summary)
            .collect(),
    ))
}

async fn movies(State(s): State<AppState>) -> R<Json<Vec<ItemSummary>>> {
    Ok(Json(
        db::movies(&s.pool).await?.iter().map(summary).collect(),
    ))
}

#[derive(Deserialize)]
struct PlanRequest {
    caps: ClientCaps,
    audio: Option<u32>,
}

#[derive(Serialize)]
struct Track {
    index: u32,
    label: String,
    default: bool,
}

#[derive(Serialize)]
struct SubOption {
    key: String,
    label: String,
    language: Option<String>,
    /// None when the subtitle can't be delivered to this client yet (image subtitles in browsers).
    url: Option<String>,
    note: Option<String>,
    default: bool,
}

#[derive(Serialize)]
struct PlanResponse {
    item: ItemSummary,
    plan: Plan,
    url: String,
    /// True when the URL is a progressive ffmpeg stream that must be restarted (with ?t=) to seek.
    restart_to_seek: bool,
    duration: Option<f64>,
    audio_tracks: Vec<Track>,
    subtitles: Vec<SubOption>,
    /// Embedded subtitles already extracted (otherwise the first load can take a while).
    subtitles_ready: bool,
}

fn lang_label(l: Option<&str>) -> String {
    match l {
        Some("swe" | "sv") => "Swedish".into(),
        Some("eng" | "en") => "English".into(),
        Some("nor" | "no" | "nob") => "Norwegian".into(),
        Some("dan" | "da") => "Danish".into(),
        Some("fin" | "fi") => "Finnish".into(),
        Some("und") | None => "Unknown".into(),
        Some(other) => other.to_string(),
    }
}

async fn load(s: &AppState, id: i64) -> R<(db::ItemRow, MediaInfo)> {
    let row = db::item(&s.pool, id).await?.ok_or_else(not_found)?;
    let media = row.media().ok_or_else(|| {
        AppError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "item could not be probed".into(),
        )
    })?;
    Ok((row, media))
}

async fn plan_item(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(req): Json<PlanRequest>,
) -> R<Json<PlanResponse>> {
    let (row, media) = load(&s, id).await?;
    let p = plan::plan(&media, &req.caps, req.audio);
    let url = match p.mode {
        Mode::DirectPlay => format!("/api/items/{id}/file"),
        _ => {
            let v = if p.video_copy { "copy" } else { "h264" };
            let a = if p.audio_copy { "copy" } else { "aac" };
            let audio = p
                .audio_index
                .map(|i| format!("&audio={i}"))
                .unwrap_or_default();
            format!("/api/items/{id}/stream?v={v}&a={a}{audio}")
        }
    };

    let audio_tracks = media
        .audio
        .iter()
        .map(|a| Track {
            index: a.index,
            label: format!(
                "{} – {} {}ch{}",
                lang_label(a.language.as_deref()),
                plan::pretty_codec(&a.codec),
                a.channels,
                a.title
                    .as_deref()
                    .map(|t| format!(" ({t})"))
                    .unwrap_or_default()
            ),
            default: a.default,
        })
        .collect();

    let mut subtitles = vec![];
    for (n, sc) in row.sidecars().iter().enumerate() {
        subtitles.push(SubOption {
            key: format!("x{n}"),
            label: format!(
                "{}{} (external {})",
                lang_label(sc.language.as_deref()),
                if sc.forced { " forced" } else { "" },
                sc.format.to_uppercase()
            ),
            language: sc.language.clone(),
            url: Some(format!("/api/items/{id}/subs/x{n}")),
            note: None,
            default: false,
        });
    }
    for st in &media.subtitles {
        let text = subs::is_text(st);
        subtitles.push(SubOption {
            key: format!("e{}", st.index),
            label: format!(
                "{}{}{} (embedded {})",
                lang_label(st.language.as_deref()),
                if st.forced { " forced" } else { "" },
                st.title
                    .as_deref()
                    .map(|t| format!(" – {t}"))
                    .unwrap_or_default(),
                plan::pretty_codec(&st.codec)
            ),
            language: st.language.clone(),
            url: text.then(|| format!("/api/items/{id}/subs/e{}", st.index)),
            note: (!text)
                .then(|| "Image subtitle: not yet supported in the browser (OCR planned).".into()),
            default: st.default,
        });
    }

    let subtitles_ready = s.subs.is_ready(&row);
    s.subs.prefetch(row.clone(), media.clone());
    Ok(Json(PlanResponse {
        subtitles_ready,
        item: summary(&row),
        restart_to_seek: p.mode != Mode::DirectPlay,
        duration: media.duration,
        plan: p,
        url,
        audio_tracks,
        subtitles,
    }))
}

async fn file(State(s): State<AppState>, Path(id): Path<i64>, req: Request) -> R<Response> {
    let row = db::item(&s.pool, id).await?.ok_or_else(not_found)?;
    s.limits.touch_direct_play();
    let mut resp = ServeFile::new(&row.path)
        .oneshot(req)
        .await?
        .into_response();
    // Browsers don't know video/x-matroska but can often play it as webm-like; keep the guess for others.
    if row.path.to_ascii_lowercase().ends_with(".m4v") {
        resp.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
    }
    Ok(resp)
}

#[derive(Deserialize)]
struct StreamQuery {
    v: VideoOut,
    a: AudioOut,
    audio: Option<u32>,
    #[serde(default)]
    t: f64,
}

async fn stream_item(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<StreamQuery>,
) -> R<Response> {
    let (row, media) = load(&s, id).await?;
    let sem = if q.v == VideoOut::H264 {
        &s.limits.transcode
    } else {
        &s.limits.remux
    };
    let permit = sem.clone().try_acquire_owned().map_err(|_| {
        AppError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Too many concurrent streams of this kind; try again shortly.".into(),
        )
    })?;
    let audio_index = q
        .audio
        .or_else(|| plan::default_audio(&media).map(|a| a.index));
    let args = stream::ffmpeg_args(
        std::path::Path::new(&row.path),
        &media,
        q.v,
        q.a,
        audio_index,
        q.t.max(0.0),
    );
    tracing::info!(id, ?q.v, ?q.a, t = q.t, "starting ffmpeg stream");
    Ok(stream::stream_response(args, permit)?)
}

async fn subtitle(State(s): State<AppState>, Path((id, key)): Path<(i64, String)>) -> R<Response> {
    let row = db::item(&s.pool, id).await?.ok_or_else(not_found)?;
    let vtt = if let Some(n) = key.strip_prefix('x') {
        let n: usize = n.parse().map_err(|_| not_found())?;
        let sc = row.sidecars().into_iter().nth(n).ok_or_else(not_found)?;
        s.sidecars
            .get_or_convert(sc.path.into())
            .await?
            .as_ref()
            .clone()
    } else if let Some(i) = key.strip_prefix('e') {
        let index: u32 = i.parse().map_err(|_| not_found())?;
        let media = row.media().ok_or_else(not_found)?;
        s.subs.get(&row, &media, index).await?
    } else {
        return Err(not_found());
    };
    Ok(([(header::CONTENT_TYPE, "text/vtt; charset=utf-8")], vtt).into_response())
}

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    /// Pre-extract embedded subtitles in the background (default on).
    background_subtitle_extraction: Option<bool>,
}

async fn get_settings(State(s): State<AppState>) -> Json<Settings> {
    Json(Settings {
        background_subtitle_extraction: Some(s.subs.background_enabled()),
    })
}

/// Partial update: only the fields present in the body are changed.
async fn patch_settings(State(s): State<AppState>, Json(new): Json<Settings>) -> R<Json<Settings>> {
    if let Some(on) = new.background_subtitle_extraction {
        db::set_setting(&s.pool, subs::SETTING_BACKGROUND, &on).await?;
        s.subs.set_background_enabled(on);
        tracing::info!(on, "background subtitle extraction switched");
    }
    Ok(get_settings(State(s)).await)
}

async fn jobs(State(s): State<AppState>) -> Json<serde_json::Value> {
    let p = s.subs.progress.lock().unwrap().clone();
    Json(serde_json::json!({
        "subtitle_extraction": p,
        "streams": {
            "transcodes_free": s.limits.transcode.available_permits(),
            "remux_free": s.limits.remux.available_permits(),
            "playback_idle": s.limits.playback_idle(),
        }
    }))
}

async fn report_json(
    State(s): State<AppState>,
    Path(profile): Path<String>,
) -> R<Json<BTreeMap<String, serde_json::Value>>> {
    let caps = plan::builtin_profile(&profile).ok_or_else(not_found)?;
    Ok(Json(report::build(&s.pool, &caps).await?.to_json()))
}
