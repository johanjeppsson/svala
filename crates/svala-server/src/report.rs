//! Dry-run playback report: how would a given client play the whole library?

use std::collections::BTreeMap;

use anyhow::Result;
use sqlx::SqlitePool;

use crate::db;
use crate::plan::{self, ClientCaps, Mode};

pub struct Report {
    pub client: String,
    pub total: usize,
    pub unprobed: usize,
    pub modes: BTreeMap<Mode, usize>,
    /// (mode, cause) → count
    pub causes: BTreeMap<(Mode, String), usize>,
}

pub async fn build(pool: &SqlitePool, caps: &ClientCaps) -> Result<Report> {
    let mut r = Report {
        client: caps.name.clone(),
        total: 0,
        unprobed: 0,
        modes: BTreeMap::new(),
        causes: BTreeMap::new(),
    };
    for item in db::all_items(pool).await? {
        r.total += 1;
        let Some(media) = item.media() else {
            r.unprobed += 1;
            continue;
        };
        let p = plan::plan(&media, caps, None);
        *r.modes.entry(p.mode).or_default() += 1;
        *r.causes.entry((p.mode, p.cause)).or_default() += 1;
    }
    Ok(r)
}

impl Report {
    pub fn print(&self) {
        let pct = |n: usize| 100.0 * n as f64 / self.total.max(1) as f64;
        println!("Playback report for {} — {} items", self.client, self.total);
        for (mode, n) in &self.modes {
            println!("  {:<24} {:>6}  {:>5.1}%", mode.label(), n, pct(*n));
        }
        if self.unprobed > 0 {
            println!(
                "  {:<24} {:>6}  {:>5.1}%",
                "Not probed (errors)",
                self.unprobed,
                pct(self.unprobed)
            );
        }
        println!("\nWhy (top causes):");
        let mut causes: Vec<_> = self
            .causes
            .iter()
            .filter(|((m, _), _)| *m != Mode::DirectPlay)
            .collect();
        causes.sort_by(|a, b| b.1.cmp(a.1));
        for ((mode, cause), n) in causes.into_iter().take(15) {
            println!("  {n:>6}  [{}] {cause}", mode.label());
        }
    }

    pub fn to_json(&self) -> BTreeMap<String, serde_json::Value> {
        let mut m = BTreeMap::new();
        m.insert("client".into(), self.client.clone().into());
        m.insert("total".into(), self.total.into());
        m.insert("unprobed".into(), self.unprobed.into());
        m.insert(
            "modes".into(),
            serde_json::to_value(
                self.modes
                    .iter()
                    .map(|(k, v)| (k.label(), *v))
                    .collect::<BTreeMap<_, _>>(),
            )
            .unwrap(),
        );
        m.insert(
            "causes".into(),
            serde_json::to_value(
                self.causes.iter().map(|((mode, c), n)| serde_json::json!({"mode": mode.label(), "cause": c, "count": n})).collect::<Vec<_>>(),
            )
            .unwrap(),
        );
        m
    }
}
