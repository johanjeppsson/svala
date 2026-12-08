//! SQLite storage (WAL mode so reads never wait for a scan).

use std::path::Path;
use std::str::FromStr;

use anyhow::Result;
use serde::Serialize;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions};
use sqlx::{FromRow, Row};

use crate::probe::MediaInfo;
use crate::scan::Sidecar;

/// Schema migrations, applied in order. `PRAGMA user_version` records how many have run.
/// Never edit a released migration; add a new one.
const MIGRATIONS: &[&str] = &[
    // 1: media library
    r#"
CREATE TABLE IF NOT EXISTS shows (
    id      INTEGER PRIMARY KEY,
    folder  TEXT NOT NULL UNIQUE,
    title   TEXT NOT NULL,
    year    INTEGER,
    plot    TEXT,
    ids     TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS items (
    id          INTEGER PRIMARY KEY,
    kind        TEXT NOT NULL,              -- 'movie' | 'episode'
    show_id     INTEGER REFERENCES shows(id) ON DELETE CASCADE,
    season      INTEGER,
    episode     INTEGER,
    title       TEXT NOT NULL,
    year        INTEGER,
    plot        TEXT,
    ids         TEXT NOT NULL DEFAULT '{}',
    path        TEXT NOT NULL UNIQUE,
    size        INTEGER NOT NULL,
    mtime       INTEGER NOT NULL,
    media       TEXT,                        -- MediaInfo JSON
    sidecars    TEXT NOT NULL DEFAULT '[]',  -- external subtitle files
    probe_error TEXT
);
CREATE INDEX IF NOT EXISTS items_show ON items(show_id, season, episode);
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL      -- JSON
);
"#,
    // 2: libraries, users, sessions
    r#"
CREATE TABLE libraries (
    id    INTEGER PRIMARY KEY,
    name  TEXT NOT NULL UNIQUE,
    kind  TEXT NOT NULL,                     -- 'tv' | 'movies'
    path  TEXT NOT NULL UNIQUE
);
ALTER TABLE shows ADD COLUMN library_id INTEGER REFERENCES libraries(id) ON DELETE CASCADE;
ALTER TABLE items ADD COLUMN library_id INTEGER REFERENCES libraries(id) ON DELETE CASCADE;
CREATE INDEX items_library ON items(library_id);
CREATE TABLE users (
    id             INTEGER PRIMARY KEY,
    name           TEXT NOT NULL UNIQUE COLLATE NOCASE,
    role           TEXT NOT NULL,            -- 'admin' | 'member'
    avatar_color   TEXT NOT NULL,
    lock_kind      TEXT NOT NULL,            -- 'none' | 'pin' | 'pattern'
    lock_hash      TEXT,                     -- argon2 PHC string
    password_hash  TEXT,                     -- argon2 PHC string (required for admins)
    all_libraries  INTEGER NOT NULL DEFAULT 1,
    created_at     INTEGER NOT NULL          -- unix seconds
);
CREATE TABLE user_libraries (
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    library_id  INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, library_id)
);
CREATE TABLE sessions (
    id              INTEGER PRIMARY KEY,
    user_id         INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash      TEXT NOT NULL UNIQUE,    -- sha256 of the bearer token
    device_name     TEXT,
    created_at      INTEGER NOT NULL,
    last_seen_at    INTEGER NOT NULL,
    expires_at      INTEGER NOT NULL,
    elevated_until  INTEGER
);
"#,
    // 3: per-user watch state
    r#"
CREATE TABLE user_item_state (
    user_id           INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    item_id           INTEGER NOT NULL REFERENCES items(id) ON DELETE CASCADE,
    position_seconds  REAL NOT NULL DEFAULT 0,   -- resume point; 0 = start
    played            INTEGER NOT NULL DEFAULT 0,
    play_count        INTEGER NOT NULL DEFAULT 0,
    last_played_at    INTEGER,                   -- unix seconds of last progress/played change
    PRIMARY KEY (user_id, item_id)
);
CREATE INDEX user_item_state_recent ON user_item_state(user_id, last_played_at);
"#,
    // 4: background job history
    r#"
CREATE TABLE jobs (
    id              INTEGER PRIMARY KEY,
    kind            TEXT NOT NULL,             -- 'library_scan'
    library_id      INTEGER REFERENCES libraries(id) ON DELETE SET NULL,
    trigger         TEXT NOT NULL,             -- 'manual' | 'scheduled' | 'library_added'
    state           TEXT NOT NULL,             -- 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled'
    progress_done   INTEGER NOT NULL DEFAULT 0,
    progress_total  INTEGER,
    error           TEXT,
    result          TEXT,                      -- JSON, kind-specific
    created_at      INTEGER NOT NULL,
    started_at      INTEGER,
    finished_at     INTEGER
);
CREATE INDEX jobs_library ON jobs(library_id, finished_at);
"#,
    // 5: what kind of client a session belongs to (from its User-Agent), for device lists
    r#"
