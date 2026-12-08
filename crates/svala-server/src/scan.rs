//! Incremental library scanner: walks a root, probes new/changed files with bounded concurrency,
//! reads NFOs and sidecar subtitles, and stores the result.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tracing::{info, warn};

use crate::{artwork, db, names, nfo, probe};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum LibKind {
    Tv,
    Movies,
    /// Series and movies side by side (see [`is_episode`]).
    Mixed,
}

/// Whether a video in a mixed library is an episode: named `S01E02`-style, or inside a season
/// folder. Anything else is a movie.
fn is_episode(root: &Path, path: &Path) -> bool {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    if names::season_episode(&stem).is_some() {
        return true;
    }
    path.strip_prefix(root)
        .ok()
        .and_then(Path::parent)
        .is_some_and(|dir| {
            dir.components()
                .skip(1)
                .any(|c| names::season_folder(&c.as_os_str().to_string_lossy()).is_some())
        })
}

impl LibKind {
    /// Whether this file is an episode (else a movie).
    fn episode(self, root: &Path, path: &Path) -> bool {
        match self {
            LibKind::Tv => true,
            LibKind::Movies => false,
            LibKind::Mixed => is_episode(root, path),
        }
    }
}

/// Whether a movie's folder holds just this movie (named by the folder) rather than several
/// (a collection, named by file). Parts like `cd1`/`cd2` count as one.
fn own_folder(path: &Path) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    let titles: HashSet<String> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| VIDEO_EXT.contains(&e.to_string_lossy().to_lowercase().as_str()))
        })
        .filter_map(|p| {
            p.file_stem().map(|s| {
                let s = s.to_string_lossy();
                names::part(&s).map_or_else(|| s.into_owned(), |(rest, _)| rest)
            })
        })
        .collect();
    titles.len() <= 1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Sidecar {
    pub path: String,
    pub format: String,
    pub language: Option<String>,
    pub forced: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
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

/// Video files to scan, and image files (artwork candidates), under `root`.
fn walk(root: &Path) -> (Vec<Found>, Vec<artwork::ImageFile>) {
    let mut images = vec![];
    let videos = walkdir::WalkDir::new(root)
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
            if artwork::is_image(p) {
                if let Some((size, mtime)) = size_mtime(e) {
                    images.push(artwork::ImageFile {
                        path: p.to_owned(),
                        size,
                        mtime,
                    });
                }
                return false;
            }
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
            let (size, mtime) = size_mtime(&e)?;
            Some(Found {
                path: e.into_path(),
                size,
                mtime,
            })
        })
        .collect();
    (videos, images)
}

