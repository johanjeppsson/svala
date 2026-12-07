//! ffmpeg-backed streaming (remux / audio transcode / full transcode) and subtitle conversion.
//!
//! Every ffmpeg child is tied to the HTTP response body: when the client disconnects the body is
//! dropped, which drops the child (`kill_on_drop`) and releases its concurrency slot.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use axum::body::Body;
use axum::http::{HeaderValue, Response, header};
use futures_util::StreamExt;
use tokio_util::io::ReaderStream;
use tokio_util::sync::CancellationToken;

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

/// A bounded pool of concurrent streams whose size can change at runtime. Lowering it never
/// interrupts running streams; it only blocks new ones until enough have finished.
#[derive(Debug)]
pub struct SlotPool {
    max: AtomicUsize,
    active: AtomicUsize,
}

impl SlotPool {
    fn new(max: usize) -> Arc<Self> {
        Arc::new(SlotPool {
            max: AtomicUsize::new(max),
            active: AtomicUsize::new(0),
        })
    }

    pub fn max(&self) -> usize {
        self.max.load(Ordering::Relaxed)
    }

    pub fn active(&self) -> usize {
        self.active.load(Ordering::Relaxed)
    }

    pub fn set_max(&self, max: usize) {
        self.max.store(max, Ordering::Relaxed);
    }

    /// A slot, if fewer than `max` are in use. Released when the slot is dropped.
    pub fn try_acquire(self: &Arc<Self>) -> Option<Slot> {
        self.active
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < self.max()).then_some(n + 1)
            })
            .ok()
            .map(|_| Slot(self.clone()))
    }
}

/// One running stream's share of a `SlotPool`.
#[derive(Debug)]
pub struct Slot(Arc<SlotPool>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone)]
pub struct Limits {
    /// Unix seconds of the last direct-play file request (range requests arrive continuously while playing).
    last_direct: Arc<AtomicU64>,
    /// Full (video) transcodes: CPU heavy.
    pub transcode: Arc<SlotPool>,
    /// Remux / audio-only sessions: cheap but still bounded.
    pub remux: Arc<SlotPool>,
}

/// Settings keys for the stream limits (CLI flags give the defaults).
pub const SETTING_MAX_TRANSCODES: &str = "max_transcodes";
pub const SETTING_MAX_REMUX: &str = "max_remux";
pub const MAX_TRANSCODES_LIMIT: u32 = 16;
pub const MAX_REMUX_LIMIT: u32 = 64;

impl Limits {
    /// Applies limits saved as settings, if any.
    pub async fn load_settings(&self, pool: &sqlx::SqlitePool) -> Result<()> {
        if let Some(n) = crate::db::get_setting::<u32>(pool, SETTING_MAX_TRANSCODES).await? {
            self.transcode.set_max(n as usize);
        }
        if let Some(n) = crate::db::get_setting::<u32>(pool, SETTING_MAX_REMUX).await? {
            self.remux.set_max(n as usize);
        }
        Ok(())
    }

    pub fn new(transcode: usize, remux: usize) -> Self {
        Self {
            last_direct: Default::default(),
            transcode: SlotPool::new(transcode),
            remux: SlotPool::new(remux),
        }
    }

    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    pub fn touch_direct_play(&self) {
        self.last_direct.store(Self::now(), Ordering::Relaxed);
    }

    /// True when nothing is being played: no ffmpeg streams and no recent direct-play reads.
    pub fn playback_idle(&self) -> bool {
        self.transcode.active() == 0
            && self.remux.active() == 0
            && Self::now().saturating_sub(self.last_direct.load(Ordering::Relaxed)) > 30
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

/// Runs ffmpeg and streams its output. The stream ends when the client disconnects or `stop` is
/// cancelled (an admin stopped the playback); either way ffmpeg is killed and the slot freed.
/// `keep` lives as long as the stream (e.g. the now-playing registration).
pub fn stream_response(
    args: Vec<String>,
    slot: Slot,
    stop: CancellationToken,
    keep: impl Send + 'static,
) -> Result<Response<Body>> {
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
        _slot: slot,
        _keep: Box::new(keep),
    };
    let body = ReaderStream::with_capacity(stdout, 256 * 1024)
        .take_until(stop.cancelled_owned())
        .map(move |chunk| {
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
    _slot: Slot,
    _keep: Box<dyn Send>,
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
