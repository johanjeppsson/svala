//! User (profile) management and libraries.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;

use super::auth::{AdminUser, CurrentUser, Secret, normalize_lock, rfc3339, validate_password};
use super::error::{ApiError, ApiResult, ErrorCode, Problem};
use super::library::ListQuery;
use super::{AppState, UserPage};
use crate::accounts::{self, UserRow};

/// Role of a user.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Can manage the server (after unlocking admin actions with the password).
    Admin,
    Member,
}

impl Role {
    fn db(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Member => "member",
        }
    }
}

/// How a profile is protected in the sign-in picker.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LockKind {
    /// No secret needed (e.g. kids' profiles).
    None,
    /// 4–8 digits.
    Pin,
    /// 4–8 D-pad directions.
    Pattern,
}

impl LockKind {
    pub fn from_db(s: &str) -> Self {
        match s {
            "pin" => LockKind::Pin,
            "pattern" => LockKind::Pattern,
            _ => LockKind::None,
        }
    }
}

/// Avatar background color as `#rrggbb`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[schema(value_type = String, example = "#6aa8ff")]
#[serde(try_from = "String")]
pub struct AvatarColor(pub String);

impl TryFrom<String> for AvatarColor {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        let ok =
            s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit());
        if ok {
            Ok(AvatarColor(s.to_ascii_lowercase()))
        } else {
            Err("avatar_color must be #rrggbb".into())
        }
    }
}

const PALETTE: &[&str] = &[
    "#6aa8ff", "#5fd38d", "#f2b84b", "#ff7a7a", "#b48cff", "#4fd1c5", "#f78fb3", "#a3b1c2",
];

pub fn default_color(n: usize) -> String {
    PALETTE[n % PALETTE.len()].to_owned()
}

/// Which libraries a user can see.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LibraryAccess {
    /// Access to every library, including ones added later.
    pub all: bool,
    /// Libraries the user can see when `all` is false.
    pub library_ids: Vec<i64>,
}

/// Which titles a user sees by age rating.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgeLimit {
    /// Only titles rated for this age or younger (0 = for everyone, e.g. `Btl`); null for no
    /// limit.
    pub max_age: Option<i64>,
    /// With a limit: also show titles without an age rating.
    #[serde(default)]
    pub show_unrated: bool,
}

impl AgeLimit {
    fn check(&self) -> ApiResult<()> {
        match self.max_age {
            Some(a) if !(0..=21).contains(&a) => Err(ApiError::bad_request(
                "max_age is 0–21, or null for no limit.",
            )),
            _ => Ok(()),
        }
    }
}

/// A user (profile).
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub role: Role,
    pub avatar_color: String,
    pub lock: LockKind,
    /// Whether a password is set (required for admins).
    pub has_password: bool,
    pub library_access: LibraryAccess,
    pub age_limit: AgeLimit,
    /// When an episode ends, the apps offer the next one and play it after a short countdown.
    pub autoplay_next: bool,
    /// RFC 3339 timestamp.
    pub created_at: String,
}

pub async fn user_response(pool: &SqlitePool, u: &UserRow) -> ApiResult<User> {
    Ok(User {
        id: u.id,
        name: u.name.clone(),
        role: if u.is_admin() {
            Role::Admin
        } else {
            Role::Member
        },
        avatar_color: u.avatar_color.clone(),
        lock: LockKind::from_db(&u.lock_kind),
        has_password: u.password_hash.is_some(),
        library_access: LibraryAccess {
            all: u.all_libraries,
            library_ids: if u.all_libraries {
                vec![]
            } else {
                accounts::user_library_ids(pool, u.id).await?
            },
        },
        age_limit: AgeLimit {
            max_age: u.max_age,
            show_unrated: u.show_unrated,
        },
        autoplay_next: u.autoplay_next,
        created_at: rfc3339(u.created_at),
    })
}

pub fn validate_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(ApiError::bad_request("Names are 1–40 characters."));
    }
    Ok(name.to_owned())
}

async fn check_libraries(pool: &SqlitePool, access: &LibraryAccess) -> ApiResult<()> {
    if !accounts::library_ids_exist(pool, &access.library_ids).await? {
        return Err(ApiError::bad_request(
            "library_ids contains an unknown library.",
        ));
    }
    Ok(())
}

async fn load_user(pool: &SqlitePool, id: i64) -> ApiResult<UserRow> {
    accounts::user(pool, id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("User {id} does not exist.")))
}

/// Profile lock to set.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum LockRequest {
    /// Remove the lock.
    None,
    /// 4–8 digits.
    Pin(String),
    /// 4–8 D-pad directions.
    Pattern(Vec<super::auth::Direction>),
}

