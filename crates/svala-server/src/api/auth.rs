//! Sign-in: first-run setup, the profile picker, sessions, admin elevation, and the current user.

use axum::Json;
use axum::extract::{FromRequestParts, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::error::{ApiError, ApiResult, ErrorCode, Problem};
use super::library::ListQuery;
use super::users::{AvatarColor, LockKind, User, user_response};
use super::{AppState, ProfilePage};
use crate::accounts::{self, SessionRow, UserRow};
use crate::db::Access;

pub const COOKIE: &str = "svala_session";

// ---- Extractors

/// The signed-in user. Rejects with 401 `unauthorized` without a valid session.
pub struct CurrentUser {
    pub user: UserRow,
    pub session: SessionRow,
}

impl CurrentUser {
    pub fn access(&self) -> Access {
        self.user.access()
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    v.strip_prefix("Bearer ").map(|t| t.trim().to_owned())
}

fn cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|kv| {
            kv.trim()
                .strip_prefix(&format!("{COOKIE}="))
                .map(str::to_owned)
        })
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, s: &AppState) -> Result<Self, ApiError> {
        let token = bearer(&parts.headers)
            .or_else(|| cookie(&parts.headers))
            .ok_or_else(|| ApiError::new(ErrorCode::Unauthorized, "Sign in first."))?;
        let (session, user) = accounts::session_by_token(&s.pool, &token)
            .await?
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::Unauthorized,
                    "Your session has expired. Sign in again.",
                )
            })?;
        Ok(CurrentUser { user, session })
    }
}

/// An admin whose session is elevated (password entered within the last 15 minutes).
/// Rejects with 403 `forbidden` for non-admins and 403 `elevation_required` otherwise.
pub struct AdminUser(pub CurrentUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, s: &AppState) -> Result<Self, ApiError> {
        let mut me = CurrentUser::from_request_parts(parts, s).await?;
        if !me.user.is_admin() {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                "Only admins can do this.",
            ));
        }
        if !me.session.is_elevated() {
            return Err(ApiError::new(
                ErrorCode::ElevationRequired,
                "Enter your password to unlock admin actions.",
            ));
        }
        accounts::touch_elevation(&s.pool, &mut me.session).await?;
        Ok(AdminUser(me))
    }
}

// ---- Types

/// A profile as shown in the sign-in picker. Public: contains nothing secret.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub avatar_color: String,
    /// What the picker must ask for to sign in with this profile's lock.
    pub lock: LockKind,
    /// Whether the profile can also sign in with a password (admins), which unlocks admin actions.
    pub has_password: bool,
}

/// A direction on a TV remote's D-pad (or arrow keys / on-screen arrows elsewhere).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// A secret proving the right to use a profile.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Secret {
    /// 4–8 digits.
    Pin(String),
    /// 4–8 D-pad directions.
    Pattern(Vec<Direction>),
    /// Admin password. Signing in with it also unlocks admin actions.
    Password(String),
}

/// Validates a lock secret and returns the normalized string that gets hashed.
pub fn normalize_lock(secret: &Secret) -> ApiResult<String> {
    match secret {
        Secret::Pin(p) => {
            if !(4..=8).contains(&p.len()) || !p.chars().all(|c| c.is_ascii_digit()) {
                return Err(ApiError::bad_request("A PIN is 4–8 digits."));
            }
            Ok(format!("pin:{p}"))
        }
        Secret::Pattern(dirs) => {
            if !(4..=8).contains(&dirs.len()) {
                return Err(ApiError::bad_request("A pattern is 4–8 directions."));
            }
            let s: String = dirs
                .iter()
                .map(|d| match d {
                    Direction::Up => 'U',
                    Direction::Down => 'D',
                    Direction::Left => 'L',
                    Direction::Right => 'R',
                })
                .collect();
            Ok(format!("pattern:{s}"))
        }
        Secret::Password(_) => Err(ApiError::bad_request(
            "Use pin or pattern for a profile lock.",
        )),
    }
}

pub fn validate_password(p: &str) -> ApiResult<()> {
    if p.chars().count() < 8 || p.len() > 256 {
        return Err(ApiError::bad_request("Passwords are 8–256 characters."));
    }
    Ok(())
}

/// A signed-in session.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Session {
    /// Bearer token for the `Authorization` header. Shown only once; store it securely.
    /// Browsers also receive it as an HTTP-only cookie.
    pub token: String,
    pub user: User,
    /// RFC 3339 timestamp. Extended automatically while the session is used.
    pub expires_at: String,
    /// Admin actions are unlocked until this RFC 3339 timestamp (null if not unlocked).
    pub elevated_until: Option<String>,
}

/// Sign in with a profile.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignInRequest {
    pub user_id: i64,
    /// Required unless the profile's lock is `none` (and you're not signing in with a password).
    pub secret: Option<Secret>,
    /// Shown in session lists, e.g. "Living room TV".
    pub device_name: Option<String>,
    /// Only with a password: keep admin actions unlocked on this device for 30 days (or until
    /// sign-out) instead of until 15 minutes of not using them. Default false.
    #[serde(default)]
    pub remember_unlock: bool,
}

