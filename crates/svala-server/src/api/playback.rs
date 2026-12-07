//! Playback: plans, direct file access, ffmpeg streams and subtitles.

use axum::Json;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tower::ServiceExt;
use tower_http::services::ServeFile;
use utoipa::{IntoParams, ToSchema};

use super::AppState;
use super::auth::CurrentUser;
use super::error::{ApiError, ApiResult, ErrorCode, Problem};
use crate::plan::{self, ClientCaps, Mode};
use crate::probe::MediaInfo;
use crate::stream::{self, AudioOut, VideoOut};
use crate::{db, subs};

/// Request for a playback plan.
#[derive(Debug, Deserialize, ToSchema)]
pub struct PlaybackPlanRequest {
    /// What the client can play. The server decides how to deliver the item based on this.
    pub capabilities: ClientCaps,
    /// Audio stream to play (an `index` from `audio_streams`). Defaults to the file's default track.
    pub audio_stream_index: Option<u32>,
}

/// What happens to a stream on its way to the client.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StreamAction {
    Copy,
    Transcode,
}

/// How the client seeks within `url`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SeekMethod {
    /// Normal HTTP range requests: seek in the player.
    Native,
    /// Progressive stream: to seek, request `url` again with `start_seconds=<position>` added.
    /// Timestamps in the new stream start at 0.
    Restart,
}

/// An audio stream in the file.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct AudioStream {
    /// Stream index within the file; pass as `audio_stream_index` to select it.
    pub index: u32,
    /// Language code as found in the file (ISO 639-1 or 639-2), if any.
    pub language: Option<String>,
    pub codec: String,
    pub channels: u32,
    pub title: Option<String>,
    pub default: bool,
    /// The stream this plan plays.
    pub selected: bool,
    /// Ready-to-display label.
    pub label: String,
}

/// Where a subtitle track comes from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleSource {
    /// A separate file next to the video.
    External,
    /// A track inside the video file.
    Embedded,
}

/// A subtitle track the client can show.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SubtitleTrack {
    /// Opaque id, unique within the item.
    pub id: String,
    pub source: SubtitleSource,
    pub language: Option<String>,
    pub codec: String,
    pub forced: bool,
    pub default: bool,
    pub title: Option<String>,
    /// Ready-to-display label.
    pub label: String,
    /// WebVTT URL, or null if this track can't be delivered to the client yet.
    pub url: Option<String>,
    /// Why `url` is null.
    pub unavailable_reason: Option<String>,
}

/// How the server will deliver an item to this client, and why.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PlaybackPlan {
    pub item_id: i64,
    pub mode: Mode,
    /// One-line explanation of `mode`.
    pub summary: String,
    /// Every decision that was made, one line each.
    pub reasons: Vec<String>,
    pub video: StreamAction,
    pub audio: StreamAction,
    /// Where to play from.
    pub url: String,
    pub seek_method: SeekMethod,
    pub duration_seconds: Option<f64>,
    pub audio_streams: Vec<AudioStream>,
    pub subtitles: Vec<SubtitleTrack>,
    /// Whether embedded subtitles are already extracted. If false, the first subtitle request may
    /// take a while (the whole file has to be read once).
    pub subtitles_ready: bool,
}

