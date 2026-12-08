//! Embedded text subtitles, extracted to WebVTT on disk.
//!
//! Embedded subtitle packets are spread through the whole file, so extracting even one track means
//! reading the entire file (slow over a network share). We therefore extract *all* text tracks of a
//! file in a single ffmpeg pass and keep them on disk:
//! - on demand when a player opens an item (so they are usually ready before a track is picked), and
//! - by a low-priority background worker that walks the library, newest files first, pausing while
//!   anything is playing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Serialize;
use sqlx::SqlitePool;
use tracing::{info, warn};

use crate::db::{self, ItemRow};
use crate::probe::{MediaInfo, SubStream};
use crate::stream::Limits;

/// Subtitle codecs ffmpeg can convert to WebVTT.
pub const TEXT_SUBS: &[&str] = &["subrip", "ass", "ssa", "mov_text", "webvtt", "text"];

pub fn is_text(s: &SubStream) -> bool {
    TEXT_SUBS.contains(&s.codec.as_str())
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Progress {
    pub total: usize,
    pub done: usize,
    pub failed: usize,
    pub current: Option<String>,
    pub paused_for_playback: bool,
    pub enabled: bool,
}

/// Settings key for the on/off switch.
pub const SETTING_BACKGROUND: &str = "background_subtitle_extraction";

pub struct SubStore {
    root: PathBuf,
    locks: Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>,
    /// Items a player is currently waiting on; the background worker yields to these.
    foreground: Mutex<std::collections::HashSet<i64>>,
    pub progress: Mutex<Progress>,
    /// Background extraction on/off (persisted as a setting; on by default).
    enabled: std::sync::atomic::AtomicBool,
}

/// Removes an item from the foreground set when the on-demand extraction ends.
struct ForegroundGuard<'a>(&'a SubStore, i64);

impl Drop for ForegroundGuard<'_> {
    fn drop(&mut self) {
        self.0.foreground.lock().unwrap().remove(&self.1);
    }
}

impl SubStore {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            locks: Default::default(),
            foreground: Default::default(),
            progress: Default::default(),
            enabled: std::sync::atomic::AtomicBool::new(true),
        }
    }

    pub fn background_enabled(&self) -> bool {
        self.enabled.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_background_enabled(&self, on: bool) {
        self.enabled.store(on, std::sync::atomic::Ordering::Relaxed);
        self.progress.lock().unwrap().enabled = on;
    }

    /// Directory for one version of a file; a changed file (size/mtime) gets a fresh directory.
    fn dir(&self, row: &ItemRow) -> PathBuf {
        self.root
            .join(row.id.to_string())
            .join(format!("{}-{}", row.size, row.mtime))
    }

    pub fn is_ready(&self, row: &ItemRow) -> bool {
        self.dir(row).join("done").exists()
    }

    pub fn has_failed(&self, row: &ItemRow) -> bool {
        self.dir(row).join("failed").exists()
    }

    fn lock_for(&self, id: i64) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap().entry(id).or_default().clone()
    }

    /// Extract all text tracks of the item unless already done. Concurrent callers for the same item
    /// wait for the first extraction instead of starting their own.
    pub async fn ensure(&self, row: &ItemRow, media: &MediaInfo, background: bool) -> Result<()> {
        if self.is_ready(row) {
            return Ok(());
        }
        let _fg = (!background).then(|| {
            self.foreground.lock().unwrap().insert(row.id);
            ForegroundGuard(self, row.id)
        });
        let lock = self.lock_for(row.id);
        let _guard = lock.lock().await;
        if self.is_ready(row) {
            return Ok(());
        }
        let tracks: Vec<u32> = media
            .subtitles
            .iter()
            .filter(|s| is_text(s))
            .map(|s| s.index)
            .collect();
        let dir = self.dir(row);
        // Drop extractions of older versions of this file.
        if let Some(parent) = dir.parent() {
            let _ = tokio::fs::remove_dir_all(parent).await;
        }
        tokio::fs::create_dir_all(&dir).await?;
        if !tracks.is_empty()
            && let Err(e) = extract(&row.path, &tracks, &dir, background).await
        {
            // Remember the failure so the background worker doesn't re-read the whole file every pass.
            let _ = tokio::fs::write(dir.join("failed"), format!("{e:#}")).await;
            return Err(e);
        }
        tokio::fs::write(dir.join("done"), b"").await?;
        Ok(())
    }

    pub async fn get(&self, row: &ItemRow, media: &MediaInfo, index: u32) -> Result<Vec<u8>> {
        if !media
            .subtitles
            .iter()
            .any(|s| s.index == index && is_text(s))
        {
            bail!("stream {index} is not a text subtitle");
        }
        self.ensure(row, media, false).await?;
        tokio::fs::read(self.dir(row).join(format!("{index}.vtt")))
            .await
            .context("reading extracted subtitle")
    }

    /// Start extraction for an item without waiting (used when a player opens it).
    pub fn prefetch(self: &Arc<Self>, row: ItemRow, media: MediaInfo) {
        if self.is_ready(&row) || !media.subtitles.iter().any(is_text) {
            return;
        }
        let store = self.clone();
        tokio::spawn(async move {
            if let Err(e) = store.ensure(&row, &media, false).await {
                warn!(id = row.id, error = %e, "subtitle prefetch failed");
            }
        });
    }
}