fn size_mtime(e: &walkdir::DirEntry) -> Option<(i64, i64)> {
    let md = e.metadata().ok()?;
    let mtime = md
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    Some((md.len() as i64, mtime))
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

/// Bump to re-derive every file's names on the next scan (without re-probing), after changing
/// how names are parsed.
const NAMES_VERSION: i64 = 3;

fn nfo_json(n: Option<nfo::Nfo>) -> Option<String> {
    n.and_then(|n| serde_json::to_string(&n).ok())
}

/// What a show folder's name (and `tvshow.nfo`, if any) says. Blocking: reads the NFO.
fn show_sources(folder: &Path) -> db::Sources {
    let raw = folder
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (file_title, file_year) = names::title_year(&raw);
    db::Sources {
        file_title,
        file_year,
        file_ids: ids_json(&names::ids(&raw)),
        nfo: nfo_json(nfo::read(&folder.join("tvshow.nfo"))),
        ..Default::default()
    }
}

/// What a video file's name (and its NFO, if any) says. Blocking: reads the NFO.
fn file_sources(kind: LibKind, root: &Path, path: &Path) -> db::Sources {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if kind.episode(root, path) {
        {
            let se = names::season_episode(&stem);
            let file_title = names::episode_title(&stem).unwrap_or_else(|| match se {
                Some((_, e)) => format!("Episode {e}"),
                None => names::title_year(&stem).0,
            });
            db::Sources {
                file_title,
                file_year: None,
                file_ids: ids_json(&names::ids(&stem)),
                file_season: se.map(|x| x.0),
                file_episode: se.map(|x| x.1),
                nfo: nfo_json(nfo::read(&path.with_extension("nfo"))),
            }
        }
    } else {
        {
            let nfo = nfo::read(&path.with_extension("nfo"))
                .or_else(|| path.parent().and_then(|d| nfo::read(&d.join("movie.nfo"))));
            // A movie in its own folder is named by the folder; a loose file, or one of several in
            // a folder, by itself.
            let raw = path
                .parent()
                .filter(|p| *p != root && own_folder(path))
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                // A part of a film split over several files (`cd1`) is named without the marker.
                .unwrap_or_else(|| {
                    names::part(&stem).map_or_else(|| stem.clone(), |(rest, _)| rest)
                });
            let (file_title, file_year) = names::title_year(&raw);
            let mut ids = names::ids(&stem);
            ids.extend(names::ids(&raw));
            db::Sources {
                file_title,
                file_year,
                file_ids: ids_json(&ids),
                nfo: nfo_json(nfo),
                ..Default::default()
            }
        }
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
    let src = tokio::task::spawn_blocking(move || show_sources(&folder_owned)).await?;
    let id = db::upsert_show(pool, &folder.to_string_lossy(), &src).await?;
    cache.insert(folder.to_owned(), id);
    Ok(id)
}

impl LibKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LibKind::Tv => "tv",
            LibKind::Movies => "movies",
            LibKind::Mixed => "mixed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tv" => Some(LibKind::Tv),
            "movies" => Some(LibKind::Movies),
            "mixed" => Some(LibKind::Mixed),
            _ => None,
        }
    }
}

/// Live progress and cancellation for a running scan.
#[derive(Debug, Default)]
pub struct ScanCtl {
    pub cancel: AtomicBool,
    /// Files processed so far.
    pub done: AtomicUsize,
    /// New or changed files to process; unknown (`None`) while walking the folder.
    pub total: Mutex<Option<usize>>,
    /// File being processed.
    pub current: Mutex<Option<String>>,
}

