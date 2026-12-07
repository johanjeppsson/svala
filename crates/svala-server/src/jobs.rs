//! Background jobs: a persistent queue of finite work (library scans), run one at a time, with
//! live progress, cancellation, history and a scheduler for periodic rescans.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use sqlx::{FromRow, SqlitePool};
use tokio::sync::Notify;
use tracing::{info, warn};

use crate::accounts::now;
use crate::db::{self, Access, ListParams};
use crate::scan::{self, Cancelled, ScanCtl};

/// Settings key: minutes between automatic rescans of all libraries (0 = off).
pub const SETTING_SCAN_INTERVAL: &str = "library_scan_interval_minutes";
pub const DEFAULT_SCAN_INTERVAL_MINUTES: u32 = 60;
/// Concurrent ffprobe processes during a scan.
const SCAN_CONCURRENCY: usize = 4;
/// Finished jobs kept in the history.
const HISTORY: i64 = 200;

#[derive(Debug, Clone, FromRow, PartialEq)]
pub struct JobRow {
    pub id: i64,
    pub kind: String,
    pub library_id: Option<i64>,
    pub trigger: String,
    pub state: String,
    pub progress_done: i64,
    pub progress_total: Option<i64>,
    pub error: Option<String>,
    pub result: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    #[sqlx(skip)]
    pub current: Option<String>,
}

impl JobRow {
    pub fn is_active(&self) -> bool {
        self.state == "queued" || self.state == "running"
    }
}

macro_rules! job_cols {
    () => {
        "id, kind, library_id, trigger, state, progress_done, progress_total, error, result, created_at, started_at, finished_at"
    };
}

struct Active {
    library_id: i64,
    ctl: Arc<ScanCtl>,
}

pub struct JobRunner {
    pool: SqlitePool,
    /// Queued and running jobs, by job id.
    active: Mutex<HashMap<i64, Active>>,
    wake: Notify,
    /// Held while a scan runs, so a library can't be deleted underneath it.
    scan_lock: tokio::sync::Mutex<()>,
    /// Unix time of the next scheduled rescan (None = scheduling off).
    pub next_scheduled_scan: Mutex<Option<i64>>,
}

impl JobRunner {
    /// Creates the runner and starts its worker. Jobs left queued or running by a previous
    /// process are marked failed.
    pub async fn start(pool: SqlitePool) -> Result<Arc<Self>> {
        sqlx::query(
            "UPDATE jobs SET state = 'failed', error = 'Interrupted by a server restart.', finished_at = ?
             WHERE state IN ('queued', 'running')",
        )
        .bind(now())
        .execute(&pool)
        .await?;
        let runner = Arc::new(JobRunner {
            pool,
            active: Mutex::default(),
            wake: Notify::new(),
            scan_lock: tokio::sync::Mutex::new(()),
            next_scheduled_scan: Mutex::new(None),
        });
        tokio::spawn(runner.clone().worker());
        Ok(runner)
    }

