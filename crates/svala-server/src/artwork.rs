//! Artwork: finds posters, backdrops, logos and thumbnails next to the media (the Kodi / Jellyfin /
//! *arr naming conventions), records them in `images`, and serves them resized.
//!
//! Each artwork slot (a show's poster, a season's poster, a movie's backdrop, an episode's thumb,
//! ...) holds at most one image. Local files win over downloaded ones.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::Semaphore;

pub const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png", "webp"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Poster,
    Backdrop,
    Logo,
    Banner,
    /// An episode still.
    Thumb,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Poster => "poster",
            Kind::Backdrop => "backdrop",
            Kind::Logo => "logo",
            Kind::Banner => "banner",
            Kind::Thumb => "thumb",
        }
    }
}

/// What an image belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Owner {
    Show(i64),
    Season(i64, i64),
    Item(i64),
}

/// An image file found while walking a library.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageFile {
    pub path: PathBuf,
    pub size: i64,
    pub mtime: i64,
}

impl ImageFile {
    /// Changes whenever the file does; part of image URLs so they can be cached forever.
    pub fn version(&self) -> String {
        format!("{:x}{:x}", self.mtime, self.size)
    }
}

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXT.contains(&e.to_ascii_lowercase().as_str()))
}

/// Generic names in a show or single-movie folder, best first per kind.
const FOLDER_NAMES: &[(&str, Kind)] = &[
    ("poster", Kind::Poster),
    ("folder", Kind::Poster),
    ("cover", Kind::Poster),
    ("movie", Kind::Poster),
    ("fanart", Kind::Backdrop),
    ("backdrop", Kind::Backdrop),
    ("background", Kind::Backdrop),
    ("landscape", Kind::Backdrop),
    ("clearlogo", Kind::Logo),
    ("logo", Kind::Logo),
    ("banner", Kind::Banner),
];

/// `<video name>-<suffix>` next to a video, best first per kind.
const SUFFIXES: &[(&str, Kind)] = &[
    ("poster", Kind::Poster),
    ("cover", Kind::Poster),
    ("thumb", Kind::Thumb),
    ("fanart", Kind::Backdrop),
    ("backdrop", Kind::Backdrop),
    ("background", Kind::Backdrop),
    ("landscape", Kind::Backdrop),
    ("clearlogo", Kind::Logo),
    ("logo", Kind::Logo),
    ("banner", Kind::Banner),
];