/// Returned (as the error) when a scan was cancelled.
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("scan cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// Scans a folder, registering it as a library first if needed (CLI and tests).
pub async fn scan(
    pool: &SqlitePool,
    root: &Path,
    kind: LibKind,
    concurrency: usize,
) -> Result<Stats> {
    let root = root.canonicalize()?;
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    let path = root.display().to_string();
    db::ensure_library(pool, &path, kind.as_str(), &name).await?;
    let lib = db::libraries(pool, db::Access::ALL)
        .await?
        .into_iter()
        .find(|l| l.path == path)
        .ok_or_else(|| anyhow::anyhow!("library vanished"))?;
    scan_library(pool, &lib, concurrency, &ScanCtl::default()).await
}

/// Incrementally scans one library.
pub async fn scan_library(
    pool: &SqlitePool,
    lib: &db::LibraryRow,
    concurrency: usize,
    ctl: &ScanCtl,
) -> Result<Stats> {
    let kind = LibKind::parse(&lib.kind)
        .ok_or_else(|| anyhow::anyhow!("unknown library kind {}", lib.kind))?;
    let root = PathBuf::from(&lib.path);
    anyhow::ensure!(
        tokio::fs::metadata(&root).await.is_ok_and(|m| m.is_dir()),
        "The folder {} can't be read. Is the network share mounted?",
        root.display()
    );
    let root_str = format!("{}/", root.display());
    let library_id = lib.id;
    info!(root = %root.display(), ?kind, "walking");
    let walk_root = root.clone();
    let (found, images) = tokio::task::spawn_blocking(move || walk(&walk_root)).await?;
    let known = db::known_files(pool, &root_str).await?;
    // An unmounted network share looks like an empty folder. Never treat that as "everything was
    // deleted": it would drop the library and everyone's watch state.
    anyhow::ensure!(
        !found.is_empty() || known.is_empty(),
        "Found no video files in {}, but the library had {}. Is the network share mounted? Nothing was removed.",
        root.display(),
        known.len()
    );
    let mut stats = Stats {
        files: found.len(),
        ..Default::default()
    };
    let seen: HashSet<String> = found
        .iter()
        .map(|f| f.path.to_string_lossy().into_owned())
        .collect();

    let (todo, unchanged): (Vec<Found>, Vec<Found>) = found
        .into_iter()
        .partition(|f| known.get(&*f.path.to_string_lossy()) != Some(&(f.size, f.mtime)));
    let unchanged: Vec<PathBuf> = unchanged.into_iter().map(|f| f.path).collect();
    stats.unchanged = stats.files - todo.len();
    *ctl.total.lock().unwrap() = Some(todo.len());
    info!(files = stats.files, to_probe = todo.len(), "probing");

    // Probe + read NFO/sidecars concurrently (bounded); write to the DB sequentially.
    let mut results = futures_util::stream::iter(todo)
        .map(|f| {
            let r = root.clone();
            async move {
                let media = probe::probe(&f.path).await;
                let p = f.path.clone();
                let (sources, sidecars) = tokio::task::spawn_blocking(move || {
                    (file_sources(kind, &r, &p), sidecars_for(&p))
                })
                .await
                .unwrap_or_default();
                (f, media, sources, sidecars)
            }
        })
        .buffer_unordered(concurrency.max(1));

    let mut show_cache = HashMap::new();
    let mut done = 0usize;
    while let Some((f, media, sources, sidecars)) = results.next().await {
        if ctl.cancel.load(Ordering::Relaxed) {
            return Err(Cancelled.into());
        }
        done += 1;
        ctl.done.store(done, Ordering::Relaxed);
        *ctl.current.lock().unwrap() = f.path.file_name().map(|n| n.to_string_lossy().into_owned());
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
        let sidecars = serde_json::to_string(&sidecars)?;
        let episode = kind.episode(&root, &f.path);
        let show_id = if episode {
            Some(ensure_show(pool, &show_folder(&root, &f.path), &mut show_cache).await?)
        } else {
            None
        };
        db::upsert_item(
            pool,
            &db::NewItem {
                kind: if episode { "episode" } else { "movie" },
                show_id,
                sources: &sources,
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

    // After a change to name parsing, re-derive the names of unchanged files too (no probing).
    let names_version: i64 = sqlx::query_scalar("SELECT names_version FROM libraries WHERE id = ?")
        .bind(library_id)
        .fetch_optional(pool)
        .await?
        .unwrap_or(NAMES_VERSION);
    if names_version < NAMES_VERSION {
        info!(files = unchanged.len(), "re-deriving names");
        let mut renamed = futures_util::stream::iter(unchanged)
            .map(|p| {
                let r = root.clone();
                async move {
                    let path = p.clone();
                    let src = tokio::task::spawn_blocking(move || file_sources(kind, &r, &path))
                        .await
                        .unwrap_or_default();
                    (p, src)
                }
            })
            .buffer_unordered(concurrency.max(1));
        while let Some((p, src)) = renamed.next().await {
            if ctl.cancel.load(Ordering::Relaxed) {
                return Err(Cancelled.into());
            }
            let episode = kind.episode(&root, &p);
            let show_id = if episode {
                Some(ensure_show(pool, &show_folder(&root, &p), &mut show_cache).await?)
            } else {
                None
            };
            let item_kind = if episode { "episode" } else { "movie" };
            db::update_item_sources(pool, &p.to_string_lossy(), item_kind, show_id, &src).await?;
        }
        sqlx::query("UPDATE libraries SET names_version = ? WHERE id = ?")
            .bind(NAMES_VERSION)
            .bind(library_id)
            .execute(pool)
            .await?;
    }
    stats.removed = db::delete_missing(pool, &root_str, &seen).await?;
    db::assign_library(pool, &root_str, library_id).await?;
    db::refresh_display(pool, db::use_nfo(pool).await?).await?;
    let artwork = artwork::sync_library(pool, library_id, &images).await?;
    info!(artwork, "artwork matched");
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
