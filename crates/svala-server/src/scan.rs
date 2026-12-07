//! Incremental library scanner: walks a root, probes new/changed files with bounded concurrency,
//! reads NFOs and sidecar subtitles, and stores the result.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tracing::{info, warn};

use crate::{db, names, nfo, probe};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum LibKind {
    Tv,
    Movies,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Sidecar {
    pub path: String,
    pub format: String,
    pub language: Option<String>,
    pub forced: bool,
}

#[derive(Debug, Default)]
pub struct Stats {
    pub files: usize,
    pub unchanged: usize,
    pub probed: usize,
    pub errors: usize,
    pub removed: u64,
}

const VIDEO_EXT: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "mov", "webm", "ts", "m2ts", "wmv", "mpg", "mpeg",
];
const SUB_EXT: &[&str] = &["srt", "ass", "ssa", "vtt"];
const SKIP_DIRS: &[&str] = &[
    "@eadir",
    "#recycle",
    "extras",
    "featurettes",
    "behind the scenes",
    "trailers",
    "samples",
    "sample",
];

struct Found {
    path: PathBuf,
    size: i64,
    mtime: i64,
}

fn walk(root: &Path) -> Vec<Found> {
    walkdir::WalkDir::new(root)
        .follow_links(true)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            !(e.file_type().is_dir()
                && e.depth() > 0
                && (name.starts_with('.') || SKIP_DIRS.contains(&name.as_str())))
        })
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| {
            let p = e.path();
            let ext = p
                .extension()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let stem = p
                .file_stem()
                .and_then(|x| x.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            VIDEO_EXT.contains(&ext.as_str())
                && !stem.ends_with("-trailer")
                && !stem.ends_with("-sample")
                && stem != "sample"
        })
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            let mtime = md
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_secs() as i64;
            Some(Found {
                path: e.into_path(),
                size: md.len() as i64,
                mtime,
            })
        })
        .collect()
}

fn lang_code(token: &str) -> Option<String> {
    let t = token.to_ascii_lowercase();
    let named = match t.as_str() {
        "english" | "eng" => Some("en"),
        "swedish" | "svenska" | "swe" => Some("sv"),
        "norwegian" | "nor" => Some("no"),
        "danish" | "dan" => Some("da"),
        "finnish" | "fin" => Some("fi"),
        _ => None,
    };
    if let Some(n) = named {
        return Some(n.into());
    }
    (t.len() == 2 && t.chars().all(|c| c.is_ascii_alphabetic())).then_some(t)
}