    /// Queues a scan of a library, or returns the scan already queued or running for it.
    pub async fn enqueue_scan(&self, library_id: i64, trigger: &str) -> Result<JobRow> {
        let existing = {
            let active = self.active.lock().unwrap();
            active
                .iter()
                .find(|(_, a)| a.library_id == library_id)
                .map(|(id, _)| *id)
        };
        if let Some(id) = existing
            && let Some(job) = self.get(id).await?
        {
            return Ok(job);
        }
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO jobs (kind, library_id, trigger, state, created_at)
             VALUES ('library_scan', ?, ?, 'queued', ?) RETURNING id",
        )
        .bind(library_id)
        .bind(trigger)
        .bind(now())
        .fetch_one(&self.pool)
        .await?;
        self.active.lock().unwrap().insert(
            id,
            Active {
                library_id,
                ctl: Arc::default(),
            },
        );
        self.wake.notify_one();
        Ok(self.get(id).await?.expect("just inserted"))
    }

    /// Cancels a queued or running job. Returns the job (unchanged if already finished).
    pub async fn cancel(&self, id: i64) -> Result<Option<JobRow>> {
        let Some(job) = self.get(id).await? else {
            return Ok(None);
        };
        if job.state == "queued" {
            self.active.lock().unwrap().remove(&id);
            self.finish(id, "cancelled", None, None).await?;
        } else if let Some(a) = self.active.lock().unwrap().get(&id) {
            a.ctl.cancel.store(true, Ordering::Relaxed);
        }
        self.get(id).await
    }

    /// Cancels any scan of a library and waits for it to stop; then runs `f` while no scan runs.
    pub async fn with_library_idle<T>(
        &self,
        library_id: i64,
        f: impl AsyncFnOnce() -> Result<T>,
    ) -> Result<T> {
        let ids: Vec<i64> = {
            let active = self.active.lock().unwrap();
            active
                .iter()
                .filter(|(_, a)| a.library_id == library_id)
                .map(|(id, _)| *id)
                .collect()
        };
        for id in ids {
            self.cancel(id).await?;
        }
        let _guard = self.scan_lock.lock().await;
        f().await
    }

    /// The queued or running job for a library, if any.
    pub fn active_job_for(&self, library_id: i64) -> Option<i64> {
        let active = self.active.lock().unwrap();
        active
            .iter()
            .filter(|(_, a)| a.library_id == library_id)
            .map(|(id, _)| *id)
            .min()
    }

    pub async fn get(&self, id: i64) -> Result<Option<JobRow>> {
        let row: Option<JobRow> =
            sqlx::query_as(concat!("SELECT ", job_cols!(), " FROM jobs WHERE id = ?"))
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|r| self.live(r)))
    }

    /// Jobs, newest first: active ones with live progress, then history.
    pub async fn list(&self, p: &ListParams) -> Result<(Vec<JobRow>, i64)> {
        let rows: Vec<JobRow> = sqlx::query_as(concat!(
            "SELECT ",
            job_cols!(),
            " FROM jobs ORDER BY id DESC LIMIT ? OFFSET ?"
        ))
        .bind(p.limit)
        .bind(p.offset)
        .fetch_all(&self.pool)
        .await?;
        let total = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
            .fetch_one(&self.pool)
            .await?;
        Ok((rows.into_iter().map(|r| self.live(r)).collect(), total))
    }

    /// When each library last finished a successful scan.
    pub async fn last_scans(&self) -> Result<HashMap<i64, i64>> {
        let rows: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT library_id, MAX(finished_at) FROM jobs
             WHERE state = 'succeeded' AND library_id IS NOT NULL GROUP BY library_id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().collect())
    }

    fn live(&self, mut r: JobRow) -> JobRow {
        if r.state == "running"
            && let Some(a) = self.active.lock().unwrap().get(&r.id)
        {
            r.progress_done = a.ctl.done.load(Ordering::Relaxed) as i64;
            r.progress_total = a.ctl.total.lock().unwrap().map(|t| t as i64);
            r.current = a.ctl.current.lock().unwrap().clone();
        }
        r
    }

    async fn finish(
        &self,
        id: i64,
        state: &str,
        error: Option<String>,
        result: Option<String>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE jobs SET state = ?, error = ?, result = COALESCE(?, result), finished_at = ? WHERE id = ?",
        )
        .bind(state)
        .bind(error)
        .bind(result)
        .bind(now())
        .bind(id)
        .execute(&self.pool)
        .await?;
        // Keep the history bounded.
        sqlx::query(
            "DELETE FROM jobs WHERE state NOT IN ('queued', 'running') AND id NOT IN
               (SELECT id FROM jobs WHERE state NOT IN ('queued', 'running') ORDER BY id DESC LIMIT ?)",
        )
        .bind(HISTORY)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn worker(self: Arc<Self>) {
        loop {
            let next = {
                let active = self.active.lock().unwrap();
                active.keys().min().copied()
            };
            let Some(id) = next else {
                self.wake.notified().await;
                continue;
            };
            if let Err(e) = self.run(id).await {
                warn!(job = id, error = %e, "job bookkeeping failed");
                self.active.lock().unwrap().remove(&id);
            }
        }
    }

    async fn run(&self, id: i64) -> Result<()> {
        let _guard = self.scan_lock.lock().await;
        let Some((library_id, ctl)) = self
            .active
            .lock()
            .unwrap()
            .get(&id)
            .map(|a| (a.library_id, a.ctl.clone()))
        else {
            return Ok(()); // Cancelled while queued.
        };
        let Some(lib) = db::library(&self.pool, library_id, Access::ALL).await? else {
            self.active.lock().unwrap().remove(&id);
            return self
                .finish(id, "failed", Some("The library was deleted.".into()), None)
                .await;
        };
        sqlx::query("UPDATE jobs SET state = 'running', started_at = ? WHERE id = ?")
            .bind(now())
            .bind(id)
            .execute(&self.pool)
            .await?;
        info!(job = id, library = %lib.name, "scan started");
        let outcome = scan::scan_library(&self.pool, &lib, SCAN_CONCURRENCY, &ctl).await;
        let done = ctl.done.load(Ordering::Relaxed) as i64;
        let total = ctl.total.lock().unwrap().map(|t| t as i64);
        sqlx::query("UPDATE jobs SET progress_done = ?, progress_total = ? WHERE id = ?")
            .bind(done)
            .bind(total)
            .bind(id)
            .execute(&self.pool)
            .await?;
        self.active.lock().unwrap().remove(&id);
        match outcome {
            Ok(stats) => {
                info!(job = id, library = %lib.name, ?stats, "scan finished");
                self.finish(id, "succeeded", None, Some(serde_json::to_string(&stats)?))
                    .await
            }
            Err(e) if e.is::<Cancelled>() => {
                info!(job = id, library = %lib.name, "scan cancelled");
                self.finish(id, "cancelled", None, None).await
            }
            Err(e) => {
                warn!(job = id, library = %lib.name, error = %e, "scan failed");
                self.finish(id, "failed", Some(format!("{e:#}")), None)
                    .await
            }
        }
    }
}

