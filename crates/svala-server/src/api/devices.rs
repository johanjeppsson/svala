//! Signed-in devices (sessions): see where you're signed in, rename a device, sign one out.
//! Admins can do the same for any profile.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::auth::{AdminUser, CurrentUser, MAX_DEVICE_NAME, device_name, rfc3339};
use super::error::{ApiError, ApiResult, Problem};
use super::watch::PageQuery;
use super::{AppState, DevicePage};
use crate::accounts::{self, SessionRow};

/// A device (sign-in session).
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Device {
    pub id: i64,
    /// Given at sign-in or set later, e.g. "Living room TV".
    pub device_name: Option<String>,
    /// What signed in, from its User-Agent, e.g. "Firefox on Linux".
    pub client: Option<String>,
    pub signed_in_at: String,
    /// Last used (updated at most every 10 minutes).
    pub last_seen_at: String,
    /// Signed out automatically if unused until then.
    pub expires_at: String,
    /// The device making this request.
    pub current: bool,
    /// Admin actions are unlocked on this device.
    pub admin_unlocked: bool,
    /// What it's playing right now, if anything.
    pub now_playing: Option<String>,
}

fn device(s: &AppState, row: &SessionRow, current_session: i64) -> Device {
    let now_playing = s
        .activity
        .list()
        .into_iter()
        .find(|p| p.session_id == row.id && p.is_playing())
        .map(|p| match p.series_title {
            Some(series) => format!("{series}: {}", p.title),
            None => p.title,
        });
    Device {
        id: row.id,
        device_name: row.device_name.clone(),
        client: row.client.clone(),
        signed_in_at: rfc3339(row.created_at),
        last_seen_at: rfc3339(row.last_seen_at),
        expires_at: rfc3339(row.expires_at),
        current: row.id == current_session,
        admin_unlocked: row.is_elevated(),
        now_playing,
    }
}

async fn page(s: &AppState, user_id: i64, current: i64, q: &PageQuery) -> ApiResult<DevicePage> {
    let p = q.params()?;
    let rows = accounts::user_sessions(&s.pool, user_id).await?;
    Ok(DevicePage {
        total: rows.len() as i64,
        items: rows
            .iter()
            .skip(p.offset as usize)
            .take(p.limit as usize)
            .map(|r| device(s, r, current))
            .collect(),
    })
}

async fn load(s: &AppState, user_id: i64, id: i64) -> ApiResult<SessionRow> {
    accounts::user_session(&s.pool, user_id, id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Device {id} isn't signed in.")))
}

/// Your signed-in devices, most recently used first.
#[utoipa::path(
    get, path = "/api/v1/me/devices", tag = "auth", operation_id = "listMyDevices",
    security(("bearer" = []), ("cookie" = [])),
    params(PageQuery),
    responses(
        (status = 200, body = DevicePage),
        (status = 401, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_my_devices(
    State(s): State<AppState>,
    me: CurrentUser,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<DevicePage>> {
    Ok(Json(page(&s, me.user.id, me.session.id, &q).await?))
}

/// Rename a device.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateDeviceRequest {
    /// Up to 60 characters; empty or null removes the name.
    pub device_name: Option<String>,
}

/// Rename one of your devices.
#[utoipa::path(
    patch, path = "/api/v1/me/devices/{id}", tag = "auth", operation_id = "updateMyDevice",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Device id")),
    request_body = UpdateDeviceRequest,
    responses(
        (status = 200, body = Device),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn update_my_device(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
    Json(req): Json<UpdateDeviceRequest>,
) -> ApiResult<Json<Device>> {
    if req
        .device_name
        .as_deref()
        .is_some_and(|n| n.trim().chars().count() > MAX_DEVICE_NAME)
    {
        return Err(ApiError::bad_request(format!(
            "device_name can be at most {MAX_DEVICE_NAME} characters."
        )));
    }
    load(&s, me.user.id, id).await?;
    accounts::rename_session(&s.pool, id, device_name(req.device_name.as_deref())).await?;
    Ok(Json(device(
        &s,
        &load(&s, me.user.id, id).await?,
        me.session.id,
    )))
}

/// Sign out one of your devices. Signing out the current device is the same as `signOut`, except
/// that the session cookie isn't cleared.
#[utoipa::path(
    delete, path = "/api/v1/me/devices/{id}", tag = "auth", operation_id = "deleteMyDevice",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Device id")),
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn delete_my_device(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    load(&s, me.user.id, id).await?;
    accounts::delete_session(&s.pool, id).await?;
    tracing::info!(user = me.user.id, session = id, "device signed out");
    Ok(StatusCode::NO_CONTENT)
}

async fn existing_user(s: &AppState, id: i64) -> ApiResult<()> {
    accounts::user(&s.pool, id)
        .await?
        .map(|_| ())
        .ok_or_else(|| ApiError::not_found(format!("User {id} does not exist.")))
}

/// A user's signed-in devices, most recently used first.
#[utoipa::path(
    get, path = "/api/v1/users/{id}/devices", tag = "users", operation_id = "listUserDevices",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "User id"), PageQuery),
    responses(
        (status = 200, body = DevicePage),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_user_devices(
    State(s): State<AppState>,
    admin: AdminUser,
    Path(id): Path<i64>,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<DevicePage>> {
    existing_user(&s, id).await?;
    Ok(Json(page(&s, id, admin.0.session.id, &q).await?))
}

/// Sign out one of a user's devices.
#[utoipa::path(
    delete, path = "/api/v1/users/{id}/devices/{device_id}", tag = "users", operation_id = "deleteUserDevice",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "User id"), ("device_id" = i64, Path, description = "Device id")),
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn delete_user_device(
    State(s): State<AppState>,
    admin: AdminUser,
    Path((id, device_id)): Path<(i64, i64)>,
) -> ApiResult<StatusCode> {
    existing_user(&s, id).await?;
    load(&s, id, device_id).await?;
    accounts::delete_session(&s.pool, device_id).await?;
    tracing::info!(
        by = admin.0.user.id,
        user = id,
        session = device_id,
        "device signed out by an admin"
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Sign a user out on all their devices. Your own current device stays signed in.
#[utoipa::path(
    delete, path = "/api/v1/users/{id}/devices", tag = "users", operation_id = "deleteUserDevices",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "User id")),
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "Not an admin, or admin actions not unlocked (`elevation_required`)", body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn delete_user_devices(
    State(s): State<AppState>,
    admin: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    existing_user(&s, id).await?;
    accounts::delete_other_sessions(&s.pool, id, Some(admin.0.session.id)).await?;
    tracing::info!(
        by = admin.0.user.id,
        user = id,
        "signed out everywhere by an admin"
    );
    Ok(StatusCode::NO_CONTENT)
}