fn lock_parts(lock: &LockRequest) -> ApiResult<(&'static str, Option<String>)> {
    Ok(match lock {
        LockRequest::None => ("none", None),
        LockRequest::Pin(p) => (
            "pin",
            Some(accounts::hash_secret(&normalize_lock(&Secret::Pin(
                p.clone(),
            ))?)?),
        ),
        LockRequest::Pattern(d) => (
            "pattern",
            Some(accounts::hash_secret(&normalize_lock(&Secret::Pattern(
                d.clone(),
            ))?)?),
        ),
    })
}

/// New user.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateUserRequest {
    pub name: String,
    pub role: Role,
    pub avatar_color: Option<AvatarColor>,
    /// Defaults to no lock.
    pub lock: Option<LockRequest>,
    /// Required for admins; not allowed for members.
    pub password: Option<String>,
    /// Defaults to all libraries.
    pub library_access: Option<LibraryAccess>,
    /// Defaults to no limit.
    pub age_limit: Option<AgeLimit>,
    /// Defaults to on.
    pub autoplay_next: Option<bool>,
}

/// Partial user update: only fields present are changed.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateUserRequest {
    pub name: Option<String>,
    pub role: Option<Role>,
    pub avatar_color: Option<AvatarColor>,
    pub library_access: Option<LibraryAccess>,
    pub age_limit: Option<AgeLimit>,
    pub autoplay_next: Option<bool>,
}

/// New admin password.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetPasswordRequest {
    /// 8–256 characters.
    pub password: String,
}

/// List users.
#[utoipa::path(
    get, path = "/api/v1/users", tag = "users", operation_id = "listUsers",
    security(("bearer" = []), ("cookie" = [])),
    params(ListQuery),
    responses(
        (status = 200, body = UserPage),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_users(
    State(s): State<AppState>,
    _admin: AdminUser,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<UserPage>> {
    let p = q.params()?;
    let rows = accounts::list_users(&s.pool).await?;
    let total = rows.len() as i64;
    let mut items = vec![];
    for u in rows.iter().skip(p.offset as usize).take(p.limit as usize) {
        items.push(user_response(&s.pool, u).await?);
    }
    Ok(Json(UserPage { items, total }))
}

/// Create a user.
#[utoipa::path(
    post, path = "/api/v1/users", tag = "users", operation_id = "createUser",
    security(("bearer" = []), ("cookie" = [])),
    request_body = CreateUserRequest,
    responses(
        (status = 201, body = User),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Name already taken", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn create_user(
    State(s): State<AppState>,
    _admin: AdminUser,
    Json(req): Json<CreateUserRequest>,
) -> ApiResult<Response> {
    let name = validate_name(&req.name)?;
    if accounts::name_taken(&s.pool, &name, None).await? {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!("The name '{name}' is already taken."),
        ));
    }
    let password_hash = match (req.role, &req.password) {
        (Role::Admin, Some(p)) => {
            validate_password(p)?;
            Some(accounts::hash_secret(p)?)
        }
        (Role::Admin, None) => return Err(ApiError::bad_request("Admins need a password.")),
        (Role::Member, Some(_)) => {
            return Err(ApiError::bad_request("Only admins have passwords."));
        }
        (Role::Member, None) => None,
    };
    let access = req.library_access.unwrap_or(LibraryAccess {
        all: true,
        library_ids: vec![],
    });
    check_libraries(&s.pool, &access).await?;
    if let Some(l) = &req.age_limit {
        l.check()?;
    }
    let (lock_kind, lock_hash) = lock_parts(req.lock.as_ref().unwrap_or(&LockRequest::None))?;
    let count = accounts::user_count(&s.pool).await? as usize;
    let color = req
        .avatar_color
        .map(|c| c.0)
        .unwrap_or_else(|| default_color(count));
    let id = accounts::create_user(
        &s.pool,
        accounts::NewUser {
            name: &name,
            role: req.role.db(),
            avatar_color: &color,
            lock_kind,
            lock_hash,
            password_hash,
            all_libraries: access.all,
            library_ids: if access.all { &[] } else { &access.library_ids },
        },
    )
    .await?;
    if let Some(l) = req.age_limit {
        accounts::set_age_limit(&s.pool, id, l.max_age, l.show_unrated).await?;
    }
    if let Some(on) = req.autoplay_next {
        accounts::set_autoplay_next(&s.pool, id, on).await?;
    }
    let user = load_user(&s.pool, id).await?;
    Ok((
        StatusCode::CREATED,
        Json(user_response(&s.pool, &user).await?),
    )
        .into_response())
}

