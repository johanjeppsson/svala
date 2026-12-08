//! Per-user watch state: resume positions, played flags, continue watching and next up.

use std::collections::HashMap;

use anyhow::Result;
use sqlx::{FromRow, SqlitePool};

use crate::accounts::now;
use crate::db::{Access, ItemRow, ListParams, item_cols, listed, visible};

/// Reaching this fraction of the duration marks an item played (credits are usually skipped).
pub const PLAYED_FRACTION: f64 = 0.9;
/// Positions before this aren't worth resuming from (the item was just opened). Short items use
/// 10 % of their duration instead, if that's smaller.
pub const MIN_RESUME_SECONDS: f64 = 30.0;

#[derive(Debug, Clone, Default, PartialEq, FromRow)]
pub struct StateRow {
    pub item_id: i64,
    pub position_seconds: f64,
    pub played: bool,
    pub play_count: i64,
    pub last_played_at: Option<i64>,
    /// Hidden from Continue watching and Next up until it's played again.
    pub hidden: bool,
}

macro_rules! state_cols {
    () => {
        "item_id, position_seconds, played, play_count, last_played_at, hidden"
    };
}

/// Watch state for the given items (items without state are absent).
pub async fn states(
    pool: &SqlitePool,
    user_id: i64,
    item_ids: &[i64],
) -> Result<HashMap<i64, StateRow>> {
    if item_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<StateRow> = sqlx::query_as(concat!(
        "SELECT ",
        state_cols!(),
        " FROM user_item_state WHERE user_id = ? AND item_id IN (SELECT value FROM json_each(?))"
    ))
    .bind(user_id)
    .bind(serde_json::to_string(item_ids)?)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|r| (r.item_id, r)).collect())
}

pub async fn state(pool: &SqlitePool, user_id: i64, item_id: i64) -> Result<StateRow> {
    Ok(states(pool, user_id, &[item_id])
        .await?
        .remove(&item_id)
        .unwrap_or(StateRow {
            item_id,
            ..Default::default()
        }))
}

/// Saves a change in watch state. Watching again brings a hidden item back.
async fn save(pool: &SqlitePool, user_id: i64, s: &StateRow) -> Result<()> {
    sqlx::query(
        "INSERT INTO user_item_state (user_id, item_id, position_seconds, played, play_count, last_played_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(user_id, item_id) DO UPDATE SET position_seconds = excluded.position_seconds,
           played = excluded.played, play_count = excluded.play_count, last_played_at = excluded.last_played_at,
           hidden = 0",
    )
    .bind(user_id)
    .bind(s.item_id)
    .bind(s.position_seconds)
    .bind(s.played)
    .bind(s.play_count)
    .bind(s.last_played_at)
    .execute(pool)
    .await?;
    Ok(())
}

/// Pure state transition for a progress report.
///
/// Near the end (≥ 90 %) the item becomes played and the resume point resets. The play count only
/// goes up when a watch actually completes: repeated reports after the end don't count again.
pub fn apply_progress(prev: &StateRow, position: f64, duration: Option<f64>, at: i64) -> StateRow {
    let mut s = prev.clone();
    s.last_played_at = Some(at);
    let finished = duration.is_some_and(|d| d > 0.0 && position >= d * PLAYED_FRACTION);
    if finished {
        if !prev.played || prev.position_seconds > 0.0 {
            s.play_count += 1;
        }
        s.played = true;
        s.position_seconds = 0.0;
    } else {
        let min = duration.map_or(MIN_RESUME_SECONDS, |d| (d * 0.1).min(MIN_RESUME_SECONDS));
        s.position_seconds = if position < min { 0.0 } else { position };
    }
    s
}

/// Progress on a file: kept on the version that holds the watch state (see
/// [`ItemRow::state_id`]). Finishing a part that has more after it isn't finishing the title: its
/// position just resets. Finishing the last part marks the whole title played.
pub async fn report_progress(
    pool: &SqlitePool,
    user_id: i64,
    item: &ItemRow,
    position: f64,
    duration: Option<f64>,
) -> Result<StateRow> {
    let prev = state(pool, user_id, item.state_id()).await?;
    let finished = duration.is_some_and(|d| d > 0.0 && position >= d * PLAYED_FRACTION);
    let s = if finished && item.next_part.is_some() {
        StateRow {
            position_seconds: 0.0,
            last_played_at: Some(now()),
            ..prev
        }
    } else {
        apply_progress(&prev, position, duration, now())
    };
    save(pool, user_id, &s).await?;
    if finished
        && item.next_part.is_none()
        && let Some(first) = item.part_of
    {
        set_played(pool, user_id, first, true).await?;
    }
    Ok(s)
}

