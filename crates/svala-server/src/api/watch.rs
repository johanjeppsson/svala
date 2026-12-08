//! The signed-in user's watch state: progress, played flags, continue watching and next up.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};

use super::auth::CurrentUser;
use super::error::{ApiError, ApiResult, Problem};
use super::library::{ListQuery, Series, UserItemData, with_user_data};
use super::{AppState, ItemPage};
use crate::{db, watch};

/// Paging for lists that can't be filtered.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    /// Number of items to skip.
    #[param(minimum = 0, default = 0)]
    pub offset: Option<i64>,
    /// Maximum number of items to return (1–500).
    #[param(minimum = 1, maximum = 500, default = 100)]
    pub limit: Option<i64>,
}

impl PageQuery {
    pub fn params(&self) -> ApiResult<db::ListParams> {
        ListQuery {
            q: None,
            offset: self.offset,
            limit: self.limit,
        }
        .params()
    }
}

/// Playback position report.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressRequest {
    /// Current position from the start of the item (not of the current stream).
    pub position_seconds: f64,
}

async fn visible_item(s: &AppState, me: &CurrentUser, id: i64) -> ApiResult<db::ItemRow> {
    db::item(&s.pool, id, me.access())
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Item {id} does not exist.")))
}

/// Report playback progress.
///
/// Clients call this every ~10 seconds while playing, and on pause and stop. Near the end (90 %)
/// the item is marked played and the resume point resets. Positions in the first 30 seconds (10 %
/// for short items) don't create a resume point.
#[utoipa::path(
    put, path = "/api/v1/me/items/{id}/progress", tag = "watch", operation_id = "reportProgress",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Item id")),
    request_body = ProgressRequest,
    responses(
        (status = 200, body = UserItemData),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn report_progress(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
    Json(req): Json<ProgressRequest>,
) -> ApiResult<Json<UserItemData>> {
    if !req.position_seconds.is_finite() || req.position_seconds < 0.0 {
        return Err(ApiError::bad_request(
            "position_seconds must be a non-negative number.",
        ));
    }
    let row = visible_item(&s, &me, id).await?;
    let duration = row.media().and_then(|m| m.duration);
    s.activity.progress(me.session.id, id, req.position_seconds);
    let st =
        watch::report_progress(&s.pool, me.user.id, &row, req.position_seconds, duration).await?;
    Ok(Json((&st).into()))
}

/// Mark an item played.
#[utoipa::path(
    put, path = "/api/v1/me/items/{id}/played", tag = "watch", operation_id = "markPlayed",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 200, body = UserItemData),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn mark_played(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<UserItemData>> {
    let row = visible_item(&s, &me, id).await?;
    let target = row.part_of.unwrap_or(row.state_id());
    Ok(Json(
        (&watch::set_played(&s.pool, me.user.id, target, true).await?).into(),
    ))
}

/// Mark an item unplayed (also clears the resume point).
#[utoipa::path(
    delete, path = "/api/v1/me/items/{id}/played", tag = "watch", operation_id = "markUnplayed",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 200, body = UserItemData),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn mark_unplayed(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<UserItemData>> {
    let row = visible_item(&s, &me, id).await?;
    let target = row.part_of.unwrap_or(row.state_id());
    Ok(Json(
        (&watch::set_played(&s.pool, me.user.id, target, false).await?).into(),
    ))
}

/// Hide an item from Continue watching and Next up.
///
/// Its resume point is kept. Playing it again, or marking it played, brings it back.
#[utoipa::path(
    put, path = "/api/v1/me/items/{id}/hidden", tag = "watch", operation_id = "hideItem",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 204, description = "Hidden"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn hide_item(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let row = visible_item(&s, &me, id).await?;
    watch::set_hidden(&s.pool, me.user.id, row.state_id(), true).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Show a hidden item in Continue watching and Next up again (e.g. to undo hiding it).
#[utoipa::path(
    delete, path = "/api/v1/me/items/{id}/hidden", tag = "watch", operation_id = "unhideItem",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 204, description = "Shown again"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn unhide_item(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let row = visible_item(&s, &me, id).await?;
    watch::set_hidden(&s.pool, me.user.id, row.state_id(), false).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn series_played(
    s: &AppState,
    me: &CurrentUser,
    id: i64,
    played: bool,
) -> ApiResult<Json<Series>> {
    let not_found = || ApiError::not_found(format!("Series {id} does not exist."));
    db::series(&s.pool, id, me.access())
        .await?
        .ok_or_else(not_found)?;
    watch::set_series_played(&s.pool, id, me.access(), played).await?;
    Ok(Json(
        db::series(&s.pool, id, me.access())
            .await?
            .ok_or_else(not_found)?
            .into(),
    ))
}

/// Mark every episode of a series played.
#[utoipa::path(
    put, path = "/api/v1/me/series/{id}/played", tag = "watch", operation_id = "markSeriesPlayed",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Series id")),
    responses(
        (status = 200, body = Series),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn mark_series_played(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Series>> {
    series_played(&s, &me, id, true).await
}

/// Mark every episode of a series unplayed.
#[utoipa::path(
    delete, path = "/api/v1/me/series/{id}/played", tag = "watch", operation_id = "markSeriesUnplayed",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Series id")),
    responses(
        (status = 200, body = Series),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn mark_series_unplayed(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Series>> {
    series_played(&s, &me, id, false).await
}

/// Partly watched movies and episodes, most recently watched first.
#[utoipa::path(
    get, path = "/api/v1/me/continue-watching", tag = "watch", operation_id = "listContinueWatching",
    security(("bearer" = []), ("cookie" = [])),
    params(PageQuery),
    responses(
        (status = 200, body = ItemPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn continue_watching(
    State(s): State<AppState>,
    me: CurrentUser,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<ItemPage>> {
    let (rows, total) = watch::continue_watching(&s.pool, me.access(), &q.params()?).await?;
    Ok(Json(ItemPage {
        items: with_user_data(&s, me.user.id, &rows).await?,
        total,
    }))
}

/// The next episode to watch in each series you're watching, most recently watched series first.
///
/// That's the first unplayed episode after the one you played most recently. Series whose next
/// episode is already partly watched are omitted, since it's in continue watching.
#[utoipa::path(
    get, path = "/api/v1/me/next-up", tag = "watch", operation_id = "listNextUp",
    security(("bearer" = []), ("cookie" = [])),
    params(PageQuery),
    responses(
        (status = 200, body = ItemPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn next_up(
    State(s): State<AppState>,
    me: CurrentUser,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<ItemPage>> {
    let (rows, total) = watch::next_up(&s.pool, me.access(), &q.params()?).await?;
    Ok(Json(ItemPage {
        items: with_user_data(&s, me.user.id, &rows).await?,
        total,
    }))
}