/// Create the first admin on a fresh server.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupRequest {
    pub name: String,
    /// 8–256 characters.
    pub password: String,
    pub avatar_color: Option<AvatarColor>,
    pub device_name: Option<String>,
}

/// Unlock admin actions for the current session.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ElevateRequest {
    pub password: String,
    /// Keep admin actions unlocked on this device for 30 days (or until sign-out) instead of
    /// until 15 minutes of not using them. Default false: shared devices like TVs shouldn't.
    #[serde(default)]
    pub remember_unlock: bool,
}

/// The client description for a request, from its User-Agent.
fn client(headers: &HeaderMap) -> Option<String> {
    accounts::describe_user_agent(headers.get(header::USER_AGENT)?.to_str().ok()?)
}

/// A device name as given, trimmed and capped; blank means none.
pub fn device_name(name: Option<&str>) -> Option<&str> {
    let n = name?.trim();
    if n.is_empty() {
        return None;
    }
    Some(match n.char_indices().nth(MAX_DEVICE_NAME) {
        Some((i, _)) => &n[..i],
        None => n,
    })
}

pub const MAX_DEVICE_NAME: usize = 60;

pub fn rfc3339(unix: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(unix)
        .ok()
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_default()
}

async fn session_response(
    s: &AppState,
    token: String,
    session: &SessionRow,
    user: &UserRow,
) -> ApiResult<Response> {
    let body = Session {
        token: token.clone(),
        user: user_response(&s.pool, user).await?,
        expires_at: rfc3339(session.expires_at),
        elevated_until: session.elevated_until.map(rfc3339),
    };
    let cookie = format!(
        "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}",
        accounts::SESSION_TTL_SECS
    );
    let mut resp = (StatusCode::CREATED, Json(body)).into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(anyhow::Error::from)?,
    );
    Ok(resp)
}

// ---- Handlers