ALTER TABLE sessions ADD COLUMN client TEXT;
CREATE INDEX sessions_user ON sessions(user_id);
"#,
    // 6: artwork. One image per slot: a show's (season NULL) or season's poster etc., or an item's.
    r#"
CREATE TABLE images (
    id       INTEGER PRIMARY KEY,
    show_id  INTEGER REFERENCES shows(id) ON DELETE CASCADE,
    item_id  INTEGER REFERENCES items(id) ON DELETE CASCADE,
    season   INTEGER,
    kind     TEXT NOT NULL,      -- 'poster' | 'backdrop' | 'logo' | 'banner' | 'thumb'
    source   TEXT NOT NULL,      -- 'local' (next to the media) | a provider, e.g. 'tmdb'
    path     TEXT NOT NULL,      -- the local file, or the downloaded copy
    version  TEXT NOT NULL       -- changes with the file; part of image URLs
);
CREATE UNIQUE INDEX images_slot ON images(IFNULL(show_id, 0), IFNULL(item_id, 0), IFNULL(season, -1), kind);
CREATE INDEX images_item ON images(item_id);
"#,
    // 7: keep each source of names and metadata separately, so NFO files are optional. `title`,
    // `year`, `plot`, `ids` (and an episode's numbers) become display values computed from them
    // (see `refresh_display`).
    r#"
ALTER TABLE shows ADD COLUMN file_title TEXT;
ALTER TABLE shows ADD COLUMN file_year INTEGER;
ALTER TABLE shows ADD COLUMN file_ids TEXT NOT NULL DEFAULT '{}';
ALTER TABLE shows ADD COLUMN nfo TEXT;
ALTER TABLE items ADD COLUMN file_title TEXT;
ALTER TABLE items ADD COLUMN file_year INTEGER;
ALTER TABLE items ADD COLUMN file_ids TEXT NOT NULL DEFAULT '{}';
ALTER TABLE items ADD COLUMN file_season INTEGER;
ALTER TABLE items ADD COLUMN file_episode INTEGER;
ALTER TABLE items ADD COLUMN nfo TEXT;
ALTER TABLE libraries ADD COLUMN names_version INTEGER NOT NULL DEFAULT 0;
UPDATE shows SET file_title = title, file_year = year;
UPDATE items SET file_title = title, file_year = year, file_season = season, file_episode = episode;
"#,
    // 8: identification against a metadata provider (TMDB). `meta` holds what it says (JSON, see
    // `identify::Meta`) and takes precedence for display. Shows and movies carry the match:
    // 'pending' (not tried) | 'matched' | 'review' (a person should pick) | 'not_found'.
    r#"
ALTER TABLE shows ADD COLUMN meta TEXT;
ALTER TABLE shows ADD COLUMN meta_updated_at INTEGER;
ALTER TABLE shows ADD COLUMN match_status TEXT NOT NULL DEFAULT 'pending';
ALTER TABLE shows ADD COLUMN match_source TEXT;
ALTER TABLE shows ADD COLUMN tmdb_id INTEGER;
ALTER TABLE shows ADD COLUMN match_score REAL;
ALTER TABLE shows ADD COLUMN match_candidates TEXT NOT NULL DEFAULT '[]';
ALTER TABLE shows ADD COLUMN matched_at INTEGER;
ALTER TABLE items ADD COLUMN meta TEXT;
ALTER TABLE items ADD COLUMN meta_updated_at INTEGER;
ALTER TABLE items ADD COLUMN match_status TEXT NOT NULL DEFAULT 'pending';
ALTER TABLE items ADD COLUMN match_source TEXT;
ALTER TABLE items ADD COLUMN tmdb_id INTEGER;
ALTER TABLE items ADD COLUMN match_score REAL;
ALTER TABLE items ADD COLUMN match_candidates TEXT NOT NULL DEFAULT '[]';
ALTER TABLE items ADD COLUMN matched_at INTEGER;
CREATE INDEX shows_match ON shows(match_status);
CREATE INDEX items_match ON items(match_status);
"#,
    // 9: per-library metadata language (NULL: the server-wide setting). Library kind may now also
    // be 'mixed' (series and movies side by side).
    r#"
ALTER TABLE libraries ADD COLUMN metadata_language TEXT;
"#,
    // 10: series artwork is looked up by show for every listed series and episode; without this
    // each lookup scanned the whole images table.
    r#"
CREATE INDEX images_show ON images(show_id, season);
"#,
    // 11: several files of one title (see `versions`). `version_of`: another version (cut,
    // quality, copy) of that item, which is the one listed and holds the watch state. `part_of`:
    // a later part of a title split over files (cd1, cd2), whose first part is that item; `part`
    // numbers them from 1.
    r#"
