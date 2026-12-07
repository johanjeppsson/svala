//! "Now playing": who is watching what, how (direct play / remux / transcode) and why.
//!
//! Built from what clients already do: asking for a playback plan (mode and reasons), reading the
//! file or stream (activity), and reporting progress (position). Nothing extra is required from
//! clients. Server-side streams (remux / transcode) can be stopped; direct play reads the file and
//! can't be interrupted from the server.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio_util::sync::CancellationToken;

use crate::accounts::now;
use crate::plan::Mode;

/// Seconds without any activity after which a session is dropped from the list.
const FORGET_AFTER_SECS: i64 = 10 * 60;
/// Seconds after the last sign of progress during which a session counts as playing.
const PLAYING_WITHIN_SECS: i64 = 30;

#[derive(Debug, Clone)]
pub struct Session {
    pub id: u64,
    /// The sign-in session (device) watching.
    pub session_id: i64,
    pub user_id: i64,
    pub user_name: String,
    pub avatar_color: String,
    pub device_name: Option<String>,
    pub item_id: i64,
    pub title: String,
    pub series_title: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub mode: Mode,
    pub summary: String,
    pub reasons: Vec<String>,
    pub position_seconds: Option<f64>,
    pub duration_seconds: Option<f64>,
    pub started_at: i64,
    /// Last time the position moved or a stream/file chunk was requested.
    pub last_active_at: i64,
    /// Server-side streams currently open for this session.
    pub streams: usize,
}

impl Session {
    pub fn is_playing(&self) -> bool {
        now() - self.last_active_at <= PLAYING_WITHIN_SECS
    }
}

/// Identifies the viewer: one sign-in session watching one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    session_id: i64,
    item_id: i64,
}

struct Entry {
    s: Session,
    stops: HashMap<u64, CancellationToken>,
}

/// The viewer and item a playback event is about.
pub struct Viewer<'a> {
    pub session_id: i64,
    pub user_id: i64,
    pub user_name: &'a str,
    pub avatar_color: &'a str,
    pub device_name: Option<&'a str>,
}

pub struct ItemInfo<'a> {
    pub id: i64,
    pub title: &'a str,
    pub series_title: Option<&'a str>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub duration_seconds: Option<f64>,
}

#[derive(Default)]
pub struct Activity {
    entries: Mutex<HashMap<Key, Entry>>,
    next_id: Mutex<u64>,
}

/// Removes a stream's stop handle when the stream ends.
pub struct StreamHandle {
    activity: Arc<Activity>,
    key: Key,
    stream_id: u64,
}

impl Activity {
    fn next(&self) -> u64 {
        let mut n = self.next_id.lock().unwrap();
        *n += 1;
        *n
    }

    /// A client planned playback: start (or update) its session with the decision.
    pub fn planned(
        &self,
        v: &Viewer,
        item: &ItemInfo,
        mode: Mode,
        summary: &str,
        reasons: &[String],
    ) {
        let key = Key {
            session_id: v.session_id,
            item_id: item.id,
        };
        let t = now();
        let id = self.next();
        let mut entries = self.entries.lock().unwrap();
        // One thing at a time per device: starting something else replaces what it was playing.
        entries.retain(|k, e| {
            k.session_id != v.session_id || k.item_id == item.id || !e.stops.is_empty()
        });
        let e = entries.entry(key).or_insert_with(|| Entry {
            s: Session {
                id,
                session_id: v.session_id,
                user_id: v.user_id,
                user_name: v.user_name.to_owned(),
                avatar_color: v.avatar_color.to_owned(),
                device_name: v.device_name.map(str::to_owned),
                item_id: item.id,
                title: item.title.to_owned(),
                series_title: item.series_title.map(str::to_owned),
                season: item.season,
                episode: item.episode,
                mode,
                summary: String::new(),
                reasons: vec![],
                position_seconds: None,
                duration_seconds: item.duration_seconds,
                started_at: t,
                last_active_at: t,
                streams: 0,
            },
            stops: HashMap::new(),
        });
        e.s.mode = mode;
        e.s.summary = summary.to_owned();
        e.s.reasons = reasons.to_vec();
        e.s.last_active_at = t;
    }

    fn touch(&self, session_id: i64, item_id: i64) -> Option<Key> {
        let key = Key {
            session_id,
            item_id,
        };
        let mut entries = self.entries.lock().unwrap();
        let e = entries.get_mut(&key)?;
        e.s.last_active_at = now();
        Some(key)
    }

    /// The file was read (direct play).
    pub fn file_read(&self, session_id: i64, item_id: i64) {
        self.touch(session_id, item_id);
    }