pub(super) fn lang_label(l: Option<&str>) -> String {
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

async fn load(s: &AppState, me: &CurrentUser, id: i64) -> ApiResult<(db::ItemRow, MediaInfo)> {
    let row = db::item(&s.pool, id, me.access())
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Item {id} does not exist.")))?;
    let media = row.media().ok_or_else(|| {
        ApiError::new(
            ErrorCode::Unprocessable,
            format!(
                "Item {id} could not be analysed: {}",
                row.probe_error.as_deref().unwrap_or("unknown error")
            ),
        )
    })?;
    Ok((row, media))
}

/// Decide how to play an item on this client, and explain why.
///
/// Clients report their capabilities; the server picks the cheapest way to deliver the item
/// (direct play → remux → audio-only transcode → full transcode) and returns the URL to play.
#[utoipa::path(
    post, path = "/api/v1/items/{id}/playback-plan", operation_id = "createPlaybackPlan", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "playback",
    params(("id" = i64, Path, description = "Item id")),
    request_body = PlaybackPlanRequest,
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, body = PlaybackPlan),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "The file couldn't be analysed", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn playback_plan(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
    Json(req): Json<PlaybackPlanRequest>,
) -> ApiResult<Json<PlaybackPlan>> {
    let (row, media) = load(&s, &me, id).await?;
    if let Some(i) = req.audio_stream_index
        && !media.audio.iter().any(|a| a.index == i)
    {
        return Err(ApiError::bad_request(format!(
            "Item {id} has no audio stream {i}."
        )));
    }
    let p = plan::plan(&media, &req.capabilities, req.audio_stream_index);
    let url = match p.mode {
        Mode::DirectPlay => format!("/api/v1/items/{id}/file"),
        _ => {
            let v = if p.video_copy { "copy" } else { "h264" };
            let a = if p.audio_copy { "copy" } else { "aac" };
            let audio = p
                .audio_index
                .map(|i| format!("&audio_stream_index={i}"))
                .unwrap_or_default();
            format!("/api/v1/items/{id}/stream?video={v}&audio={a}{audio}")
        }
    };

    let audio_streams = media
        .audio
        .iter()
        .map(|a| AudioStream {
            index: a.index,
            language: a.language.clone(),
            codec: a.codec.clone(),
            channels: a.channels,
            title: a.title.clone(),
            default: a.default,
            selected: p.audio_index == Some(a.index),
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
        })
        .collect();

    let mut subtitles = vec![];
    for (n, sc) in row.sidecars().iter().enumerate() {
        subtitles.push(SubtitleTrack {
            id: format!("external-{n}"),
            source: SubtitleSource::External,
            language: sc.language.clone(),
            codec: sc.format.clone(),
            forced: sc.forced,
            default: false,
            title: None,
            label: format!(
                "{}{} (external {})",
                lang_label(sc.language.as_deref()),
                if sc.forced { " forced" } else { "" },
                sc.format.to_uppercase()
            ),
            url: Some(format!("/api/v1/items/{id}/subtitles/external-{n}")),
            unavailable_reason: None,
        });
    }
    for st in &media.subtitles {
        let text = subs::is_text(st);
        subtitles.push(SubtitleTrack {
            id: format!("embedded-{}", st.index),
            source: SubtitleSource::Embedded,
            language: st.language.clone(),
            codec: st.codec.clone(),
            forced: st.forced,
            default: st.default,
            title: st.title.clone(),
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
            url: text.then(|| format!("/api/v1/items/{id}/subtitles/embedded-{}", st.index)),
            unavailable_reason: (!text).then(|| {
                "Image-based subtitles can't be converted to text yet (OCR is planned).".into()
            }),
        });
    }

    let subtitles_ready = s.subs.is_ready(&row);
    s.subs.prefetch(row.clone(), media.clone());
    let mut reasons = p.reasons;
    let summary = reasons.remove(0);
    s.activity.planned(
        &viewer(&me),
        &crate::activity::ItemInfo {
            id,
            title: &row.title,
            series_title: row.series_title.as_deref(),
            season: row.season,
            episode: row.episode,
            duration_seconds: media.duration,
        },
        p.mode,
        &summary,
        &reasons,
    );
    Ok(Json(PlaybackPlan {
        item_id: id,
        mode: p.mode,
        summary,
        reasons,
        video: if p.video_copy {
            StreamAction::Copy
        } else {
            StreamAction::Transcode
        },
        audio: if p.audio_copy {
            StreamAction::Copy
        } else {
            StreamAction::Transcode
        },
        url,
        seek_method: if p.mode == Mode::DirectPlay {
            SeekMethod::Native
        } else {
            SeekMethod::Restart
        },
        duration_seconds: media.duration,
        audio_streams,
        subtitles,
        subtitles_ready,
    }))
}