ALTER TABLE items ADD COLUMN version_of INTEGER REFERENCES items(id) ON DELETE SET NULL;
ALTER TABLE items ADD COLUMN part_of INTEGER REFERENCES items(id) ON DELETE SET NULL;
ALTER TABLE items ADD COLUMN part INTEGER;
-- Partial, so that "listed" (both NULL, nearly every row) never picks these over better indexes.
CREATE INDEX items_version ON items(version_of) WHERE version_of IS NOT NULL;
CREATE INDEX items_part ON items(part_of, part) WHERE part_of IS NOT NULL;
-- A series' listed episodes, for series lists and episode counts.
CREATE INDEX items_show_listed ON items(show_id, season, episode) WHERE version_of IS NULL AND part_of IS NULL;
-- Movies in title order, for movie lists.
CREATE INDEX items_movies_listed ON items(title COLLATE NOCASE) WHERE kind = 'movie' AND version_of IS NULL AND part_of IS NULL;
"#,
    // 12: hidden from Continue watching and Next up by the user, until it's played again.
    r#"
ALTER TABLE user_item_state ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
"#,
    // 13: age limits. `age`: the youngest age a title's age rating allows (episodes take their
    // series'), from the metadata, see `refresh_display`. A profile with `max_age` sees titles up
    // to that age, and titles without a rating only with `show_unrated`.
    r#"
ALTER TABLE shows ADD COLUMN age INTEGER;
ALTER TABLE items ADD COLUMN age INTEGER;
ALTER TABLE users ADD COLUMN max_age INTEGER;
ALTER TABLE users ADD COLUMN show_unrated INTEGER NOT NULL DEFAULT 0;
"#,
    // 14: when an episode ends, offer the next one and play it after a countdown (on by default).
    r#"
ALTER TABLE users ADD COLUMN autoplay_next INTEGER NOT NULL DEFAULT 1;
"#,
];

pub async fn open(path: &Path) -> Result<SqlitePool> {
    let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await?;
    migrate(&pool).await?;
    // Cheap, and makes sure versions are grouped even before the next scan (e.g. right after
    // upgrading).
    crate::versions::regroup(&pool).await?;
    Ok(pool)
}

async fn migrate(pool: &SqlitePool) -> Result<()> {
    let applied: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await?;
    for (n, sql) in MIGRATIONS.iter().enumerate().skip(applied as usize) {
        let mut tx = pool.begin().await?;
        // Migrations are compile-time constants defined above.
        sqlx::raw_sql(sqlx::AssertSqlSafe(*sql))
            .execute(&mut *tx)
            .await?;
        // PRAGMA can't take bind parameters; the value is our own integer.
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "PRAGMA user_version = {}",
            n + 1
        )))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        tracing::info!(version = n + 1, "applied database migration");
    }
    Ok(())
}

/// What a caller may see: their libraries, and titles within their age limit. Used to filter
/// every library query.
#[derive(Debug, Clone, Copy)]
pub struct Access {
    pub user_id: i64,
    /// Everything: all libraries and no age limit. Otherwise the user's row decides (see
    /// `visible!`).
    pub all: bool,
}

impl Access {
    /// Internal use (scanner, reports): everything.
    pub const ALL: Access = Access {
        user_id: 0,
        all: true,
    };
}

/// SQL condition restricting `shows` or `items` to what the caller may see: their libraries,
/// and titles their age limit allows. Bind `access.all` then `access.user_id`.
macro_rules! visible {
    ($alias:literal) => {
        concat!(
            " AND (? OR EXISTS (SELECT 1 FROM users u WHERE u.id = ? AND (u.all_libraries OR ",
            $alias,
            "library_id IN (SELECT library_id FROM user_libraries WHERE user_id = u.id)) AND (u.max_age IS NULL OR ",
            $alias,
            "age <= u.max_age OR (",
            $alias,
            "age IS NULL AND u.show_unrated))))"
        )
    };
}
pub(crate) use visible;

