//! SQLite storage (WAL mode so reads never wait for a scan).

use std::path::Path;
use std::str::FromStr;

use anyhow::Result;
use serde::Serialize;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions};
use sqlx::{FromRow, Row};

use crate::probe::MediaInfo;
use crate::scan::Sidecar;

const SCHEMA: &str = r#"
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
"#;

pub async fn open(path: &Path) -> Result<SqlitePool> {
    let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await?;
    sqlx::raw_sql(SCHEMA).execute(&pool).await?;
    Ok(pool)
}

#[derive(Debug, Serialize, FromRow)]
pub struct ShowRow {
    pub id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub plot: Option<String>,
    pub ids: String,
    pub episodes: i64,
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
}

impl ItemRow {
    pub fn media(&self) -> Option<MediaInfo> {
        serde_json::from_str(self.media.as_deref()?).ok()
    }
    pub fn sidecars(&self) -> Vec<Sidecar> {
        serde_json::from_str(&self.sidecars).unwrap_or_default()
    }
}

macro_rules! item_cols {
    () => {
        "id, kind, show_id, season, episode, title, year, plot, ids, path, size, mtime, media, sidecars, probe_error"
    };
}

pub async fn upsert_show(
    pool: &SqlitePool,
    folder: &str,
    title: &str,
    year: Option<i64>,
    plot: Option<&str>,
    ids: &str,
) -> Result<i64> {
    let row = sqlx::query(
        "INSERT INTO shows (folder, title, year, plot, ids) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(folder) DO UPDATE SET title=excluded.title, year=excluded.year, plot=excluded.plot, ids=excluded.ids
         RETURNING id",
    )
    .bind(folder)
    .bind(title)
    .bind(year)
    .bind(plot)
    .bind(ids)
    .fetch_one(pool)
    .await?;
    Ok(row.get(0))
}

pub struct NewItem<'a> {
    pub kind: &'a str,
    pub show_id: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub title: &'a str,
    pub year: Option<i64>,
    pub plot: Option<&'a str>,
    pub ids: &'a str,
    pub path: &'a str,
    pub size: i64,
    pub mtime: i64,
    pub media: Option<&'a str>,
    pub sidecars: &'a str,
    pub probe_error: Option<&'a str>,
}

pub async fn upsert_item(pool: &SqlitePool, it: &NewItem<'_>) -> Result<()> {
    sqlx::query(
        "INSERT INTO items (kind, show_id, season, episode, title, year, plot, ids, path, size, mtime, media, sidecars, probe_error)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(path) DO UPDATE SET kind=excluded.kind, show_id=excluded.show_id, season=excluded.season,
           episode=excluded.episode, title=excluded.title, year=excluded.year, plot=excluded.plot, ids=excluded.ids,
           size=excluded.size, mtime=excluded.mtime, media=excluded.media, sidecars=excluded.sidecars,
           probe_error=excluded.probe_error",
    )
    .bind(it.kind)
    .bind(it.show_id)
    .bind(it.season)
    .bind(it.episode)
    .bind(it.title)
    .bind(it.year)
    .bind(it.plot)
    .bind(it.ids)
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

pub async fn list_series(pool: &SqlitePool, p: &ListParams) -> Result<(Vec<ShowRow>, i64)> {
    let pat = like(&p.q);
    let rows = sqlx::query_as(
        "SELECT s.id, s.title, s.year, s.plot, s.ids, COUNT(i.id) AS episodes
         FROM shows s JOIN items i ON i.show_id = s.id
         WHERE (? IS NULL OR s.title LIKE ? ESCAPE '\\')
         GROUP BY s.id ORDER BY s.title COLLATE NOCASE LIMIT ? OFFSET ?",
    )
    .bind(&pat)
    .bind(&pat)
    .bind(p.limit)
    .bind(p.offset)
    .fetch_all(pool)
    .await?;
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM shows s WHERE EXISTS (SELECT 1 FROM items i WHERE i.show_id = s.id)
         AND (? IS NULL OR s.title LIKE ? ESCAPE '\\')",
    )
    .bind(&pat)
    .bind(&pat)
    .fetch_one(pool)
    .await?;
    Ok((rows, total))
}

pub async fn series(pool: &SqlitePool, id: i64) -> Result<Option<ShowRow>> {
    Ok(sqlx::query_as(
        "SELECT s.id, s.title, s.year, s.plot, s.ids, COUNT(i.id) AS episodes
         FROM shows s JOIN items i ON i.show_id = s.id WHERE s.id = ? GROUP BY s.id",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn list_episodes(
    pool: &SqlitePool,
    show_id: i64,
    season: Option<i64>,
    p: &ListParams,
) -> Result<(Vec<ItemRow>, i64)> {
    let rows = sqlx::query_as(concat!(
        "SELECT ",
        item_cols!(),
        " FROM items WHERE show_id = ? AND (? IS NULL OR season = ?)
          ORDER BY season IS NULL, season, episode, title LIMIT ? OFFSET ?"
    ))
    .bind(show_id)
    .bind(season)
    .bind(season)
    .bind(p.limit)
    .bind(p.offset)
    .fetch_all(pool)
    .await?;
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM items WHERE show_id = ? AND (? IS NULL OR season = ?)",
    )
    .bind(show_id)
    .bind(season)
    .bind(season)
    .fetch_one(pool)
    .await?;
    Ok((rows, total))
}

pub async fn list_movies(pool: &SqlitePool, p: &ListParams) -> Result<(Vec<ItemRow>, i64)> {
    let pat = like(&p.q);
    let rows = sqlx::query_as(concat!(
        "SELECT ",
        item_cols!(),
        " FROM items WHERE kind = 'movie' AND (? IS NULL OR title LIKE ? ESCAPE '\\')
          ORDER BY title COLLATE NOCASE LIMIT ? OFFSET ?"
    ))
    .bind(&pat)
    .bind(&pat)
    .bind(p.limit)
    .bind(p.offset)
    .fetch_all(pool)
    .await?;
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM items WHERE kind = 'movie' AND (? IS NULL OR title LIKE ? ESCAPE '\\')",
    )
    .bind(&pat)
    .bind(&pat)
    .fetch_one(pool)
    .await?;
    Ok((rows, total))
}

pub async fn item(pool: &SqlitePool, id: i64) -> Result<Option<ItemRow>> {
    Ok(
        sqlx::query_as(concat!("SELECT ", item_cols!(), " FROM items WHERE id = ?"))
            .bind(id)
            .fetch_optional(pool)
            .await?,
    )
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