/// Profiles for the sign-in picker.
#[utoipa::path(
    get, path = "/api/v1/auth/profiles", tag = "auth", operation_id = "listProfiles",
    params(ListQuery),
    responses(
        (status = 200, body = ProfilePage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_profiles(
    State(s): State<AppState>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<ProfilePage>> {
    let p = q.params()?;
    let users = accounts::list_users(&s.pool).await?;
    let total = users.len() as i64;
    let items = users
        .into_iter()
        .skip(p.offset as usize)
        .take(p.limit as usize)
        .map(|u| Profile {
            id: u.id,
            lock: LockKind::from_db(&u.lock_kind),
            has_password: u.password_hash.is_some(),
            name: u.name,
            avatar_color: u.avatar_color,
        })
        .collect();
    Ok(Json(ProfilePage { items, total }))
}

/// Sign in.
///
/// Profiles with a `pin` or `pattern` lock need that secret; profiles with lock `none` need no
/// secret. Admins may instead sign in with their password, which also unlocks admin actions.
/// After 5 wrong attempts the profile is locked for a minute (429 `too_many_attempts`).
#[utoipa::path(
    post, path = "/api/v1/auth/sessions", tag = "auth", operation_id = "signIn",
    request_body = SignInRequest,
    responses(
        (status = 201, body = Session, description = "Signed in. Also sets the session cookie."),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "Wrong secret (`invalid_credentials`)", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Too many wrong attempts (`too_many_attempts`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn sign_in(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SignInRequest>,
) -> ApiResult<Response> {
    let invalid = || {
        ApiError::new(
            ErrorCode::InvalidCredentials,
            "That didn't match. Try again.",
        )
    };
    let user = accounts::user(&s.pool, req.user_id)
        .await?
        .ok_or_else(invalid)?;
    if let Err(wait) = s.login_guard.check(user.id) {
        return Err(ApiError::new(
            ErrorCode::TooManyAttempts,
            format!("Too many wrong attempts. Try again in {wait} seconds."),
        ));
    }
    let (ok, elevated) = match &req.secret {
        None => (user.lock_kind == "none", false),
        Some(Secret::Password(p)) => (
            user.password_hash
                .as_deref()
                .is_some_and(|h| accounts::verify_secret(p, h)),
            true,
        ),
        Some(secret) => {
            let normalized = normalize_lock(secret)?;
            let matches_kind = normalized.starts_with(&format!("{}:", user.lock_kind));
            (
                matches_kind
                    && user
                        .lock_hash
                        .as_deref()
                        .is_some_and(|h| accounts::verify_secret(&normalized, h)),
                false,
            )
        }
    };
    if !ok {
        s.login_guard.failed(user.id);
        return Err(invalid());
    }
    s.login_guard.succeeded(user.id);
    let unlock = match (elevated, req.remember_unlock) {
        (false, true) => {
            return Err(ApiError::bad_request(
                "remember_unlock needs a password sign-in.",
            ));
        }
        (false, false) => accounts::Unlock::No,
        (true, false) => accounts::Unlock::Idle,
        (true, true) => accounts::Unlock::Remembered,
    };
    let (token, session) = accounts::create_session(
        &s.pool,
        user.id,
        device_name(req.device_name.as_deref()),
        client(&headers).as_deref(),
        unlock,
    )
    .await?;
    tracing::info!(user = user.id, elevated, "signed in");
    session_response(&s, token, &session, &user).await
}

/// Sign out (ends the current session and clears the cookie).
#[utoipa::path(
    delete, path = "/api/v1/auth/sessions/current", tag = "auth", operation_id = "signOut",
    security(("bearer" = []), ("cookie" = [])),
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn sign_out(State(s): State<AppState>, me: CurrentUser) -> ApiResult<Response> {
    accounts::delete_session(&s.pool, me.session.id).await?;
    let mut resp = StatusCode::NO_CONTENT.into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static("svala_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0"),
    );
    Ok(resp)
}

/// Unlock admin actions for 15 minutes by entering the admin password.
#[utoipa::path(
    post, path = "/api/v1/auth/sessions/current/elevate", tag = "auth", operation_id = "elevateSession",
    security(("bearer" = []), ("cookie" = [])),
    request_body = ElevateRequest,
    responses(
        (status = 200, body = Me, description = "Admin actions unlocked"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin", body = Problem, content_type = "application/problem+json"),
        (status = 429, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn elevate(
    State(s): State<AppState>,
    me: CurrentUser,
    Json(req): Json<ElevateRequest>,
) -> ApiResult<Json<Me>> {
    if !me.user.is_admin() {
        return Err(ApiError::new(
            ErrorCode::Forbidden,
            "Only admins can unlock admin actions.",
        ));
    }
    if let Err(wait) = s.login_guard.check(me.user.id) {
        return Err(ApiError::new(
            ErrorCode::TooManyAttempts,
            format!("Too many wrong attempts. Try again in {wait} seconds."),
        ));
    }
    let ok = me
        .user
        .password_hash
        .as_deref()
        .is_some_and(|h| accounts::verify_secret(&req.password, h));
    if !ok {
        s.login_guard.failed(me.user.id);
        return Err(ApiError::new(
            ErrorCode::InvalidCredentials,
            "Wrong password.",
        ));
    }
    s.login_guard.succeeded(me.user.id);
    let unlock = if req.remember_unlock {
        accounts::Unlock::Remembered
    } else {
        accounts::Unlock::Idle
    };
    let until = accounts::elevate_session(&s.pool, me.session.id, unlock).await?;
    Ok(Json(Me {
        user: user_response(&s.pool, &me.user).await?,
        elevated_until: until.map(rfc3339),
        unlock_remembered: req.remember_unlock,
    }))
}

/// The signed-in user and session state.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Me {
    pub user: User,
    /// Admin actions are unlocked until this RFC 3339 timestamp (null if not unlocked). Unless
    /// remembered, this moves forward while admin actions are used (15-minute idle timeout).
    pub elevated_until: Option<String>,
    /// Admin actions were unlocked with "remember on this device".
    pub unlock_remembered: bool,
}

/// Who am I?
#[utoipa::path(
    get, path = "/api/v1/me", tag = "auth", operation_id = "getMe",
    security(("bearer" = []), ("cookie" = [])),
    responses(
        (status = 200, body = Me),
        (status = 401, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_me(State(s): State<AppState>, me: CurrentUser) -> ApiResult<Json<Me>> {
    Ok(Json(Me {
        user: user_response(&s.pool, &me.user).await?,
        elevated_until: me
            .session
            .is_elevated()
            .then(|| rfc3339(me.session.elevated_until.unwrap_or(0))),
        unlock_remembered: me.session.is_elevated()
            && me.session.elevated_until.unwrap_or(0) > accounts::now() + accounts::ELEVATION_SECS,
    }))
}

/// First-run setup: create the first admin and sign in. Only allowed while no users exist.
#[utoipa::path(
    post, path = "/api/v1/setup", tag = "auth", operation_id = "setup",
    request_body = SetupRequest,
    responses(
        (status = 201, body = Session, description = "Admin created and signed in (admin actions unlocked)."),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Setup has already been done", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn setup(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<SetupRequest>,
) -> ApiResult<Response> {
    if accounts::user_count(&s.pool).await? > 0 {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            "Setup has already been done.",
        ));
    }
    let name = super::users::validate_name(&req.name)?;
    validate_password(&req.password)?;
    let color = req
        .avatar_color
        .map(|c| c.0)
        .unwrap_or_else(|| super::users::default_color(0));
    let id = accounts::create_user(
        &s.pool,
        accounts::NewUser {
            name: &name,
            role: "admin",
            avatar_color: &color,
            lock_kind: "none",
            lock_hash: None,
            password_hash: Some(accounts::hash_secret(&req.password)?),
            all_libraries: true,
            library_ids: &[],
        },
    )
    .await?;
    let user = accounts::user(&s.pool, id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("user vanished"))?;
    let (token, session) = accounts::create_session(
        &s.pool,
        id,
        device_name(req.device_name.as_deref()),
        client(&headers).as_deref(),
        accounts::Unlock::Idle,
    )
    .await?;
    tracing::info!(user = id, "first admin created");
    session_response(&s, token, &session, &user).await
}