#[derive(Debug, Serialize, FromRow)]
pub struct ShowRow {
    pub id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub plot: Option<String>,
    pub ids: String,
    /// `{"poster": "12?v=abc", ...}`, see `api::library::Images`.
    pub images: Option<String>,
    pub episodes: i64,
    /// Episodes the caller has played.
    pub played_episodes: i64,
    /// From the metadata provider: genres (JSON array) and user rating (0–10).
    pub genres: Option<String>,
    pub rating: Option<f64>,
    /// Age rating as the provider gives it, e.g. `7`, `Btl`, `PG-13`.
    pub certification: Option<String>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct ItemRow {
    pub id: i64,
    pub kind: String,
    pub show_id: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub title: String,
    pub year: Option<i64>,
    pub plot: Option<String>,
    pub ids: String,
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    pub media: Option<String>,
    pub sidecars: String,
    pub probe_error: Option<String>,
    pub library_id: Option<i64>,
    pub series_title: Option<String>,
    pub images: Option<String>,
    pub series_images: Option<String>,
    pub version_of: Option<i64>,
    pub part_of: Option<i64>,
    pub part: Option<i64>,
    /// The part to play after this one.
    pub next_part: Option<i64>,
    /// From the metadata provider: genres (JSON array) and user rating (0–10).
    pub genres: Option<String>,
    pub rating: Option<f64>,
    /// Age rating as the provider gives it, e.g. `7`, `Btl`, `PG-13`.
    pub certification: Option<String>,
}

impl ItemRow {
    /// The item whose watch state this file shares: the listed version, except for parts, which
    /// keep their own position.
    pub fn state_id(&self) -> i64 {
        if self.part.is_some() {
            self.id
        } else {
            self.version_of.unwrap_or(self.id)
        }
    }

    pub fn media(&self) -> Option<MediaInfo> {
        serde_json::from_str(self.media.as_deref()?).ok()
    }
    pub fn sidecars(&self) -> Vec<Sidecar> {
        serde_json::from_str(&self.sidecars).unwrap_or_default()
    }
}

macro_rules! item_cols {
    () => {
        "id, kind, show_id, season, episode, title, year, plot, ids, path, size, mtime, media, sidecars, probe_error, library_id, (SELECT title FROM shows WHERE shows.id = items.show_id) AS series_title, (SELECT json_group_object(kind, id || '?v=' || version) FROM images WHERE images.item_id = items.id) AS images, (SELECT json_group_object(kind, id || '?v=' || version) FROM images WHERE images.show_id = items.show_id AND images.season IS NULL) AS series_images, version_of, part_of, part, (SELECT p.id FROM items p WHERE p.part_of = COALESCE(items.part_of, items.id) AND p.part > items.part ORDER BY p.part LIMIT 1) AS next_part, json_extract(items.meta, '$.genres') AS genres, json_extract(items.meta, '$.rating') AS rating, json_extract(items.meta, '$.certification') AS certification"
    };
}
pub(crate) use item_cols;

/// SQL condition keeping only listed items: one per title (no other versions, no later parts).
macro_rules! listed {
    ($alias:literal) => {
        concat!(
            " AND ",
            $alias,
            "version_of IS NULL AND ",
            $alias,
            "part_of IS NULL"
        )
    };
}
pub(crate) use listed;

/// Columns of a `ShowRow` from `shows s`. Counts only listed episodes. Bind the user id.
macro_rules! show_cols {
    () => {
        "s.id, s.title, s.year, s.plot, s.ids,
         (SELECT json_group_object(kind, id || '?v=' || version) FROM images WHERE images.show_id = s.id AND images.season IS NULL) AS images,
         (SELECT COUNT(*) FROM items i WHERE i.show_id = s.id AND i.version_of IS NULL AND i.part_of IS NULL) AS episodes,
         (SELECT COUNT(*) FROM items i JOIN user_item_state u ON u.item_id = i.id AND u.user_id = ? AND u.played
          WHERE i.show_id = s.id AND i.version_of IS NULL AND i.part_of IS NULL) AS played_episodes,
         json_extract(s.meta, '$.genres') AS genres, json_extract(s.meta, '$.rating') AS rating,
         json_extract(s.meta, '$.certification') AS certification"
    };
}

/// What the files say about a show, movie or episode, kept separately per source.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    /// From the folder or file name.
    pub file_title: String,
    pub file_year: Option<i64>,
    /// Ids written into the folder or file name (`[tmdbid-1]`), JSON object.
    pub file_ids: String,
    pub file_season: Option<i64>,
    pub file_episode: Option<i64>,
    /// The NFO file's contents (JSON), if there is one. Only used when enabled.
    pub nfo: Option<String>,
}

/// Setting: use NFO files' titles, plots and ids (default true).
pub const SETTING_USE_NFO: &str = "use_nfo_metadata";

pub async fn use_nfo(pool: &SqlitePool) -> Result<bool> {
    Ok(get_setting(pool, SETTING_USE_NFO).await?.unwrap_or(true))
}