/// One ffmpeg pass, one WebVTT output per track. Outputs are written to temp names and renamed,
/// so a half-finished extraction is never served.
async fn extract(
    path: &str,
    tracks: &[u32],
    dir: &std::path::Path,
    background: bool,
) -> Result<()> {
    let mut cmd = if background {
        let mut c = tokio::process::Command::new("nice");
        c.args(["-n", "15", "ffmpeg"]);
        c
    } else {
        tokio::process::Command::new("ffmpeg")
    };
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
        .arg(path);
    for t in tracks {
        cmd.args(["-map", &format!("0:{t}"), "-c:s", "webvtt", "-f", "webvtt"])
            .arg(dir.join(format!("{t}.vtt.tmp")));
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(1800), cmd.output())
        .await
        .context("subtitle extraction timed out")??;
    if !out.status.success() {
        bail!(
            "ffmpeg subtitle extraction failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    for t in tracks {
        tokio::fs::rename(
            dir.join(format!("{t}.vtt.tmp")),
            dir.join(format!("{t}.vtt")),
        )
        .await?;
    }
    Ok(())
}

/// Resolves when the background worker should stop working on `current`: playback started, or a
/// player is waiting for a different item's subtitles.
async fn preempted(store: &SubStore, limits: &Limits, current: i64) {
    loop {
        let other_foreground = store
            .foreground
            .lock()
            .unwrap()
            .iter()
            .any(|id| *id != current);
        if other_foreground || !limits.playback_idle() || !store.background_enabled() {
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Background pass over the library. Runs forever; re-checks for new files every 10 minutes.
pub async fn run_worker(store: Arc<SubStore>, pool: SqlitePool, limits: Limits) {
    loop {
        while !store.background_enabled() {
            store.progress.lock().unwrap().current = None;
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let mut todo: Vec<(ItemRow, MediaInfo)> = match db::all_items(&pool).await {
            Ok(items) => items
                .into_iter()
                .filter_map(|r| r.media().map(|m| (r, m)))
                .filter(|(r, m)| {
                    m.subtitles.iter().any(is_text) && !store.is_ready(r) && !store.has_failed(r)
                })
                .collect(),
            Err(e) => {
                warn!(error = %e, "subtitle worker: listing items failed");
                vec![]
            }
        };
        // Newest files first: they're the most likely to be watched soon.
        todo.sort_by_key(|(r, _)| std::cmp::Reverse(r.mtime));
        *store.progress.lock().unwrap() = Progress {
            total: todo.len(),
            enabled: true,
            ..Default::default()
        };
        if !todo.is_empty() {
            info!(
                files = todo.len(),
                "subtitle worker: extracting embedded subtitles"
            );
        }
        let mut i = 0;
        while i < todo.len() {
            let (row, media) = &todo[i];
            if !store.background_enabled() {
                break; // Switched off: the outer loop waits, then rebuilds the list.
            }
            // Wait until nothing is playing and no player is waiting on another extraction.
            loop {
                let busy = !limits.playback_idle() || !store.foreground.lock().unwrap().is_empty();
                store.progress.lock().unwrap().paused_for_playback = busy;
                if !busy {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            store.progress.lock().unwrap().current = Some(row.title.clone());
            let res = tokio::select! {
                r = store.ensure(row, media, true) => r,
                _ = preempted(&store, &limits, row.id) => {
                    // Dropping the extraction kills its ffmpeg; retry this file once things are quiet.
                    info!(id = row.id, "subtitle worker: yielding (playback, player request or switched off)");
                    continue;
                }
            };
            let mut p = store.progress.lock().unwrap();
            p.done += 1;
            if let Err(e) = res {
                p.failed += 1;
                warn!(id = row.id, error = %e, "subtitle worker: extraction failed");
            }
            i += 1;
        }
        store.progress.lock().unwrap().current = None;
        // Re-check for new files every 10 minutes (sooner if switched off and on again).
        for _ in 0..300 {
            if !store.background_enabled() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

/// Shifts a WebVTT document for a stream that starts `start` seconds into the file: cues that
/// ended before it are dropped, the rest move earlier by `start` (clamped at zero).
pub fn shift_vtt(vtt: &str, start: f64) -> String {
    if start <= 0.0 {
        return vtt.to_owned();
    }
    fn parse(t: &str) -> Option<f64> {
        let mut parts: Vec<&str> = t.trim().split(':').collect();
        let secs: f64 = parts.pop()?.replace(',', ".").parse().ok()?;
        let mut total = secs;
        for (mult, p) in [60.0, 3600.0].iter().zip(parts.iter().rev()) {
            total += mult * p.parse::<f64>().ok()?;
        }
        Some(total)
    }
    fn fmt(t: f64) -> String {
        let ms = (t.max(0.0) * 1000.0).round() as u64;
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    }
    let text = vtt.replace("\r\n", "\n");
    let mut out: Vec<String> = vec![];
    for block in text.split("\n\n") {
        let Some(timing) = block.lines().position(|l| l.contains("-->")) else {
            out.push(block.to_owned()); // header, NOTE, STYLE
            continue;
        };
        let lines: Vec<&str> = block.lines().collect();
        let (a, rest) = lines[timing].split_once("-->").unwrap_or_default();
        let mut rest = rest.trim().splitn(2, ' ');
        let (b, settings) = (rest.next().unwrap_or(""), rest.next());
        let (Some(from), Some(to)) = (parse(a), parse(b)) else {
            out.push(block.to_owned());
            continue;
        };
        if to <= start {
            continue;
        }
        let mut cue: Vec<String> = lines[..timing].iter().map(|l| l.to_string()).collect();
        let mut line = format!("{} --> {}", fmt(from - start), fmt(to - start));
        if let Some(st) = settings {
            line.push(' ');
            line.push_str(st);
        }
        cue.push(line);
        cue.extend(lines[timing + 1..].iter().map(|l| l.to_string()));
        out.push(cue.join("\n"));
    }
    out.join("\n\n")
}

#[cfg(test)]
mod shift_tests {
    use super::shift_vtt;

    #[test]
    fn cues_move_with_the_stream_start() {
        let vtt = "WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.000\nGone\n\n2\n00:01:05.500 --> 00:01:07.000 line:90%\nKept\n\n01:00.000 --> 01:10.000\nStraddles";
        assert_eq!(
            shift_vtt(vtt, 62.0),
            "WEBVTT\n\n2\n00:00:03.500 --> 00:00:05.000 line:90%\nKept\n\n00:00:00.000 --> 00:00:08.000\nStraddles"
        );
        assert_eq!(shift_vtt(vtt, 0.0), vtt);
    }
}