/// The original file, with HTTP range support (direct play).
#[utoipa::path(
    get, path = "/api/v1/items/{id}/file", operation_id = "getItemFile", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "playback",
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, description = "The file", content_type = "application/octet-stream"),
        (status = 206, description = "Partial content (range request)", content_type = "application/octet-stream"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn file(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
    req: Request,
) -> ApiResult<Response> {
    let row = db::item(&s.pool, id, me.access())
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Item {id} does not exist.")))?;
    s.limits.touch_direct_play();
    s.activity.file_read(me.session.id, id);
    let mut resp = ServeFile::new(&row.path)
        .oneshot(req)
        .await?
        .into_response();
    if row.path.to_ascii_lowercase().ends_with(".m4v") {
        resp.headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
    }
    Ok(resp)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StreamQuery {
    /// `copy` or `h264`.
    pub video: VideoOut,
    /// `copy` or `aac`.
    pub audio: AudioOut,
    /// Audio stream to include. Defaults to the file's default track.
    pub audio_stream_index: Option<u32>,
    /// Start position. The returned stream's timestamps start at 0.
    #[param(minimum = 0)]
    pub start_seconds: Option<f64>,
}

/// A progressive fragmented-MP4 stream produced by ffmpeg (remux or transcode).
///
/// Clients normally use the `url` from a playback plan rather than building this themselves.
#[utoipa::path(
    get, path = "/api/v1/items/{id}/stream", operation_id = "getItemStream", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "playback",
    params(("id" = i64, Path, description = "Item id"), StreamQuery),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, description = "Fragmented MP4 stream", content_type = "video/mp4"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "Too many concurrent streams", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn stream_item(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<StreamQuery>,
) -> ApiResult<Response> {
    let (row, media) = load(&s, &me, id).await?;
    let pool = if q.video == VideoOut::H264 {
        &s.limits.transcode
    } else {
        &s.limits.remux
    };
    let slot = pool.try_acquire().ok_or_else(|| {
        ApiError::new(
            ErrorCode::Busy,
            "Too many concurrent streams of this kind; try again shortly.",
        )
    })?;
    let audio_index = q
        .audio_stream_index
        .or_else(|| plan::default_audio(&media).map(|a| a.index));
    let start = q.start_seconds.unwrap_or(0.0).max(0.0);
    let args = stream::ffmpeg_args(
        std::path::Path::new(&row.path),
        &media,
        q.video,
        q.audio,
        audio_index,
        start,
    );
    tracing::info!(id, video = ?q.video, audio = ?q.audio, start, "starting ffmpeg stream");
    let (stop, handle) = s.activity.stream_started(me.session.id, id);
    Ok(stream::stream_response(args, slot, stop, handle)?)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SubtitleQuery {
    /// For a stream started part-way (`start_seconds` of the stream): timestamps relative to
    /// that point instead of the start of the file, and earlier cues left out.
    #[param(minimum = 0)]
    pub start_seconds: Option<f64>,
}

/// A subtitle track as WebVTT. Timestamps are relative to the start of the file, or to
/// `start_seconds`.
#[utoipa::path(
    get, path = "/api/v1/items/{id}/subtitles/{subtitle_id}", operation_id = "getSubtitle", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "playback",
    params(
        ("id" = i64, Path, description = "Item id"),
        ("subtitle_id" = String, Path, description = "A subtitle `id` from the playback plan"),
        SubtitleQuery,
    ),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, description = "WebVTT", content_type = "text/vtt"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn subtitle(
    State(s): State<AppState>,
    me: CurrentUser,
    Path((id, subtitle_id)): Path<(i64, String)>,
    Query(q): Query<SubtitleQuery>,
) -> ApiResult<Response> {
    let start = q.start_seconds.unwrap_or(0.0);
    if !start.is_finite() || start < 0.0 {
        return Err(ApiError::bad_request(
            "start_seconds must be a number >= 0.",
        ));
    }
    let row = db::item(&s.pool, id, me.access())
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Item {id} does not exist.")))?;
    let missing =
        || ApiError::not_found(format!("Item {id} has no subtitle track '{subtitle_id}'."));
    let vtt = if let Some(n) = subtitle_id.strip_prefix("external-") {
        let n: usize = n.parse().map_err(|_| missing())?;
        let sc = row.sidecars().into_iter().nth(n).ok_or_else(missing)?;
        s.sidecars
            .get_or_convert(sc.path.into())
            .await?
            .as_ref()
            .clone()
    } else if let Some(i) = subtitle_id.strip_prefix("embedded-") {
        let index: u32 = i.parse().map_err(|_| missing())?;
        let media = row.media().ok_or_else(missing)?;
        if !media
            .subtitles
            .iter()
            .any(|st| st.index == index && subs::is_text(st))
        {
            return Err(missing());
        }
        s.subs.get(&row, &media, index).await?
    } else {
        return Err(missing());
    };
    let vtt = if start > 0.0 {
        subs::shift_vtt(&String::from_utf8_lossy(&vtt), start).into_bytes()
    } else {
        vtt
    };
    Ok(([(header::CONTENT_TYPE, "text/vtt; charset=utf-8")], vtt).into_response())
}

fn viewer(me: &CurrentUser) -> crate::activity::Viewer<'_> {
    crate::activity::Viewer {
        session_id: me.session.id,
        user_id: me.user.id,
        user_name: &me.user.name,
        avatar_color: &me.user.avatar_color,
        device_name: me.session.device_name.as_deref(),
    }
}
