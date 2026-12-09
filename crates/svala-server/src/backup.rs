//! Daily copies of the database (watch history, profiles, identification), so a broken disk or a
//! bad upgrade costs at most a day. Each copy is a complete, consistent SQLite file made with
//! `VACUUM INTO` while the server keeps running; restoring is copying one back over the database.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use sqlx::SqlitePool;

/// How many copies to keep (one a day: a week back).
pub const KEEP: usize = 7;
/// How old the newest copy may get before the next one is made.
pub const EVERY_SECS: i64 = 24 * 3600;

/// One backup file.
#[derive(Debug, Clone)]
pub struct Backup {
    pub path: PathBuf,
    /// Unix seconds.
    pub made_at: i64,
    pub bytes: u64,
}

/// The backups in `dir`, newest first. Only files this module wrote (`svala-*.db`) count.
pub fn list(dir: &Path) -> Vec<Backup> {
    let mut found: Vec<Backup> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if !(name.starts_with("svala-") && name.ends_with(".db")) {
                return None;
            }
            let meta = e.metadata().ok()?;
            let made_at = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs() as i64;
            Some(Backup {
                path: e.path(),
                made_at,
                bytes: meta.len(),
            })
        })
        .collect();
    found.sort_by(|a, b| b.made_at.cmp(&a.made_at).then(b.path.cmp(&a.path)));
    found
}

/// Makes a backup now and removes all but the newest [KEEP].
pub async fn backup_now(pool: &SqlitePool, dir: &Path) -> Result<Backup> {
    tokio::fs::create_dir_all(dir)
        .await
        .with_context(|| format!("creating {}", dir.display()))?;
    let stamp = time::OffsetDateTime::now_utc()
        .format(time::macros::format_description!(
            "[year][month][day]-[hour][minute][second]"
        ))
        .context("formatting the time")?;
    let path = dir.join(format!("svala-{stamp}.db"));
    // VACUUM INTO refuses to overwrite; a second backup within the same second just waits.
    let partial = dir.join(format!(".svala-{stamp}.db.partial"));
    let _ = tokio::fs::remove_file(&partial).await;
    sqlx::query("VACUUM INTO ?")
        .bind(partial.to_string_lossy().into_owned())
        .execute(pool)
        .await
        .context("copying the database")?;
    // Only a finished copy gets a backup's name.
    tokio::fs::rename(&partial, &path).await?;
    for old in list(dir).into_iter().skip(KEEP) {
        let _ = tokio::fs::remove_file(&old.path).await;
    }
    let bytes = tokio::fs::metadata(&path).await?.len();
    Ok(Backup {
        path,
        made_at: crate::accounts::now(),
        bytes,
    })
}

/// Runs for as long as the server does: a backup at start if the newest is a day old (or there is
/// none), then whenever it gets that old again.
pub async fn run(pool: SqlitePool, dir: PathBuf) {
    loop {
        let due = list(&dir)
            .first()
            .is_none_or(|b| crate::accounts::now() - b.made_at >= EVERY_SECS);
        if due {
            match backup_now(&pool, &dir).await {
                Ok(b) => {
                    tracing::info!(path = %b.path.display(), bytes = b.bytes, "database backed up")
                }
                Err(e) => {
                    tracing::warn!(dir = %dir.display(), error = format!("{e:#}"), "database backup failed")
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keeps_a_week_of_complete_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let pool = crate::db::open(&tmp.path().join("svala.db")).await.unwrap();
        sqlx::query("INSERT INTO libraries (name, kind, path) VALUES ('TV', 'tv', '/tv')")
            .execute(&pool)
            .await
            .unwrap();
        let dir = tmp.path().join("backups");
        // Older copies, as if from earlier days.
        std::fs::create_dir_all(&dir).unwrap();
        for d in 1..=8 {
            let p = dir.join(format!("svala-2026010{d}-000000.db"));
            std::fs::write(&p, b"old").unwrap();
            let t =
                std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + d * 86400);
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        std::fs::write(dir.join("notes.txt"), b"not a backup").unwrap();

        let b = backup_now(&pool, &dir).await.unwrap();
        let kept = list(&dir);
        assert_eq!(kept.len(), KEEP);
        assert_eq!(kept[0].path, b.path, "the new copy is the newest");
        assert!(dir.join("notes.txt").exists(), "other files are left alone");
        assert!(
            !dir.join("svala-20260101-000000.db").exists(),
            "the oldest went"
        );

        // The copy is a working database with the data in it.
        let copy = crate::db::open(&b.path).await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM libraries")
            .fetch_one(&copy)
            .await
            .unwrap();
        assert_eq!(n, 1);
    }
}
