//! Users, sessions and secrets (profile locks and admin passwords).

use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::{Result, anyhow};
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, SqlitePool};

use crate::db::Access;

/// Sessions last this long after their last use.
pub const SESSION_TTL_SECS: i64 = 90 * 24 * 3600;
/// Admin actions stay unlocked this long after entering the password.
pub const ELEVATION_SECS: i64 = 15 * 60;
/// How long admin actions stay unlocked when the user asks to remember it on a device.
pub const REMEMBERED_ELEVATION_SECS: i64 = 30 * 24 * 3600;

/// Whether (and for how long) a session's admin actions are unlocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlock {
    No,
    /// 15 minutes, extended while admin actions are being used.
    Idle,
    /// 30 days on this session (device), or until sign-out.
    Remembered,
}

impl Unlock {
    fn until(self, t: i64) -> Option<i64> {
        match self {
            Unlock::No => None,
            Unlock::Idle => Some(t + ELEVATION_SECS),
            Unlock::Remembered => Some(t + REMEMBERED_ELEVATION_SECS),
        }
    }
}
/// Consecutive wrong attempts before a profile is temporarily locked.
pub const MAX_FAILED_ATTEMPTS: u32 = 5;
pub const LOCKOUT_SECS: i64 = 60;

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Argon2id hash in PHC string format.
pub fn hash_secret(secret: &str) -> Result<String> {
    Ok(Argon2::default()
        .hash_password(secret.as_bytes())
        .map_err(|e| anyhow!("hashing failed: {e}"))?
        .to_string())
}

pub fn verify_secret(secret: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| {
        Argon2::default()
            .verify_password(secret.as_bytes(), &h)
            .is_ok()
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Session tokens are 256 random bits; only their SHA-256 is stored.
pub fn token_hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

fn new_token() -> String {
    hex(&rand::random::<[u8; 32]>())
}

#[derive(Debug, Clone, FromRow)]
pub struct UserRow {
    pub id: i64,
    pub name: String,
    pub role: String,
    pub avatar_color: String,
    pub lock_kind: String,
    pub lock_hash: Option<String>,
    pub password_hash: Option<String>,
    pub all_libraries: bool,
    /// Sees only titles rated for this age or younger.
    pub max_age: Option<i64>,
    /// With an age limit: also titles without an age rating.
    pub show_unrated: bool,
    /// When an episode ends, play the next one after a countdown.
    pub autoplay_next: bool,
    pub created_at: i64,
}

impl UserRow {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }
    pub fn access(&self) -> Access {
        Access {
            user_id: self.id,
            all: self.all_libraries && self.max_age.is_none(),
        }
    }
}

macro_rules! user_select {
    ($rest:literal) => {
        concat!(
            "SELECT id, name, role, avatar_color, lock_kind, lock_hash, password_hash, all_libraries, max_age, show_unrated, autoplay_next, created_at FROM users ",
            $rest
        )
    };
}

pub async fn user_count(pool: &SqlitePool) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await?)
}

pub async fn admin_count(pool: &SqlitePool) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin'")
            .fetch_one(pool)
            .await?,
    )
}

pub async fn list_users(pool: &SqlitePool) -> Result<Vec<UserRow>> {
    Ok(sqlx::query_as(user_select!("ORDER BY name COLLATE NOCASE"))
        .fetch_all(pool)
        .await?)
}

pub async fn user(pool: &SqlitePool, id: i64) -> Result<Option<UserRow>> {
    Ok(sqlx::query_as(user_select!("WHERE id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await?)
}

pub async fn name_taken(pool: &SqlitePool, name: &str, except: Option<i64>) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE name = ? AND id IS NOT ?)")
            .bind(name)
            .bind(except)
            .fetch_one(pool)
            .await?,
    )
}

pub async fn user_library_ids(pool: &SqlitePool, user_id: i64) -> Result<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT library_id FROM user_libraries WHERE user_id = ? ORDER BY library_id",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?)
}

