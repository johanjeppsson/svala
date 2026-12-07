//! ffmpeg-backed streaming (remux / audio transcode / full transcode) and subtitle conversion.
//!
//! Every ffmpeg child is tied to the HTTP response body: when the client disconnects the body is
//! dropped, which drops the child (`kill_on_drop`) and releases its concurrency permit.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use axum::body::Body;
use axum::http::{HeaderValue, Response, header};
use futures_util::StreamExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::io::ReaderStream;

use crate::probe::MediaInfo;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum VideoOut {
    Copy,
    H264,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum AudioOut {
    Copy,
    Aac,
}

#[derive(Clone)]
pub struct Limits {
    transcode_max: usize,
    remux_max: usize,
    /// Unix seconds of the last direct-play file request (range requests arrive continuously while playing).
    last_direct: Arc<std::sync::atomic::AtomicU64>,
    /// Full (video) transcodes: CPU heavy.
    pub transcode: Arc<Semaphore>,
    /// Remux / audio-only sessions: cheap but still bounded.
    pub remux: Arc<Semaphore>,
}

impl Limits {
    pub fn new(transcode: usize, remux: usize) -> Self {
        Self {
            transcode_max: transcode,
            remux_max: remux,
            last_direct: Default::default(),
            transcode: Arc::new(Semaphore::new(transcode)),
            remux: Arc::new(Semaphore::new(remux)),
        }
    }

    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    pub fn transcode_max(&self) -> usize {
        self.transcode_max
    }

    pub fn remux_max(&self) -> usize {
        self.remux_max
    }

    pub fn touch_direct_play(&self) {
        self.last_direct
            .store(Self::now(), std::sync::atomic::Ordering::Relaxed);
    }

    /// True when nothing is being played: no ffmpeg streams and no recent direct-play reads.
    pub fn playback_idle(&self) -> bool {
        self.transcode.available_permits() == self.transcode_max
            && self.remux.available_permits() == self.remux_max
            && Self::now()
                .saturating_sub(self.last_direct.load(std::sync::atomic::Ordering::Relaxed))
                > 30
    }
}

pub fn ffmpeg_args(
    path: &Path,
    media: &MediaInfo,
    video: VideoOut,
    audio: AudioOut,
    audio_index: Option<u32>,
    start: f64,
) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin"]
        .map(String::from)
        .to_vec();
    if start > 0.0 {
        a.extend(["-ss".into(), format!("{start:.3}")]);
    }
    a.extend(["-i".into(), path.to_string_lossy().into_owned()]);
    if let Some(v) = &media.video {
        a.extend(["-map".into(), format!("0:{}", v.index)]);
        match video {
            VideoOut::Copy => {
                a.extend(["-c:v", "copy"].map(String::from));
                if v.codec == "hevc" {
                    a.extend(["-tag:v", "hvc1"].map(String::from));
                }
            }
            VideoOut::H264 => a.extend(
                [
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-crf",
                    "21",
                    "-pix_fmt",
                    "yuv420p",
                    "-vf",
                    "scale=-2:'min(1080,ih)'",
                    "-g",
                    "48",
                ]
                .map(String::from),
            ),
        }
    }
    if let Some(i) = audio_index {
        a.extend(["-map".into(), format!("0:{i}")]);
        match audio {
            AudioOut::Copy => a.extend(["-c:a", "copy"].map(String::from)),
            AudioOut::Aac => {
                a.extend(["-c:a", "aac", "-b:a", "192k", "-ac", "2"].map(String::from))
            }
        }
    }
    a.extend(
        [
            "-sn",
            "-dn",
            "-avoid_negative_ts",
            "make_zero",
            "-f",
            "mp4",
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
            "pipe:1",
        ]
        .map(String::from),
    );
    a
}

pub fn stream_response(args: Vec<String>, permit: OwnedSemaphorePermit) -> Result<Response<Body>> {
    let mut child = tokio::process::Command::new("ffmpeg")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .context("spawning ffmpeg")?;
    // Best effort: keep transcodes from starving the rest of the system.
    if let Some(pid) = child.id() {
        let _ = std::process::Command::new("renice")
            .args(["-n", "10", "-p", &pid.to_string()])
            .output();
    }
    let stdout = child.stdout.take().context("no stdout")?;
    // The guard lives as long as the body stream; dropping it kills ffmpeg, reaps it and frees the permit.
    let guard = ChildGuard {
        child: Some(child),
        _permit: permit,
    };
    let body = ReaderStream::with_capacity(stdout, 256 * 1024).map(move |chunk| {
        let _keep = &guard;
        chunk
    });
    let mut resp = Response::new(Body::from_stream(body));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

/// Kills and reaps an ffmpeg child when dropped (client disconnected or stream finished).
struct ChildGuard {
    child: Option<tokio::process::Child>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
        }
    }
}

/// External subtitle files converted to WebVTT, cached in memory (conversion is fast; files are small).
/// Embedded tracks are handled by `subs::SubStore`.
#[derive(Clone, Default)]
pub struct SidecarCache(Arc<Mutex<HashMap<String, Arc<Vec<u8>>>>>);

impl SidecarCache {
    pub async fn get_or_convert(&self, path: PathBuf) -> Result<Arc<Vec<u8>>> {
        let key = path.to_string_lossy().into_owned();
        if let Some(v) = self.0.lock().unwrap().get(&key) {
            return Ok(v.clone());
        }
        let vtt = Arc::new(sidecar_to_webvtt(&path).await?);
        let mut map = self.0.lock().unwrap();
        if map.len() > 500 {
            map.clear();
        }
        map.insert(key, vtt.clone());
        Ok(vtt)
    }
}

async fn sidecar_to_webvtt(path: &Path) -> Result<Vec<u8>> {
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    // Older Swedish/Nordic subtitle files are often Windows-1252, not UTF-8.
    let bytes = tokio::fs::read(path).await?;
    if std::str::from_utf8(&bytes).is_err() {
        cmd.args(["-sub_charenc", "CP1252"]);
    }
    cmd.arg("-i")
        .arg(path)
        .args(["-map", "0:s:0", "-f", "webvtt", "pipe:1"])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(60), cmd.output())
        .await
        .context("subtitle conversion timed out")??;
    if !out.status.success() {
        bail!(
            "ffmpeg subtitle conversion failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}