pub fn sidecars_for(video: &Path) -> Vec<Sidecar> {
    let (Some(dir), Some(stem)) = (video.parent(), video.file_stem().and_then(|s| s.to_str()))
    else {
        return vec![];
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut out = vec![];
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(stem) else {
            continue;
        };
        let Some((middle, ext)) = rest.rsplit_once('.') else {
            continue;
        };
        let ext = ext.to_ascii_lowercase();
        if !SUB_EXT.contains(&ext.as_str()) || !(middle.is_empty() || middle.starts_with('.')) {
            continue;
        }
        let tokens: Vec<&str> = middle.split('.').filter(|t| !t.is_empty()).collect();
        out.push(Sidecar {
            path: e.path().to_string_lossy().into_owned(),
            format: ext,
            language: tokens.iter().find_map(|t| lang_code(t)),
            forced: tokens.iter().any(|t| t.eq_ignore_ascii_case("forced")),
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn ids_json(ids: &std::collections::BTreeMap<String, String>) -> String {
    serde_json::to_string(ids).unwrap_or_else(|_| "{}".into())
}

/// The show folder for an episode: the first path component under the library root.
fn show_folder(root: &Path, file: &Path) -> PathBuf {
    let rel = file.strip_prefix(root).unwrap_or(file);
    let mut comps = rel.components();
    match (comps.next(), comps.next()) {
        (Some(first), Some(_)) => root.join(first),
        // A loose file directly in the root: give it its own pseudo-folder keyed by the file stem.
        _ => file.with_extension(""),
    }
}

async fn ensure_show(
    pool: &SqlitePool,
    folder: &Path,
    cache: &mut HashMap<PathBuf, i64>,
) -> Result<i64> {
    if let Some(id) = cache.get(folder) {
        return Ok(*id);
    }
    let folder_owned = folder.to_owned();
    let n =
        tokio::task::spawn_blocking(move || nfo::read(&folder_owned.join("tvshow.nfo"))).await?;
    let raw = folder
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (ftitle, fyear) = names::title_year(&raw);
    let n = n.unwrap_or_default();
    let id = db::upsert_show(
        pool,
        &folder.to_string_lossy(),
        n.title.as_deref().unwrap_or(&ftitle),
        n.year.or(fyear),
        n.plot.as_deref(),
        &ids_json(&n.ids),
    )
    .await?;
    cache.insert(folder.to_owned(), id);
    Ok(id)
}

pub async fn scan(
    pool: &SqlitePool,
    root: &Path,
    kind: LibKind,
    concurrency: usize,
) -> Result<Stats> {
    let root = root.canonicalize()?;
    let root_str = format!("{}/", root.display());
    let library_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    let kind_str = match kind {
        LibKind::Tv => "tv",
        LibKind::Movies => "movies",
    };
    let library_id =
        db::ensure_library(pool, &root.display().to_string(), kind_str, &library_name).await?;
    info!(root = %root.display(), ?kind, "walking");
    let walk_root = root.clone();
    let found = tokio::task::spawn_blocking(move || walk(&walk_root)).await?;
    let known = db::known_files(pool, &root_str).await?;
    let mut stats = Stats {
        files: found.len(),
        ..Default::default()
    };
    let seen: HashSet<String> = found
        .iter()
        .map(|f| f.path.to_string_lossy().into_owned())
        .collect();

    let todo: Vec<Found> = found
        .into_iter()
        .filter(|f| known.get(&*f.path.to_string_lossy()) != Some(&(f.size, f.mtime)))
        .collect();
    stats.unchanged = stats.files - todo.len();
    info!(files = stats.files, to_probe = todo.len(), "probing");

    // Probe + read NFO/sidecars concurrently (bounded); write to the DB sequentially.
    let mut results = futures_util::stream::iter(todo)
        .map(|f| async move {
            let media = probe::probe(&f.path).await;
            let p = f.path.clone();
            let (episode_nfo, movie_nfo, sidecars) = tokio::task::spawn_blocking(move || {
                let own = nfo::read(&p.with_extension("nfo"));
                let movie = own
                    .clone()
                    .or_else(|| p.parent().and_then(|d| nfo::read(&d.join("movie.nfo"))));
                (own, movie, sidecars_for(&p))
            })
            .await
            .unwrap_or_default();
            (f, media, episode_nfo, movie_nfo, sidecars)
        })
        .buffer_unordered(concurrency.max(1));

    let mut show_cache = HashMap::new();
    let mut done = 0usize;
    while let Some((f, media, episode_nfo, movie_nfo, sidecars)) = results.next().await {
        done += 1;
        if done.is_multiple_of(100) {
            info!(done, "progress");
        }
        let path = f.path.to_string_lossy().into_owned();
        let (media_json, err) = match &media {
            Ok(m) => (Some(serde_json::to_string(m)?), None),
            Err(e) => {
                warn!(%path, error = %e, "probe failed");
                stats.errors += 1;
                (None, Some(e.to_string()))
            }
        };
        stats.probed += 1;
        let stem = f
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let sidecars = serde_json::to_string(&sidecars)?;

        match kind {
            LibKind::Tv => {
                let show_id =
                    ensure_show(pool, &show_folder(&root, &f.path), &mut show_cache).await?;
                let n = episode_nfo.unwrap_or_default();
                let se = names::season_episode(&stem);
                db::upsert_item(
                    pool,
                    &db::NewItem {
                        kind: "episode",
                        show_id: Some(show_id),
                        season: n.season.or(se.map(|x| x.0)),
                        episode: n.episode.or(se.map(|x| x.1)),
                        title: n.title.as_deref().unwrap_or(&stem),
                        year: n.year,
                        plot: n.plot.as_deref(),
                        ids: &ids_json(&n.ids),
                        path: &path,
                        size: f.size,
                        mtime: f.mtime,
                        media: media_json.as_deref(),
                        sidecars: &sidecars,
                        probe_error: err.as_deref(),
                    },
                )
                .await?;
            }
            LibKind::Movies => {
                let n = movie_nfo.unwrap_or_default();
                let parent = f.path.parent().filter(|p| *p != root);
                let raw = parent
                    .and_then(|p| p.file_name())
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| stem.clone());
                let (ftitle, fyear) = names::title_year(&raw);
                db::upsert_item(
                    pool,
                    &db::NewItem {
                        kind: "movie",
                        show_id: None,
                        season: None,
                        episode: None,
                        title: n.title.as_deref().unwrap_or(&ftitle),
                        year: n.year.or(fyear),
                        plot: n.plot.as_deref(),
                        ids: &ids_json(&n.ids),
                        path: &path,
                        size: f.size,
                        mtime: f.mtime,
                        media: media_json.as_deref(),
                        sidecars: &sidecars,
                        probe_error: err.as_deref(),
                    },
                )
                .await?;
            }
        }
    }
    stats.removed = db::delete_missing(pool, &root_str, &seen).await?;
    db::assign_library(pool, &root_str, library_id).await?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_detection() {
        let dir = std::env::temp_dir().join(format!("svala-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "Ep.S01E01.mkv",
            "Ep.S01E01.srt",
            "Ep.S01E01.sv.srt",
            "Ep.S01E01.en.forced.ass",
            "Ep.S01E01x.srt",
            "Ep.S01E01.nfo",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let s = sidecars_for(&dir.join("Ep.S01E01.mkv"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(s.len(), 3);
        assert!(
            s.iter()
                .any(|x| x.language.as_deref() == Some("sv") && x.format == "srt")
        );
        assert!(
            s.iter()
                .any(|x| x.language.as_deref() == Some("en") && x.forced && x.format == "ass")
        );
    }
}