fn stem_lower(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Season number of a season folder ("Season 1", "Season 01", "S01", "Specials").
fn season_folder(name: &str) -> Option<i64> {
    let n = name.trim().to_lowercase();
    if n == "specials" || n == "extras season" {
        return Some(0);
    }
    let digits = n
        .strip_prefix("season")
        .or_else(|| n.strip_prefix('s'))?
        .trim_start_matches([' ', '_', '.', '-']);
    digits.parse().ok()
}

/// `season01-poster`, `season1`, `season-specials-poster`, `season-all-poster` (ignored).
fn season_image(stem: &str) -> Option<i64> {
    let rest = stem.strip_prefix("season")?;
    let rest = rest.strip_suffix("-poster").unwrap_or(rest);
    if rest == "-specials" {
        return Some(0);
    }
    rest.parse().ok()
}

/// Picks the best image of each kind from `(name, kind)` matches.
fn pick<'a>(
    out: &mut HashMap<(Owner, Kind), &'a ImageFile>,
    owner: Owner,
    found: impl IntoIterator<Item = (usize, Kind, &'a ImageFile)>,
) {
    let mut best: HashMap<Kind, (usize, &ImageFile)> = HashMap::new();
    for (rank, kind, f) in found {
        match best.get(&kind) {
            Some((r, _)) if *r <= rank => {}
            _ => {
                best.insert(kind, (rank, f));
            }
        }
    }
    for (kind, (_, f)) in best {
        out.insert((owner, kind), f);
    }
}

/// Matches image files to shows, seasons and items.
///
/// - `shows`: (id, folder)
/// - `items`: (id, video path, is_movie)
pub fn assign<'a>(
    images: &'a [ImageFile],
    shows: &[(i64, PathBuf)],
    items: &[(i64, PathBuf, bool)],
) -> HashMap<(Owner, Kind), &'a ImageFile> {
    let mut by_dir: HashMap<&Path, Vec<&ImageFile>> = HashMap::new();
    for f in images {
        if let Some(d) = f.path.parent() {
            by_dir.entry(d).or_default().push(f);
        }
    }
    let mut videos_in_dir: HashMap<&Path, usize> = HashMap::new();
    for (_, p, _) in items {
        if let Some(d) = p.parent() {
            *videos_in_dir.entry(d).or_default() += 1;
        }
    }
    let generic = |files: &[&'a ImageFile]| -> Vec<(usize, Kind, &'a ImageFile)> {
        files
            .iter()
            .filter_map(|f| {
                let s = stem_lower(&f.path);
                FOLDER_NAMES
                    .iter()
                    .position(|(n, _)| *n == s)
                    .map(|i| (i, FOLDER_NAMES[i].1, *f))
            })
            .collect()
    };

    let mut out = HashMap::new();
    for (id, folder) in shows {
        let files = by_dir
            .get(folder.as_path())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        pick(&mut out, Owner::Show(*id), generic(files));
        // Season posters in the show folder...
        let mut seasons: HashMap<i64, Vec<(usize, Kind, &ImageFile)>> = HashMap::new();
        for f in files {
            if let Some(n) = season_image(&stem_lower(&f.path)) {
                seasons.entry(n).or_default().push((0, Kind::Poster, *f));
            }
        }
        // ...or as folder.jpg / poster.jpg inside the season folder (lower priority).
        for (dir, files) in &by_dir {
            if dir.parent() != Some(folder.as_path()) {
                continue;
            }
            let Some(n) = dir
                .file_name()
                .and_then(|n| season_folder(&n.to_string_lossy()))
            else {
                continue;
            };
            for (rank, kind, f) in generic(files) {
                if kind == Kind::Poster {
                    seasons.entry(n).or_default().push((10 + rank, kind, f));
                }
            }
        }
        for (n, found) in seasons {
            pick(&mut out, Owner::Season(*id, n), found);
        }
    }

    for (id, path, is_movie) in items {
        let Some(dir) = path.parent() else { continue };
        let files = by_dir.get(dir).map(Vec::as_slice).unwrap_or(&[]);
        let stem = stem_lower(path);
        let mut found: Vec<(usize, Kind, &ImageFile)> = vec![];
        for f in files {
            let s = stem_lower(&f.path);
            if s == stem {
                // `<video>.jpg`: a movie's poster or an episode's thumb.
                found.push((0, if *is_movie { Kind::Poster } else { Kind::Thumb }, *f));
            } else if let Some(suffix) = s.strip_prefix(&stem).and_then(|r| r.strip_prefix('-'))
                && let Some(i) = SUFFIXES.iter().position(|(n, _)| *n == suffix)
            {
                found.push((1 + i, SUFFIXES[i].1, *f));
            }
        }
        // A movie alone in its folder also owns the folder's generic artwork.
        if *is_movie && videos_in_dir.get(dir) == Some(&1) {
            found.extend(generic(files).into_iter().map(|(r, k, f)| (100 + r, k, f)));
        }
        pick(&mut out, Owner::Item(*id), found);
    }
    out
}

#[derive(sqlx::FromRow)]
struct Existing {
    id: i64,
    show_id: Option<i64>,
    item_id: Option<i64>,
    season: Option<i64>,
    kind: String,
    source: String,
    path: String,
    version: String,
}

impl Existing {
    fn owner(&self) -> Option<Owner> {
        match (self.show_id, self.item_id, self.season) {
            (Some(s), None, None) => Some(Owner::Show(s)),
            (Some(s), None, Some(n)) => Some(Owner::Season(s, n)),
            (None, Some(i), _) => Some(Owner::Item(i)),
            _ => None,
        }
    }
}

fn owner_cols(o: Owner) -> (Option<i64>, Option<i64>, Option<i64>) {
    match o {
        Owner::Show(s) => (Some(s), None, None),
        Owner::Season(s, n) => (Some(s), None, Some(n)),
        Owner::Item(i) => (None, Some(i), None),
    }
}