    /// A server-side stream started. Returns the token that stops it, and a handle to keep for the
    /// stream's lifetime.
    pub fn stream_started(
        self: &Arc<Self>,
        session_id: i64,
        item_id: i64,
    ) -> (CancellationToken, Option<StreamHandle>) {
        let token = CancellationToken::new();
        let Some(key) = self.touch(session_id, item_id) else {
            return (token, None); // Not planned (e.g. a direct API client): untracked.
        };
        let stream_id = self.next();
        let mut entries = self.entries.lock().unwrap();
        if let Some(e) = entries.get_mut(&key) {
            e.stops.insert(stream_id, token.clone());
            e.s.streams = e.stops.len();
        }
        (
            token,
            Some(StreamHandle {
                activity: self.clone(),
                key,
                stream_id,
            }),
        )
    }

    /// The client reported its position.
    pub fn progress(&self, session_id: i64, item_id: i64, position: f64) {
        let key = Key {
            session_id,
            item_id,
        };
        let mut entries = self.entries.lock().unwrap();
        if let Some(e) = entries.get_mut(&key) {
            if e.s
                .position_seconds
                .is_none_or(|p| (p - position).abs() > 0.5)
            {
                e.s.last_active_at = now();
            }
            e.s.position_seconds = Some(position);
        }
    }

    /// Current sessions, most recently started first.
    pub fn list(&self) -> Vec<Session> {
        let t = now();
        let mut entries = self.entries.lock().unwrap();
        entries.retain(|_, e| !e.stops.is_empty() || t - e.s.last_active_at <= FORGET_AFTER_SECS);
        let mut out: Vec<Session> = entries.values().map(|e| e.s.clone()).collect();
        out.sort_by_key(|s| std::cmp::Reverse(s.started_at));
        out
    }

    /// Stops a session's server-side streams. `None` if there's no such session; `Some(false)` if it
    /// has no stream to stop (direct play).
    pub fn stop(&self, id: u64) -> Option<bool> {
        let mut entries = self.entries.lock().unwrap();
        let (key, e) = entries.iter_mut().find(|(_, e)| e.s.id == id)?;
        let key = *key;
        if e.stops.is_empty() {
            return Some(false);
        }
        for t in e.stops.values() {
            t.cancel();
        }
        entries.remove(&key);
        Some(true)
    }

    pub fn playing_count(&self) -> usize {
        self.list().iter().filter(|s| s.is_playing()).count()
    }
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        let mut entries = self.activity.entries.lock().unwrap();
        if let Some(e) = entries.get_mut(&self.key) {
            e.stops.remove(&self.stream_id);
            e.s.streams = e.stops.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewer(session_id: i64) -> Viewer<'static> {
        Viewer {
            session_id,
            user_id: 1,
            user_name: "Kid",
            avatar_color: "#fff",
            device_name: Some("TV"),
        }
    }

    fn item(id: i64) -> ItemInfo<'static> {
        ItemInfo {
            id,
            title: "Episode",
            series_title: Some("Show"),
            season: Some(1),
            episode: Some(2),
            duration_seconds: Some(100.0),
        }
    }

    #[test]
    fn sessions_follow_plans_streams_and_progress() {
        let a = Arc::new(Activity::default());
        a.planned(
            &viewer(1),
            &item(10),
            Mode::FullTranscode,
            "Full transcode",
            &["HEVC not supported".into()],
        );
        let list = a.list();
        assert_eq!(list.len(), 1);
        assert!(list[0].is_playing());

        // Streams can be stopped; stopping cancels the token and drops the session.
        let (token, handle) = a.stream_started(1, 10);
        assert_eq!(a.list()[0].streams, 1);
        a.progress(1, 10, 42.0);
        assert_eq!(a.list()[0].position_seconds, Some(42.0));
        let id = a.list()[0].id;
        assert_eq!(a.stop(id), Some(true));
        assert!(token.is_cancelled());
        drop(handle);
        assert!(a.list().is_empty());
        assert_eq!(a.stop(id), None);

        // Direct play can't be stopped from the server.
        a.planned(&viewer(2), &item(11), Mode::DirectPlay, "Direct play", &[]);
        let id = a.list()[0].id;
        assert_eq!(a.stop(id), Some(false));

        // Starting something else on the same device replaces the old session.
        a.planned(&viewer(2), &item(12), Mode::DirectPlay, "Direct play", &[]);
        let items: Vec<i64> = a.list().iter().map(|s| s.item_id).collect();
        assert_eq!(items, [12]);
        // Untracked streams (no plan) still get a token.
        let (_, handle) = a.stream_started(3, 99);
        assert!(handle.is_none());
    }
}