/// Recomputes display names and metadata from the sources: the metadata provider (once
/// identified), then NFO (when enabled), then the file name. Ids: the provider's, then ids
/// written in file names, then NFO ids.
pub async fn refresh_display(pool: &SqlitePool, use_nfo: bool) -> Result<()> {
    const COMMON: &str = "
        title = COALESCE(json_extract(meta, '$.title'),
          CASE WHEN ?1 THEN json_extract(nfo, '$.title') END, file_title, title),
        year = COALESCE(json_extract(meta, '$.year'),
          CASE WHEN ?1 THEN json_extract(nfo, '$.year') END, file_year),
        plot = COALESCE(json_extract(meta, '$.overview'),
          CASE WHEN ?1 THEN json_extract(nfo, '$.plot') END),
        ids = json_patch(json_patch(
          CASE WHEN ?1 THEN COALESCE(json_extract(nfo, '$.ids'), '{}') ELSE '{}' END, file_ids),
          COALESCE(json_extract(meta, '$.ids'), '{}'))";
    let mut tx = pool.begin().await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE shows SET {COMMON}, age = json_extract(meta, '$.age')"
    )))
    .bind(use_nfo)
    .execute(&mut *tx)
    .await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE items SET {COMMON},
           season = COALESCE(file_season, CASE WHEN ?1 THEN json_extract(nfo, '$.season') END),
           episode = COALESCE(file_episode, CASE WHEN ?1 THEN json_extract(nfo, '$.episode') END),
           age = CASE WHEN show_id IS NULL THEN json_extract(meta, '$.age')
             ELSE (SELECT s.age FROM shows s WHERE s.id = items.show_id) END"
    )))
    .bind(use_nfo)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    // Titles and matches decide which files are the same title.
    crate::versions::regroup(pool).await
}

/// Updates the name sources of an existing file (when names are re-derived without probing).
/// SET clauses for an item update that may change its kind (movie ↔ episode, after a library's
/// kind changed): a different kind drops the old match and metadata. `{new}` is the new kind.
macro_rules! reset_on_kind_change {
    ($new:literal) => {
        concat!(
            "match_status = CASE WHEN kind = ",
            $new,
            " THEN match_status ELSE 'pending' END,
             match_source = CASE WHEN kind = ",
            $new,
            " THEN match_source END,
             tmdb_id = CASE WHEN kind = ",
            $new,
            " THEN tmdb_id END,
             match_score = CASE WHEN kind = ",
            $new,
            " THEN match_score END,
             match_candidates = CASE WHEN kind = ",
            $new,
            " THEN match_candidates ELSE '[]' END,
             matched_at = CASE WHEN kind = ",
            $new,
            " THEN matched_at END,
             meta = CASE WHEN kind = ",
            $new,
            " THEN meta END,
             meta_updated_at = CASE WHEN kind = ",
            $new,
            " THEN meta_updated_at END"
        )
    };
}

pub async fn update_item_sources(
    pool: &SqlitePool,
    path: &str,
    kind: &str,
    show_id: Option<i64>,
    src: &Sources,
) -> Result<()> {
    sqlx::query(concat!(
        "UPDATE items SET ",
        reset_on_kind_change!("?1"),
        ", kind = ?1, show_id = ?2, file_title = ?3, file_year = ?4, file_ids = ?5, file_season = ?6,
         file_episode = ?7, nfo = ?8 WHERE path = ?9"
    ))
    .bind(kind)
    .bind(show_id)
    .bind(&src.file_title)
    .bind(src.file_year)
    .bind(&src.file_ids)
    .bind(src.file_season)
    .bind(src.file_episode)
    .bind(&src.nfo)
    .bind(path)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn upsert_show(pool: &SqlitePool, folder: &str, src: &Sources) -> Result<i64> {
    let row = sqlx::query(
        "INSERT INTO shows (folder, title, file_title, file_year, file_ids, nfo) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(folder) DO UPDATE SET file_title=excluded.file_title, file_year=excluded.file_year,
           file_ids=excluded.file_ids, nfo=excluded.nfo
         RETURNING id",
    )
    .bind(folder)
    .bind(&src.file_title)
    .bind(&src.file_title)
    .bind(src.file_year)
    .bind(&src.file_ids)
    .bind(&src.nfo)
    .fetch_one(pool)
    .await?;
    Ok(row.get(0))
}

pub struct NewItem<'a> {
    pub kind: &'a str,
    pub show_id: Option<i64>,
    pub sources: &'a Sources,
    pub path: &'a str,
    pub size: i64,
    pub mtime: i64,
    pub media: Option<&'a str>,
    pub sidecars: &'a str,
    pub probe_error: Option<&'a str>,
}

pub async fn upsert_item(pool: &SqlitePool, it: &NewItem<'_>) -> Result<()> {
    sqlx::query(concat!(
        "INSERT INTO items (kind, show_id, title, file_title, file_year, file_ids, file_season, file_episode, nfo,
           path, size, mtime, media, sidecars, probe_error)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(path) DO UPDATE SET ",
        reset_on_kind_change!("excluded.kind"),
        ", kind=excluded.kind, show_id=excluded.show_id,
           file_title=excluded.file_title, file_year=excluded.file_year, file_ids=excluded.file_ids,
           file_season=excluded.file_season, file_episode=excluded.file_episode, nfo=excluded.nfo,
           size=excluded.size, mtime=excluded.mtime, media=excluded.media, sidecars=excluded.sidecars,
           probe_error=excluded.probe_error"
    ))
    .bind(it.kind)
    .bind(it.show_id)
    .bind(&it.sources.file_title)
    .bind(&it.sources.file_title)
    .bind(it.sources.file_year)
    .bind(&it.sources.file_ids)
    .bind(it.sources.file_season)
    .bind(it.sources.file_episode)
    .bind(&it.sources.nfo)
    .bind(it.path)
    .bind(it.size)
    .bind(it.mtime)
    .bind(it.media)
    .bind(it.sidecars)
    .bind(it.probe_error)
    .execute(pool)
    .await?;
    Ok(())
}