/// Brings a library's local artwork in line with the image files found by a scan. Downloaded
/// artwork is only replaced where a local file now exists.
pub async fn sync_library(
    pool: &SqlitePool,
    library_id: i64,
    images: &[ImageFile],
) -> Result<usize> {
    let shows: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, folder FROM shows WHERE library_id = ?")
            .bind(library_id)
            .fetch_all(pool)
            .await?;
    let items: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id, path, kind FROM items WHERE library_id = ?")
            .bind(library_id)
            .fetch_all(pool)
            .await?;
    let shows: Vec<(i64, PathBuf)> = shows.into_iter().map(|(i, f)| (i, f.into())).collect();
    let items: Vec<(i64, PathBuf, bool)> = items
        .into_iter()
        .map(|(i, p, k)| (i, p.into(), k == "movie"))
        .collect();
    let wanted = assign(images, &shows, &items);

    let existing: Vec<Existing> = sqlx::query_as(
        "SELECT id, show_id, item_id, season, kind, source, path, version FROM images
         WHERE show_id IN (SELECT id FROM shows WHERE library_id = ?)
            OR item_id IN (SELECT id FROM items WHERE library_id = ?)",
    )
    .bind(library_id)
    .bind(library_id)
    .fetch_all(pool)
    .await?;
    let mut tx = pool.begin().await?;
    let mut have: HashSet<(Owner, Kind)> = HashSet::new();
    for e in &existing {
        let (Some(owner), Some(kind)) = (e.owner(), parse_kind(&e.kind)) else {
            continue;
        };
        match wanted.get(&(owner, kind)) {
            Some(f) => {
                have.insert((owner, kind));
                let path = f.path.to_string_lossy();
                if e.source != "local" || e.path != path || e.version != f.version() {
                    sqlx::query(
                        "UPDATE images SET source = 'local', path = ?, version = ? WHERE id = ?",
                    )
                    .bind(&*path)
                    .bind(f.version())
                    .bind(e.id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
            None if e.source == "local" => {
                sqlx::query("DELETE FROM images WHERE id = ?")
                    .bind(e.id)
                    .execute(&mut *tx)
                    .await?;
            }
            None => {}
        }
    }
    for ((owner, kind), f) in &wanted {
        if have.contains(&(*owner, *kind)) {
            continue;
        }
        let (show_id, item_id, season) = owner_cols(*owner);
        sqlx::query(
            "INSERT INTO images (show_id, item_id, season, kind, source, path, version)
             VALUES (?, ?, ?, ?, 'local', ?, ?)",
        )
        .bind(show_id)
        .bind(item_id)
        .bind(season)
        .bind(kind.as_str())
        .bind(f.path.to_string_lossy())
        .bind(f.version())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(wanted.len())
}

pub fn parse_kind(s: &str) -> Option<Kind> {
    Some(match s {
        "poster" => Kind::Poster,
        "backdrop" => Kind::Backdrop,
        "logo" => Kind::Logo,
        "banner" => Kind::Banner,
        "thumb" => Kind::Thumb,
        _ => return None,
    })
}

/// Widths images are resized to; requests are rounded up to the next one, so each image has a
/// handful of cached sizes at most.
pub const WIDTHS: &[u32] = &[160, 320, 480, 720, 1080, 1280, 1920];

/// Sizes the clients' grids and pages use, prepared ahead of time so browsing never waits on
/// resizing.
fn prepared_widths(kind: &str) -> &'static [u32] {
    match kind {
        "poster" => &[320, 480],
        "thumb" => &[160, 320],
        "backdrop" => &[720, 1920],
        "logo" => &[480],
        _ => &[],
    }
}

/// Progress of preparing resized copies in the background.
#[derive(Debug, Clone, Default)]
pub struct WarmProgress {
    /// Images still to prepare in this round, and how many are done.
    pub total: usize,
    pub done: usize,
    pub paused_for_playback: bool,
}

/// Resizes and caches images. Resizing is CPU work, so at most half the cores do it at once.
pub struct ImageCache {
    dir: Option<PathBuf>,
    permits: Semaphore,
    pub progress: std::sync::Mutex<WarmProgress>,
}

/// A served image.
pub struct Served {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "image/jpeg",
    }
}

fn round_width(w: u32) -> u32 {
    WIDTHS.iter().copied().find(|x| *x >= w).unwrap_or(u32::MAX)
}

impl ImageCache {
    /// `dir`: where resized copies are kept; None resizes on every request (tests).
    pub fn new(dir: Option<PathBuf>) -> Arc<Self> {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        Arc::new(ImageCache {
            dir,
            permits: Semaphore::new((cores / 2).max(1)),
            progress: Default::default(),
        })
    }

    fn cache_base(&self, id: i64, version: &str, w: u32) -> Option<PathBuf> {
        self.dir
            .as_ref()
            .map(|d| d.join(format!("{id}-{version}-{w}")))
    }

    fn is_cached(&self, id: i64, version: &str, w: u32) -> bool {
        self.cache_base(id, version, w)
            .is_some_and(|c| c.with_extension("jpg").exists() || c.with_extension("png").exists())
    }

    async fn store(&self, base: &Path, ext: &str, bytes: &[u8]) {
        let file = base.with_extension(ext);
        let tmp = base.with_extension(format!("{ext}.tmp"));
        if let Some(d) = file.parent() {
            let _ = tokio::fs::create_dir_all(d).await;
        }
        if tokio::fs::write(&tmp, bytes).await.is_ok() {
            let _ = tokio::fs::rename(&tmp, &file).await;
        }
    }

    /// The image at `path`, at most `width` wide (rounded up to one of `WIDTHS`).
    pub async fn get(
        &self,
        id: i64,
        version: &str,
        path: &Path,
        width: Option<u32>,
    ) -> Result<Served> {
        let Some(w) = width.map(round_width) else {
            return Ok(Served {
                bytes: tokio::fs::read(path).await?,
                content_type: content_type(path),
            });
        };
        let cached = self.cache_base(id, version, w);
        if let Some(c) = &cached {
            for (ext, ct) in [("jpg", "image/jpeg"), ("png", "image/png")] {
                if let Ok(bytes) = tokio::fs::read(c.with_extension(ext)).await {
                    return Ok(Served {
                        bytes,
                        content_type: ct,
                    });
                }
            }
        }
        let _permit = self.permits.acquire().await?;
        let src = path.to_owned();
        let mut out = tokio::task::spawn_blocking(move || resize(&src, &[w]))
            .await?
            .with_context(|| format!("resizing {}", path.display()))?;
        let (bytes, ext, ct) = out.pop().context("no output")?;
        if let Some(c) = cached {
            self.store(&c, ext, &bytes).await;
        }
        Ok(Served {
            bytes,
            content_type: ct,
        })
    }

    /// Prepares the missing standard sizes of one image, decoding it once.
    async fn prepare(&self, id: i64, version: &str, path: &Path, widths: &[u32]) -> Result<()> {
        let todo: Vec<u32> = widths
            .iter()
            .copied()
            .filter(|w| !self.is_cached(id, version, *w))
            .collect();
        if todo.is_empty() {
            return Ok(());
        }
        let _permit = self.permits.acquire().await?;
        let src = path.to_owned();
        let ws = todo.clone();
        let out = tokio::task::spawn_blocking(move || resize(&src, &ws)).await??;
        for (w, (bytes, ext, _)) in todo.into_iter().zip(out) {
            if let Some(base) = self.cache_base(id, version, w) {
                self.store(&base, ext, &bytes).await;
            }
        }
        Ok(())
    }
}

/// Background worker: keeps resized copies of all artwork in the standard sizes, posters first,
/// one image at a time and only while nothing is playing. Rechecks every few minutes (new scans).
pub async fn run_warmer(cache: Arc<ImageCache>, pool: SqlitePool, limits: crate::stream::Limits) {
    if cache.dir.is_none() {
        return;
    }
    loop {
        let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
            "SELECT id, version, path, kind FROM images
             ORDER BY CASE kind WHEN 'poster' THEN 0 WHEN 'backdrop' THEN 1 WHEN 'logo' THEN 2 ELSE 3 END,
                      season IS NOT NULL, id",
        )
        .fetch_all(&pool)
        .await
        .unwrap_or_default();
        let todo: Vec<_> = rows
            .into_iter()
            .filter(|(id, v, _, kind)| {
                prepared_widths(kind)
                    .iter()
                    .any(|w| !cache.is_cached(*id, v, *w))
            })
            .collect();
        *cache.progress.lock().unwrap() = WarmProgress {
            total: todo.len(),
            ..Default::default()
        };
        if !todo.is_empty() {
            tracing::info!(images = todo.len(), "preparing artwork sizes");
        }
        for (i, (id, version, path, kind)) in todo.iter().enumerate() {
            while !limits.playback_idle() {
                cache.progress.lock().unwrap().paused_for_playback = true;
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
            cache.progress.lock().unwrap().paused_for_playback = false;
            if let Err(e) = cache
                .prepare(*id, version, Path::new(path), prepared_widths(kind))
                .await
            {
                tracing::debug!(id, path, error = %e, "couldn't prepare image");
            }
            cache.progress.lock().unwrap().done = i + 1;
        }
        *cache.progress.lock().unwrap() = WarmProgress::default();
        tokio::time::sleep(std::time::Duration::from_secs(300)).await;
    }
}

/// Decodes once and produces a copy per width, each scaled down to that width (never up) and
/// re-encoded: PNG if it has transparency (logos), otherwise JPEG.
fn resize(path: &Path, widths: &[u32]) -> Result<Vec<(Vec<u8>, &'static str, &'static str)>> {
    let img = image::ImageReader::open(path)?
        .with_guessed_format()?
        .decode()?;
    widths
        .iter()
        .map(|&width| {
            let scaled = if img.width() > width {
                let h = ((img.height() as u64 * width as u64) / img.width().max(1) as u64).max(1)
                    as u32;
                img.resize_exact(width, h, image::imageops::FilterType::CatmullRom)
            } else {
                img.clone()
            };
            let mut out = std::io::Cursor::new(Vec::new());
            if scaled.color().has_alpha() {
                scaled.write_to(&mut out, image::ImageFormat::Png)?;
                Ok((out.into_inner(), "png", "image/png"))
            } else {
                let rgb = scaled.into_rgb8();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
                    .encode_image(&rgb)?;
                Ok((out.into_inner(), "jpg", "image/jpeg"))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(p: &str) -> ImageFile {
        ImageFile {
            path: p.into(),
            size: 1,
            mtime: 1,
        }
    }

    #[test]
    fn images_are_matched_to_shows_seasons_and_items() {
        let images = vec![
            f("/tv/Show/poster.jpg"),
            f("/tv/Show/folder.jpg"),
            f("/tv/Show/fanart.jpg"),
            f("/tv/Show/clearlogo.png"),
            f("/tv/Show/season01-poster.jpg"),
            f("/tv/Show/season-specials-poster.jpg"),
            f("/tv/Show/Season 2/folder.jpg"),
            f("/tv/Show/Season 1/Show.S01E01-thumb.jpg"),
            f("/movies/Film (2001)/Film.2001.1080p-poster.jpg"),
            f("/movies/Film (2001)/fanart.jpg"),
            f("/movies/Two/A.jpg"),
            f("/movies/Two/poster.jpg"),
        ];
        let shows = vec![(1, PathBuf::from("/tv/Show"))];
        let items = vec![
            (
                10,
                PathBuf::from("/tv/Show/Season 1/Show.S01E01.mkv"),
                false,
            ),
            (
                11,
                PathBuf::from("/tv/Show/Season 1/Show.S01E02.mkv"),
                false,
            ),
            (
                20,
                PathBuf::from("/movies/Film (2001)/Film.2001.1080p.mkv"),
                true,
            ),
            (30, PathBuf::from("/movies/Two/A.mkv"), true),
            (31, PathBuf::from("/movies/Two/B.mkv"), true),
        ];
        let got = assign(&images, &shows, &items);
        let path = |o, k| got.get(&(o, k)).map(|f| f.path.to_str().unwrap());
        assert_eq!(
            path(Owner::Show(1), Kind::Poster),
            Some("/tv/Show/poster.jpg"),
            "poster beats folder"
        );
        assert_eq!(
            path(Owner::Show(1), Kind::Backdrop),
            Some("/tv/Show/fanart.jpg")
        );
        assert_eq!(
            path(Owner::Show(1), Kind::Logo),
            Some("/tv/Show/clearlogo.png")
        );
        assert_eq!(
            path(Owner::Season(1, 1), Kind::Poster),
            Some("/tv/Show/season01-poster.jpg")
        );
        assert_eq!(
            path(Owner::Season(1, 0), Kind::Poster),
            Some("/tv/Show/season-specials-poster.jpg")
        );
        assert_eq!(
            path(Owner::Season(1, 2), Kind::Poster),
            Some("/tv/Show/Season 2/folder.jpg")
        );
        assert_eq!(
            path(Owner::Item(10), Kind::Thumb),
            Some("/tv/Show/Season 1/Show.S01E01-thumb.jpg")
        );
        assert_eq!(path(Owner::Item(11), Kind::Thumb), None);
        assert_eq!(
            path(Owner::Item(20), Kind::Poster),
            Some("/movies/Film (2001)/Film.2001.1080p-poster.jpg")
        );
        assert_eq!(
            path(Owner::Item(20), Kind::Backdrop),
            Some("/movies/Film (2001)/fanart.jpg"),
            "alone in its folder"
        );
        // Two movies share a folder: only their own named images count.
        assert_eq!(
            path(Owner::Item(30), Kind::Poster),
            Some("/movies/Two/A.jpg")
        );
        assert_eq!(path(Owner::Item(31), Kind::Poster), None);
        assert_eq!(got.len(), 10);
    }

    #[test]
    fn season_names() {
        for (name, n) in [
            ("Season 1", Some(1)),
            ("Season 01", Some(1)),
            ("S03", Some(3)),
            ("Specials", Some(0)),
            ("Extras", None),
        ] {
            assert_eq!(season_folder(name), n, "{name}");
        }
        for (stem, n) in [
            ("season01-poster", Some(1)),
            ("season12", Some(12)),
            ("season-specials-poster", Some(0)),
            ("season-all-poster", None),
        ] {
            assert_eq!(season_image(stem), n, "{stem}");
        }
    }
}