/// Mark played (resets the resume point) or unplayed (also clears the resume point).
pub async fn set_played(
    pool: &SqlitePool,
    user_id: i64,
    item_id: i64,
    played: bool,
) -> Result<StateRow> {
    let mut s = state(pool, user_id, item_id).await?;
    if played {
        if !s.played {
            s.play_count += 1;
        }
        s.last_played_at = Some(now());
    }
    s.played = played;
    s.position_seconds = 0.0;
    save(pool, user_id, &s).await?;
    Ok(s)
}

/// Hide an item from Continue watching and Next up (or show it again), keeping its resume point.
/// Playing it, or marking it played, shows it again.
pub async fn set_hidden(pool: &SqlitePool, user_id: i64, item_id: i64, hidden: bool) -> Result<()> {
    sqlx::query(
        "INSERT INTO user_item_state (user_id, item_id, hidden) VALUES (?, ?, ?)
         ON CONFLICT(user_id, item_id) DO UPDATE SET hidden = excluded.hidden",
    )
    .bind(user_id)
    .bind(item_id)
    .bind(hidden)
    .execute(pool)
    .await?;
    Ok(())
}

/// Mark every visible episode of a series played or unplayed.
pub async fn set_series_played(
    pool: &SqlitePool,
    show_id: i64,
    a: Access,
    played: bool,
) -> Result<()> {
    if played {
        sqlx::query(concat!(
            "INSERT INTO user_item_state (user_id, item_id, position_seconds, played, play_count, last_played_at)
             SELECT ?, id, 0, 1, 1, ? FROM items WHERE show_id = ?",
            visible!(""),
            listed!(""),
            " ON CONFLICT(user_id, item_id) DO UPDATE SET
               play_count = user_item_state.play_count + (1 - user_item_state.played),
               played = 1, position_seconds = 0,
               last_played_at = CASE WHEN user_item_state.played THEN user_item_state.last_played_at
                                     ELSE excluded.last_played_at END"
        ))
        .bind(a.user_id)
        .bind(now())
        .bind(show_id)
        .bind(a.all)
        .bind(a.user_id)
        .execute(pool)
        .await?;
    } else {
        sqlx::query(concat!(
            "UPDATE user_item_state SET played = 0, position_seconds = 0
             WHERE user_id = ? AND item_id IN (SELECT id FROM items WHERE show_id = ?",
            visible!(""),
            ")"
        ))
        .bind(a.user_id)
        .bind(show_id)
        .bind(a.all)
        .bind(a.user_id)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// Partly watched items, most recently watched first.
pub async fn continue_watching(
    pool: &SqlitePool,
    a: Access,
    p: &ListParams,
) -> Result<(Vec<ItemRow>, i64)> {
    let rows = sqlx::query_as(concat!(
        "SELECT ",
        item_cols!(),
        " FROM items JOIN user_item_state u ON u.item_id = items.id
         WHERE u.user_id = ? AND u.position_seconds > 0 AND NOT u.hidden AND items.version_of IS NULL",
        visible!("items."),
        " ORDER BY u.last_played_at DESC LIMIT ? OFFSET ?"
    ))
    .bind(a.user_id)
    .bind(a.all)
    .bind(a.user_id)
    .bind(p.limit)
    .bind(p.offset)
    .fetch_all(pool)
    .await?;
    let total = sqlx::query_scalar(concat!(
        "SELECT COUNT(*) FROM items JOIN user_item_state u ON u.item_id = items.id
         WHERE u.user_id = ? AND u.position_seconds > 0 AND NOT u.hidden AND items.version_of IS NULL",
        visible!("items.")
    ))
    .bind(a.user_id)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_one(pool)
    .await?;
    Ok((rows, total))
}

/// For each series the user is watching, the first unplayed episode after the most recently played
/// one. Series whose next episode is already in progress are left out (it's in continue watching).
/// Most recently watched series first.
pub async fn next_up(pool: &SqlitePool, a: Access, p: &ListParams) -> Result<(Vec<ItemRow>, i64)> {
    // One query: the most recently played episode per series (`last`), then the first listed
    // unplayed episode after it. Series whose next episode is in progress (it's in Continue
    // watching) or hidden are left out.
    let rows: Vec<ItemRow> = sqlx::query_as(concat!(
        "WITH last AS (
           SELECT show_id AS l_show, season AS l_season, episode AS l_episode, at AS l_at FROM (
             SELECT items.show_id, COALESCE(items.season, 0) AS season, COALESCE(items.episode, 0) AS episode,
                    u.last_played_at AS at,
                    ROW_NUMBER() OVER (PARTITION BY items.show_id
                      ORDER BY u.last_played_at DESC, items.season DESC, items.episode DESC) AS rn
             FROM user_item_state u JOIN items ON items.id = u.item_id
             WHERE u.user_id = ? AND u.played AND items.show_id IS NOT NULL",
        visible!("items."),
        listed!("items."),
        ") WHERE rn = 1
         )
         SELECT ",
        item_cols!(),
        " FROM last JOIN items ON items.id = (
             SELECT i.id FROM items i
             WHERE i.show_id = last.l_show
               AND (COALESCE(i.season, 0), COALESCE(i.episode, 0)) > (last.l_season, last.l_episode)
               AND NOT EXISTS (SELECT 1 FROM user_item_state p WHERE p.item_id = i.id AND p.user_id = ? AND p.played)",
        visible!("i."),
        listed!("i."),
        " ORDER BY i.season, i.episode LIMIT 1)
         LEFT JOIN user_item_state s ON s.item_id = items.id AND s.user_id = ?
         WHERE COALESCE(s.position_seconds, 0) = 0 AND NOT COALESCE(s.hidden, 0)
         ORDER BY last.l_at DESC"
    ))
    .bind(a.user_id)
    .bind(a.all)
    .bind(a.user_id)
    .bind(a.user_id)
    .bind(a.all)
    .bind(a.user_id)
    .bind(a.user_id)
    .fetch_all(pool)
    .await?;
    let total = rows.len() as i64;
    let page = rows
        .into_iter()
        .skip(p.offset as usize)
        .take(p.limit as usize)
        .collect();
    Ok((page, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(position: f64, played: bool, count: i64) -> StateRow {
        StateRow {
            item_id: 1,
            position_seconds: position,
            played,
            play_count: count,
            last_played_at: None,
            hidden: false,
        }
    }

    #[test]
    fn progress_transitions() {
        let d = Some(1000.0);
        // Just opened: not a resume point.
        let s = apply_progress(&st(0.0, false, 0), 12.0, d, 5);
        assert_eq!(
            (s.position_seconds, s.played, s.last_played_at),
            (0.0, false, Some(5))
        );
        // Mid-way.
        let s = apply_progress(&s, 400.0, d, 6);
        assert_eq!((s.position_seconds, s.played), (400.0, false));
        // Credits: played, resume point cleared, counted once.
        let s = apply_progress(&s, 905.0, d, 7);
        assert_eq!((s.position_seconds, s.played, s.play_count), (0.0, true, 1));
        let s = apply_progress(&s, 950.0, d, 8);
        assert_eq!(s.play_count, 1, "reports after the end don't count again");
        // Rewatch: stays played while in progress, counts again on completion.
        let s = apply_progress(&s, 300.0, d, 9);
        assert_eq!((s.position_seconds, s.played), (300.0, true));
        let s = apply_progress(&s, 990.0, d, 10);
        assert_eq!(s.play_count, 2);
        // Unknown duration never auto-completes.
        let s = apply_progress(&st(0.0, false, 0), 5000.0, None, 1);
        assert_eq!((s.position_seconds, s.played), (5000.0, false));
        // Short clips resume from 10 % in.
        assert_eq!(
            apply_progress(&st(0.0, false, 0), 15.0, Some(100.0), 1).position_seconds,
            15.0
        );
    }
}