/// Get a user.
#[utoipa::path(
    get, path = "/api/v1/users/{id}", tag = "users", operation_id = "getUser",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 200, body = User),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_user(
    State(s): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<User>> {
    Ok(Json(
        user_response(&s.pool, &load_user(&s.pool, id).await?).await?,
    ))
}

/// Update a user's name, role, color, library access or age limit.
#[utoipa::path(
    patch, path = "/api/v1/users/{id}", tag = "users", operation_id = "updateUser",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "User id")),
    request_body = UpdateUserRequest,
    responses(
        (status = 200, body = User),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Name taken, or this would remove the last admin", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn update_user(
    State(s): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
    Json(req): Json<UpdateUserRequest>,
) -> ApiResult<Json<User>> {
    let user = load_user(&s.pool, id).await?;
    let name = req.name.as_deref().map(validate_name).transpose()?;
    if let Some(n) = &name
        && accounts::name_taken(&s.pool, n, Some(id)).await?
    {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            format!("The name '{n}' is already taken."),
        ));
    }
    if req.role == Some(Role::Admin) && !user.is_admin() && user.password_hash.is_none() {
        return Err(ApiError::bad_request(
            "Set a password first (PUT /users/{id}/password) before making this user an admin.",
        ));
    }
    if req.role == Some(Role::Member)
        && user.is_admin()
        && accounts::admin_count(&s.pool).await? <= 1
    {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            "There must be at least one admin.",
        ));
    }
    if let Some(access) = &req.library_access {
        check_libraries(&s.pool, access).await?;
    }
    if let Some(l) = &req.age_limit {
        l.check()?;
    }
    accounts::update_user_fields(
        &s.pool,
        id,
        name.as_deref(),
        req.role.map(Role::db),
        req.avatar_color.as_ref().map(|c| c.0.as_str()),
    )
    .await?;
    if req.role == Some(Role::Member) {
        accounts::set_password(&s.pool, id, None).await?;
    }
    if let Some(access) = &req.library_access {
        let ids: &[i64] = if access.all { &[] } else { &access.library_ids };
        accounts::set_library_access(&s.pool, id, access.all, ids).await?;
    }
    if let Some(l) = req.age_limit {
        accounts::set_age_limit(&s.pool, id, l.max_age, l.show_unrated).await?;
    }
    if let Some(on) = req.autoplay_next {
        accounts::set_autoplay_next(&s.pool, id, on).await?;
    }
    Ok(Json(
        user_response(&s.pool, &load_user(&s.pool, id).await?).await?,
    ))
}

/// Delete a user and all their sessions.
#[utoipa::path(
    delete, path = "/api/v1/users/{id}", tag = "users", operation_id = "deleteUser",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Can't delete the last admin", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn delete_user(
    State(s): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let user = load_user(&s.pool, id).await?;
    if user.is_admin() && accounts::admin_count(&s.pool).await? <= 1 {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            "Can't delete the last admin.",
        ));
    }
    accounts::delete_user(&s.pool, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Set a profile's lock. Users can change their own lock; admins (unlocked) can change anyone's.
/// Signs the user out on their other devices.
#[utoipa::path(
    put, path = "/api/v1/users/{id}/lock", tag = "users", operation_id = "setUserLock",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "User id")),
    request_body = LockRequest,
    responses(
        (status = 200, body = User),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn set_lock(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
    Json(req): Json<LockRequest>,
) -> ApiResult<Json<User>> {
    if me.user.id != id {
        if !me.user.is_admin() {
            return Err(ApiError::new(
                ErrorCode::Forbidden,
                "You can only change your own lock.",
            ));
        }
        if !me.session.is_elevated() {
            return Err(ApiError::new(
                ErrorCode::ElevationRequired,
                "Enter your password to unlock admin actions.",
            ));
        }
    }
    let user = load_user(&s.pool, id).await?;
    let (kind, hash) = lock_parts(&req)?;
    accounts::set_lock(&s.pool, id, kind, hash).await?;
    let keep = (me.user.id == id).then_some(me.session.id);
    accounts::delete_other_sessions(&s.pool, id, keep).await?;
    Ok(Json(
        user_response(&s.pool, &load_user(&s.pool, user.id).await?).await?,
    ))
}

/// Set an admin's password. Signs the user out on their other devices.
#[utoipa::path(
    put, path = "/api/v1/users/{id}/password", tag = "users", operation_id = "setUserPassword",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "User id")),
    request_body = SetPasswordRequest,
    responses(
        (status = 204, description = "Password changed"),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn set_password(
    State(s): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i64>,
    Json(req): Json<SetPasswordRequest>,
) -> ApiResult<StatusCode> {
    load_user(&s.pool, id).await?;
    validate_password(&req.password)?;
    accounts::set_password(&s.pool, id, Some(accounts::hash_secret(&req.password)?)).await?;
    let keep = (me.user.id == id).then_some(me.session.id);
    accounts::delete_other_sessions(&s.pool, id, keep).await?;
    Ok(StatusCode::NO_CONTENT)
}