/// (path → (size, mtime)) for everything under a root, to skip unchanged files.
pub async fn known_files(
    pool: &SqlitePool,
    root: &str,
) -> Result<std::collections::HashMap<String, (i64, i64)>> {
    let rows = sqlx::query(
        "SELECT path, size, mtime FROM items WHERE path LIKE ? || '%' AND probe_error IS NULL",
    )
    .bind(root)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| (r.get(0), (r.get(1), r.get(2))))
        .collect())
}

pub async fn delete_missing(
    pool: &SqlitePool,
    root: &str,
    seen: &std::collections::HashSet<String>,
) -> Result<u64> {
    let rows = sqlx::query("SELECT id, path FROM items WHERE path LIKE ? || '%'")
        .bind(root)
        .fetch_all(pool)
        .await?;
    let mut n = 0;
    for r in rows {
        let path: String = r.get(1);
        if !seen.contains(&path) {
            sqlx::query("DELETE FROM items WHERE id = ?")
                .bind(r.get::<i64, _>(0))
                .execute(pool)
                .await?;
            n += 1;
        }
    }
    sqlx::query("DELETE FROM shows WHERE id NOT IN (SELECT DISTINCT show_id FROM items WHERE show_id IS NOT NULL)")
        .execute(pool)
        .await?;
    Ok(n)
}

/// Paging + optional case-insensitive title filter, as used by list endpoints.
#[derive(Debug, Clone)]
pub struct ListParams {
    pub q: Option<String>,
    pub offset: i64,
    pub limit: i64,
}