pub struct NewUser<'a> {
    pub name: &'a str,
    pub role: &'a str,
    pub avatar_color: &'a str,
    pub lock_kind: &'a str,
    pub lock_hash: Option<String>,
    pub password_hash: Option<String>,
    pub all_libraries: bool,
    pub library_ids: &'a [i64],
}

pub async fn create_user(pool: &SqlitePool, u: NewUser<'_>) -> Result<i64> {
    let mut tx = pool.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (name, role, avatar_color, lock_kind, lock_hash, password_hash, all_libraries, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(u.name)
    .bind(u.role)
    .bind(u.avatar_color)
    .bind(u.lock_kind)
    .bind(u.lock_hash)
    .bind(u.password_hash)
    .bind(u.all_libraries)
    .bind(now())
    .fetch_one(&mut *tx)
    .await?;
    for lib in u.library_ids {
        sqlx::query("INSERT INTO user_libraries (user_id, library_id) VALUES (?, ?)")
            .bind(id)
            .bind(lib)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(id)
}

pub async fn update_user_fields(
    pool: &SqlitePool,
    id: i64,
    name: Option<&str>,
    role: Option<&str>,
    avatar_color: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE users SET name = COALESCE(?, name), role = COALESCE(?, role), avatar_color = COALESCE(?, avatar_color)
         WHERE id = ?",
    )
    .bind(name)
    .bind(role)
    .bind(avatar_color)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_age_limit(
    pool: &SqlitePool,
    id: i64,
    max_age: Option<i64>,
    show_unrated: bool,
) -> Result<()> {
    sqlx::query("UPDATE users SET max_age = ?, show_unrated = ? WHERE id = ?")
        .bind(max_age)
        .bind(show_unrated)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_autoplay_next(pool: &SqlitePool, id: i64, on: bool) -> Result<()> {
    sqlx::query("UPDATE users SET autoplay_next = ? WHERE id = ?")
        .bind(on)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_library_access(
    pool: &SqlitePool,
    id: i64,
    all: bool,
    library_ids: &[i64],
) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE users SET all_libraries = ? WHERE id = ?")
        .bind(all)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM user_libraries WHERE user_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for lib in library_ids {
        sqlx::query("INSERT INTO user_libraries (user_id, library_id) VALUES (?, ?)")
            .bind(id)
            .bind(lib)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn set_lock(pool: &SqlitePool, id: i64, kind: &str, hash: Option<String>) -> Result<()> {
    sqlx::query("UPDATE users SET lock_kind = ?, lock_hash = ? WHERE id = ?")
        .bind(kind)
        .bind(hash)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_password(pool: &SqlitePool, id: i64, hash: Option<String>) -> Result<()> {
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete_user(pool: &SqlitePool, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn library_ids_exist(pool: &SqlitePool, ids: &[i64]) -> Result<bool> {
    for id in ids {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM libraries WHERE id = ?)")
            .bind(id)
            .fetch_one(pool)
            .await?;
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---- Sessions

#[derive(Debug, Clone, FromRow)]
pub struct SessionRow {
    pub id: i64,
    pub user_id: i64,
    pub device_name: Option<String>,
    /// e.g. "Firefox on Linux", from the User-Agent at sign-in.
    pub client: Option<String>,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
    pub elevated_until: Option<i64>,
}

impl SessionRow {
    pub fn is_elevated(&self) -> bool {
        self.elevated_until.is_some_and(|t| t > now())
    }
}

/// Creates a session and returns the bearer token (shown to the client once) with the row.
pub async fn create_session(
    pool: &SqlitePool,
    user_id: i64,
    device_name: Option<&str>,
    client: Option<&str>,
    unlock: Unlock,
) -> Result<(String, SessionRow)> {
    let token = new_token();
    let t = now();
    let row = sqlx::query_as(
        "INSERT INTO sessions (user_id, token_hash, device_name, client, created_at, last_seen_at, expires_at, elevated_until)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         RETURNING id, user_id, device_name, client, created_at, last_seen_at, expires_at, elevated_until",
    )
    .bind(user_id)
    .bind(token_hash(&token))
    .bind(device_name)
    .bind(client)
    .bind(t)
    .bind(t)
    .bind(t + SESSION_TTL_SECS)
    .bind(unlock.until(t))
    .fetch_one(pool)
    .await?;
    Ok((token, row))
}

/// The live session for a token, with its user. Extends the session's lifetime (at most every
/// ten minutes, to avoid a write per request).
pub async fn session_by_token(
    pool: &SqlitePool,
    token: &str,
) -> Result<Option<(SessionRow, UserRow)>> {
    let t = now();
    let Some(mut session): Option<SessionRow> = sqlx::query_as(
        "SELECT id, user_id, device_name, client, created_at, last_seen_at, expires_at, elevated_until
         FROM sessions WHERE token_hash = ? AND expires_at > ?",
    )
    .bind(token_hash(token))
    .bind(t)
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };
    let Some(user) = user(pool, session.user_id).await? else {
        return Ok(None);
    };
    if t - session.last_seen_at > 600 {
        session.last_seen_at = t;
        session.expires_at = t + SESSION_TTL_SECS;
        sqlx::query("UPDATE sessions SET last_seen_at = ?, expires_at = ? WHERE id = ?")
            .bind(t)
            .bind(session.expires_at)
            .bind(session.id)
            .execute(pool)
            .await?;
    }
    Ok(Some((session, user)))
}

pub async fn elevate_session(
    pool: &SqlitePool,
    session_id: i64,
    unlock: Unlock,
) -> Result<Option<i64>> {
    let until = unlock.until(now());
    sqlx::query("UPDATE sessions SET elevated_until = ? WHERE id = ?")
        .bind(until)
        .bind(session_id)
        .execute(pool)
        .await?;
    Ok(until)
}

/// Sliding idle timeout: using admin actions keeps them unlocked for another 15 minutes. Longer
/// (remembered) unlocks are left alone. Writes at most once a minute.
pub async fn touch_elevation(pool: &SqlitePool, session: &mut SessionRow) -> Result<()> {
    let t = now();
    if let Some(until) = session.elevated_until
        && until > t
        && until < t + ELEVATION_SECS - 60
    {
        session.elevated_until = Some(t + ELEVATION_SECS);
        sqlx::query("UPDATE sessions SET elevated_until = ? WHERE id = ?")
            .bind(session.elevated_until)
            .bind(session.id)
            .execute(pool)
            .await?;
    }
    Ok(())
}

pub async fn delete_session(pool: &SqlitePool, session_id: i64) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE id = ?")
        .bind(session_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// A user's live sessions, most recently used first. Also clears out their expired ones.
pub async fn user_sessions(pool: &SqlitePool, user_id: i64) -> Result<Vec<SessionRow>> {
    let t = now();
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND expires_at <= ?")
        .bind(user_id)
        .bind(t)
        .execute(pool)
        .await?;
    Ok(sqlx::query_as(
        "SELECT id, user_id, device_name, client, created_at, last_seen_at, expires_at, elevated_until
         FROM sessions WHERE user_id = ? ORDER BY last_seen_at DESC, id DESC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?)
}

/// One of a user's live sessions.
pub async fn user_session(pool: &SqlitePool, user_id: i64, id: i64) -> Result<Option<SessionRow>> {
    Ok(sqlx::query_as(
        "SELECT id, user_id, device_name, client, created_at, last_seen_at, expires_at, elevated_until
         FROM sessions WHERE user_id = ? AND id = ? AND expires_at > ?",
    )
    .bind(user_id)
    .bind(id)
    .bind(now())
    .fetch_optional(pool)
    .await?)
}

pub async fn rename_session(pool: &SqlitePool, id: i64, device_name: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE sessions SET device_name = ? WHERE id = ?")
        .bind(device_name)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// A short description of a client from its User-Agent, e.g. "Firefox on Linux". None if it says
/// nothing recognisable.
pub fn describe_user_agent(ua: &str) -> Option<String> {
    let has = |s: &str| ua.contains(s);
    let app = if has("Svala") {
        Some("Svala app")
    } else if has("Edg/") {
        Some("Edge")
    } else if has("OPR/") {
        Some("Opera")
    } else if has("Firefox/") {
        Some("Firefox")
    } else if has("Chrome/") || has("CriOS/") {
        Some("Chrome")
    } else if has("Safari/") {
        Some("Safari")
    } else {
        None
    };
    let os = if has("Android") {
        Some(if has(" TV") || has("AFT") || has("BRAVIA") {
            "Android TV"
        } else {
            "Android"
        })
    } else if has("iPhone") || has("iPad") {
        Some("iOS")
    } else if has("Windows") {
        Some("Windows")
    } else if has("Mac OS X") || has("Macintosh") {
        Some("macOS")
    } else if has("CrOS") {
        Some("ChromeOS")
    } else if has("Linux") {
        Some("Linux")
    } else {
        None
    };
    match (app, os) {
        (Some(a), Some(o)) => Some(format!("{a} on {o}")),
        (Some(a), None) => Some(a.to_owned()),
        (None, Some(o)) => Some(o.to_owned()),
        (None, None) => None,
    }
}

/// Sign out everywhere else (e.g. after a lock or password change).
pub async fn delete_other_sessions(
    pool: &SqlitePool,
    user_id: i64,
    keep: Option<i64>,
) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND id IS NOT ?")
        .bind(user_id)
        .bind(keep)
        .execute(pool)
        .await?;
    Ok(())
}

// ---- Brute-force protection

/// Tracks consecutive failed sign-in attempts per profile (in memory; resets on restart).
#[derive(Default)]
pub struct LoginGuard(Mutex<HashMap<i64, (u32, i64)>>);

impl LoginGuard {
    /// `Err(seconds)` while the profile is locked out.
    pub fn check(&self, user_id: i64) -> std::result::Result<(), i64> {
        let map = self.0.lock().unwrap();
        match map.get(&user_id) {
            Some((_, until)) if *until > now() => Err(until - now()),
            _ => Ok(()),
        }
    }

    pub fn failed(&self, user_id: i64) {
        let mut map = self.0.lock().unwrap();
        let entry = map.entry(user_id).or_insert((0, 0));
        entry.0 += 1;
        if entry.0 >= MAX_FAILED_ATTEMPTS {
            entry.1 = now() + LOCKOUT_SECS;
        }
    }

    pub fn succeeded(&self, user_id: i64) {
        self.0.lock().unwrap().remove(&user_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_verify() {
        let h = hash_secret("pattern:UUDDLR").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_secret("pattern:UUDDLR", &h));
        assert!(!verify_secret("pattern:UUDDRL", &h));
        assert!(!verify_secret("x", "not a hash"));
    }

    #[test]
    fn tokens_are_random_and_hashed() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert_eq!(token_hash(&a).len(), 64);
        assert_ne!(token_hash(&a), a);
    }

    #[test]
    fn lockout_after_repeated_failures() {
        let g = LoginGuard::default();
        for _ in 0..MAX_FAILED_ATTEMPTS - 1 {
            g.failed(1);
            assert!(g.check(1).is_ok());
        }
        g.failed(1);
        assert!(g.check(1).is_err());
        assert!(g.check(2).is_ok());
        g.succeeded(1);
        assert!(g.check(1).is_ok());
    }
}

#[cfg(test)]
mod ua_tests {
    use super::describe_user_agent as d;

    #[test]
    fn user_agents_are_described() {
        let cases = [
            (
                "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
                "Firefox on Linux",
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
                "Chrome on Windows",
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Edg/140.0.0.0",
                "Edge on Windows",
            ),
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15",
                "Safari on macOS",
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
                "Safari on iOS",
            ),
            (
                "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
                "Chrome on Android",
            ),
            (
                "Mozilla/5.0 (Linux; Android 12; BRAVIA 4K UR3) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                "Chrome on Android TV",
            ),
        ];
        for (ua, want) in cases {
            assert_eq!(d(ua).as_deref(), Some(want), "{ua}");
        }
        assert_eq!(d("curl/8.5.0"), None);
    }
}
