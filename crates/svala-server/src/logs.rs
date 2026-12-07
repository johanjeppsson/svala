//! Keeps the most recent warnings and errors in memory, so admins can see what went wrong without
//! shell access to the server.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Mutex, OnceLock};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

const CAPACITY: usize = 200;

#[derive(Debug, Clone)]
pub struct LogEntry {
    /// Unix milliseconds.
    pub time_ms: i64,
    pub level: Level,
    /// Module that logged it, e.g. `svala_server::jobs`.
    pub target: String,
    pub message: String,
}

fn buffer() -> &'static Mutex<VecDeque<LogEntry>> {
    static BUF: OnceLock<Mutex<VecDeque<LogEntry>>> = OnceLock::new();
    BUF.get_or_init(|| Mutex::new(VecDeque::with_capacity(CAPACITY)))
}

/// Recent warnings and errors, newest first.
pub fn recent() -> Vec<LogEntry> {
    buffer().lock().unwrap().iter().rev().cloned().collect()
}

pub fn record(entry: LogEntry) {
    let mut b = buffer().lock().unwrap();
    if b.len() == CAPACITY {
        b.pop_front();
    }
    b.push_back(entry);
}

/// A `tracing` layer that records WARN and ERROR events.
pub struct CaptureLayer;

#[derive(Default)]
struct Fields {
    message: String,
    rest: String,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_owned();
        } else {
            let _ = write!(self.rest, " {}={value}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            let _ = write!(self.rest, " {}={value:?}", field.name());
        }
    }
}

impl<S: Subscriber> Layer<S> for CaptureLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        if *meta.level() > Level::WARN {
            return;
        }
        let mut f = Fields::default();
        event.record(&mut f);
        let time_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        record(LogEntry {
            time_ms,
            level: *meta.level(),
            target: meta.target().to_owned(),
            message: format!("{}{}", f.message, f.rest),
        });
    }
}