fn like(q: &Option<String>) -> Option<String> {
    q.as_ref()
        .map(|q| q.trim())
        .filter(|q| !q.is_empty())
        .map(|q| {
            format!(
                "%{}%",
                q.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        })
}

pub async fn list_series(
    pool: &SqlitePool,
    p: &ListParams,
    library_id: Option<i64>,
    a: Access,
) -> Result<(Vec<ShowRow>, i64)> {
    let pat = like(&p.q);
    let rows = sqlx::query_as(concat!(
        "SELECT ",
        show_cols!(),
        " FROM shows s WHERE EXISTS (SELECT 1 FROM items i WHERE i.show_id = s.id)
         AND (? IS NULL OR s.title LIKE ? ESCAPE '\\') AND (? IS NULL OR s.library_id = ?)",
        visible!("s."),
        " ORDER BY s.title COLLATE NOCASE LIMIT ? OFFSET ?"
    ))
    .bind(a.user_id)
    .bind(&pat)
    .bind(&pat)
    .bind(library_id)
    .bind(library_id)
    .bind(a.all)
    .bind(a.user_id)
    .bind(p.limit)
    .bind(p.offset)
    .fetch_all(pool)
    .await?;
    let total: i64 = sqlx::query_scalar(concat!(
        "SELECT COUNT(*) FROM shows s WHERE EXISTS (SELECT 1 FROM items i WHERE i.show_id = s.id)
         AND (? IS NULL OR s.title LIKE ? ESCAPE '\\') AND (? IS NULL OR s.library_id = ?)",
        visible!("s.")
    ))
    .bind(&pat)
    .bind(&pat)
    .bind(library_id)
    .bind(library_id)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_one(pool)
    .await?;
    Ok((rows, total))
}

pub async fn series(pool: &SqlitePool, id: i64, a: Access) -> Result<Option<ShowRow>> {
    Ok(sqlx::query_as(concat!(
        "SELECT ",
        show_cols!(),
        " FROM shows s WHERE s.id = ? AND EXISTS (SELECT 1 FROM items i WHERE i.show_id = s.id)",
        visible!("s.")
    ))
    .bind(a.user_id)
    .bind(id)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn list_episodes(
    pool: &SqlitePool,
    show_id: i64,
    season: Option<i64>,
    p: &ListParams,
    a: Access,
) -> Result<(Vec<ItemRow>, i64)> {
    let rows = sqlx::query_as(concat!(
        "SELECT ",
        item_cols!(),
        " FROM items WHERE show_id = ? AND (? IS NULL OR season = ?)",
        visible!(""),
        listed!(""),
        " ORDER BY season IS NULL, season, episode, title LIMIT ? OFFSET ?"
    ))
    .bind(show_id)
    .bind(season)
    .bind(season)
    .bind(a.all)
    .bind(a.user_id)
    .bind(p.limit)
    .bind(p.offset)
    .fetch_all(pool)
    .await?;
    let total: i64 = sqlx::query_scalar(concat!(
        "SELECT COUNT(*) FROM items WHERE show_id = ? AND (? IS NULL OR season = ?)",
        visible!(""),
        listed!("")
    ))
    .bind(show_id)
    .bind(season)
    .bind(season)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_one(pool)
    .await?;
    Ok((rows, total))
}

pub async fn list_movies(
    pool: &SqlitePool,
    p: &ListParams,
    library_id: Option<i64>,
    a: Access,
) -> Result<(Vec<ItemRow>, i64)> {
    let pat = like(&p.q);
    let rows = sqlx::query_as(concat!(
        "SELECT ",
        item_cols!(),
        " FROM items WHERE kind = 'movie' AND (? IS NULL OR title LIKE ? ESCAPE '\\')
          AND (? IS NULL OR library_id = ?)",
        visible!(""),
        listed!(""),
        " ORDER BY title COLLATE NOCASE LIMIT ? OFFSET ?"
    ))
    .bind(&pat)
    .bind(&pat)
    .bind(library_id)
    .bind(library_id)
    .bind(a.all)
    .bind(a.user_id)
    .bind(p.limit)
    .bind(p.offset)
    .fetch_all(pool)
    .await?;
    let total: i64 = sqlx::query_scalar(concat!(
        "SELECT COUNT(*) FROM items WHERE kind = 'movie' AND (? IS NULL OR title LIKE ? ESCAPE '\\')
         AND (? IS NULL OR library_id = ?)",
        visible!(""),
        listed!("")
    ))
    .bind(&pat)
    .bind(&pat)
    .bind(library_id)
    .bind(library_id)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_one(pool)
    .await?;
    Ok((rows, total))
}

/// One item, if it exists and is visible to the caller.
pub async fn item(pool: &SqlitePool, id: i64, a: Access) -> Result<Option<ItemRow>> {
    Ok(sqlx::query_as(concat!(
        "SELECT ",
        item_cols!(),
        " FROM items WHERE id = ?",
        visible!("")
    ))
    .bind(id)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_optional(pool)
    .await?)
}

/// The episode after `row` in its series (listed copies only, so the best version), staying among
/// specials (season 0) or among regular seasons, whichever `row` is in.
pub async fn next_episode(pool: &SqlitePool, row: &ItemRow, a: Access) -> Result<Option<ItemRow>> {
    let (Some(show), Some(season), Some(episode)) = (row.show_id, row.season, row.episode) else {
        return Ok(None);
    };
    Ok(sqlx::query_as(concat!(
        "SELECT ",
        item_cols!(),
        " FROM items WHERE show_id = ?1 AND version_of IS NULL AND part_of IS NULL",
        " AND (season > ?2 OR (season = ?2 AND episode > ?3)) AND (season > 0) = (?2 > 0)",
        visible!(""),
        " ORDER BY season, episode LIMIT 1"
    ))
    .bind(show)
    .bind(season)
    .bind(episode)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_optional(pool)
    .await?)
}

/// The first files of every version of a listed item, the listed one first.
pub async fn versions(pool: &SqlitePool, listed: i64, a: Access) -> Result<Vec<ItemRow>> {
    Ok(sqlx::query_as(concat!(
        "SELECT ",
        item_cols!(),
        " FROM items WHERE (id = ?1 OR version_of = ?1) AND part_of IS NULL",
        visible!(""),
        " ORDER BY version_of IS NOT NULL, id"
    ))
    .bind(listed)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_all(pool)
    .await?)
}

// ---- Libraries

#[derive(Debug, Clone, FromRow)]
pub struct LibraryRow {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub path: String,
    /// Language for metadata from the provider; `None` follows the server-wide setting.
    pub metadata_language: Option<String>,
}

/// Register (or find) the library for a scan root, and attach its items and shows to it.
pub async fn ensure_library(pool: &SqlitePool, path: &str, kind: &str, name: &str) -> Result<i64> {
    if let Some(id) = sqlx::query_scalar::<_, i64>("SELECT id FROM libraries WHERE path = ?")
        .bind(path)
        .fetch_optional(pool)
        .await?
    {
        return Ok(id);
    }
    // Names are unique; fall back to the full path if the folder name is taken.
    let taken: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM libraries WHERE name = ?)")
        .bind(name)
        .fetch_one(pool)
        .await?;
    let name = if taken { path } else { name };
    Ok(
        sqlx::query_scalar(
            "INSERT INTO libraries (name, kind, path) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(name)
        .bind(kind)
        .bind(path)
        .fetch_one(pool)
        .await?,
    )
}

/// Attach everything under `root` (with trailing slash) to a library.
pub async fn assign_library(pool: &SqlitePool, root: &str, library_id: i64) -> Result<()> {
    sqlx::query("UPDATE items SET library_id = ? WHERE path LIKE ? || '%' AND library_id IS NOT ?")
        .bind(library_id)
        .bind(root)
        .bind(library_id)
        .execute(pool)
        .await?;
    sqlx::query(
        "UPDATE shows SET library_id = ? WHERE folder LIKE ? || '%' AND library_id IS NOT ?",
    )
    .bind(library_id)
    .bind(root)
    .bind(library_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn library(pool: &SqlitePool, id: i64, a: Access) -> Result<Option<LibraryRow>> {
    Ok(sqlx::query_as(
        "SELECT id, name, kind, path, metadata_language FROM libraries
         WHERE id = ? AND (? OR id IN (SELECT library_id FROM user_libraries WHERE user_id = ?))",
    )
    .bind(id)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn library_name_taken(
    pool: &SqlitePool,
    name: &str,
    except: Option<i64>,
) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM libraries WHERE name = ? COLLATE NOCASE AND id IS NOT ?)",
    )
    .bind(name)
    .bind(except)
    .fetch_one(pool)
    .await?)
}

/// An existing library whose folder contains, or is inside, `path` (libraries must not overlap).
pub async fn overlapping_library(pool: &SqlitePool, path: &str) -> Result<Option<LibraryRow>> {
    Ok(sqlx::query_as(
        "SELECT id, name, kind, path, metadata_language FROM libraries
         WHERE path = ?1
            OR substr(?1, 1, length(path) + 1) = path || '/'
            OR substr(path, 1, length(?1) + 1) = ?1 || '/'",
    )
    .bind(path)
    .fetch_optional(pool)
    .await?)
}

pub async fn create_library(pool: &SqlitePool, name: &str, kind: &str, path: &str) -> Result<i64> {
    Ok(
        sqlx::query_scalar(
            "INSERT INTO libraries (name, kind, path) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(name)
        .bind(kind)
        .bind(path)
        .fetch_one(pool)
        .await?,
    )
}

pub async fn set_library_language(pool: &SqlitePool, id: i64, lang: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE libraries SET metadata_language = ? WHERE id = ?")
        .bind(lang)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_library_kind(pool: &SqlitePool, id: i64, kind: &str) -> Result<()> {
    // The next scan re-derives every file (episode or movie) without probing.
    sqlx::query("UPDATE libraries SET kind = ?, names_version = 0 WHERE id = ?")
        .bind(kind)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn rename_library(pool: &SqlitePool, id: i64, name: &str) -> Result<()> {
    sqlx::query("UPDATE libraries SET name = ? WHERE id = ?")
        .bind(name)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Removes a library and everything scanned from it (watch state included). Files are untouched.
pub async fn delete_library(pool: &SqlitePool, lib: &LibraryRow) -> Result<()> {
    let root = format!("{}/", lib.path);
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM items WHERE library_id = ? OR substr(path, 1, length(?2)) = ?2")
        .bind(lib.id)
        .bind(&root)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM shows WHERE library_id = ? OR substr(folder, 1, length(?2)) = ?2")
        .bind(lib.id)
        .bind(&root)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM libraries WHERE id = ?")
        .bind(lib.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Number of items per library.
pub async fn library_item_counts(pool: &SqlitePool) -> Result<std::collections::HashMap<i64, i64>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT library_id, COUNT(*) FROM items WHERE library_id IS NOT NULL GROUP BY library_id",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}

pub async fn libraries(pool: &SqlitePool, a: Access) -> Result<Vec<LibraryRow>> {
    Ok(sqlx::query_as(
        "SELECT id, name, kind, path, metadata_language FROM libraries
         WHERE (? OR id IN (SELECT library_id FROM user_libraries WHERE user_id = ?))
         ORDER BY name COLLATE NOCASE",
    )
    .bind(a.all)
    .bind(a.user_id)
    .fetch_all(pool)
    .await?)
}

pub async fn get_setting<T: serde::de::DeserializeOwned>(
    pool: &SqlitePool,
    key: &str,
) -> Result<Option<T>> {
    let v: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    Ok(v.and_then(|v| serde_json::from_str(&v).ok()))
}

pub async fn set_setting<T: Serialize>(pool: &SqlitePool, key: &str, value: &T) -> Result<()> {
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(key)
        .bind(serde_json::to_string(value)?)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn all_items(pool: &SqlitePool) -> Result<Vec<ItemRow>> {
    Ok(
        sqlx::query_as(concat!("SELECT ", item_cols!(), " FROM items"))
            .fetch_all(pool)
            .await?,
    )
}