pub async fn scan_interval_minutes(pool: &SqlitePool) -> Result<u32> {
    Ok(db::get_setting(pool, SETTING_SCAN_INTERVAL)
        .await?
        .unwrap_or(DEFAULT_SCAN_INTERVAL_MINUTES))
}

/// Periodically rescans every library (NFS shares don't deliver file-change notifications).
/// The first pass runs shortly after startup, to pick up changes made while the server was down.
pub async fn run_scheduler(runner: Arc<JobRunner>, pool: SqlitePool) {
    let mut next = now() + 30;
    loop {
        let minutes = scan_interval_minutes(&pool)
            .await
            .unwrap_or(DEFAULT_SCAN_INTERVAL_MINUTES);
        if minutes == 0 {
            next = i64::MAX;
            *runner.next_scheduled_scan.lock().unwrap() = None;
        } else {
            // Re-read every tick, so changing the interval takes effect without a restart.
            next = next.min(now() + i64::from(minutes) * 60);
            *runner.next_scheduled_scan.lock().unwrap() = Some(next);
            if now() >= next {
                match db::libraries(&pool, Access::ALL).await {
                    Ok(libs) => {
                        for lib in libs {
                            if let Err(e) = runner.enqueue_scan(lib.id, "scheduled").await {
                                warn!(error = %e, "scheduling scan failed");
                            }
                        }
                    }
                    Err(e) => warn!(error = %e, "listing libraries failed"),
                }
                next = now() + i64::from(minutes) * 60;
            }
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}
