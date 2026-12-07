//! Server health facts for the admin dashboard: versions, load, disk space and sizes.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::sync::OnceCell;

/// First line of `ffmpeg -version` (null if ffmpeg can't be run). Cached after the first call.
pub async fn ffmpeg_version() -> Option<String> {
    static V: OnceCell<Option<String>> = OnceCell::const_new();
    V.get_or_init(|| async {
        let out = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout);
        let line = s.lines().next()?;
        // "ffmpeg version 6.1.1-3ubuntu5 Copyright ..." → "6.1.1-3ubuntu5"
        Some(
            line.strip_prefix("ffmpeg version ")
                .unwrap_or(line)
                .split_whitespace()
                .next()?
                .to_owned(),
        )
    })
    .await
    .clone()
}

/// (free, total) bytes on the filesystem holding `path`.
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated path and `st` a properly sized out-parameter.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let block = st.f_frsize as u64;
    Some((st.f_bavail as u64 * block, st.f_blocks as u64 * block))
}

/// 1, 5 and 15 minute load averages (Linux).
pub fn load_average() -> Option<[f64; 3]> {
    let s = std::fs::read_to_string("/proc/loadavg").ok()?;
    let mut it = s.split_whitespace().map(|x| x.parse::<f64>().ok());
    Some([it.next()??, it.next()??, it.next()??])
}

/// Resident memory of this process in bytes (Linux).
pub fn memory_rss_bytes() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb: u64 = s
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    Some(kb * 1024)
}

/// Total size of a directory tree, recomputed at most once a minute (it walks the disk).
pub async fn dir_size_cached(path: PathBuf) -> u64 {
    static CACHE: Mutex<Option<(PathBuf, Instant, u64)>> = Mutex::new(None);
    if let Some((p, at, size)) = CACHE.lock().unwrap().clone()
        && p == path
        && at.elapsed() < Duration::from_secs(60)
    {
        return size;
    }
    let p = path.clone();
    let size = tokio::task::spawn_blocking(move || {
        walkdir::WalkDir::new(&p)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter_map(|e| e.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .sum()
    })
    .await
    .unwrap_or(0);
    *CACHE.lock().unwrap() = Some((path, Instant::now(), size));
    size
}

/// Size of a file plus its SQLite WAL/SHM companions.
pub fn sqlite_size(db: &Path) -> u64 {
    ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| std::fs::metadata(format!("{}{suffix}", db.display())).ok())
        .map(|m| m.len())
        .sum()
}
