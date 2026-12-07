//! Serving artwork.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use utoipa::IntoParams;

use super::AppState;
use super::auth::CurrentUser;
use super::error::{ApiError, ApiResult, Problem};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ImageQuery {
    /// Maximum width in pixels. Rounded up to one of 160, 320, 480, 720, 1080, 1280 or 1920;
    /// images are never scaled up. Omit for the original.
    #[param(minimum = 1)]
    pub width: Option<u32>,
    /// The image's version, as in the URLs the API hands out. Not checked; it only makes the URL
    /// change when the image does.
    pub v: Option<String>,
}

/// An image (poster, backdrop, logo, ...). Use the URLs in `images` fields rather than building
/// them: they include the version, and responses can then be cached indefinitely.
#[utoipa::path(
    get, path = "/api/v1/images/{id}", operation_id = "getImage", tag = "library",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Image id"), ImageQuery),
    responses(
        (status = 200, description = "The image", content_type = "image/jpeg"),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_image(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<ImageQuery>,
) -> ApiResult<Response> {
    if q.width == Some(0) {
        return Err(ApiError::bad_request("width must be at least 1."));
    }
    let a = me.access();
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT i.path, i.version FROM images i
         LEFT JOIN shows s ON s.id = i.show_id LEFT JOIN items it ON it.id = i.item_id
         WHERE i.id = ? AND (? OR COALESCE(s.library_id, it.library_id) IN
             (SELECT library_id FROM user_libraries WHERE user_id = ?))",
    )
    .bind(id)
    .bind(a.all)
    .bind(a.user_id)
    .fetch_optional(&s.pool)
    .await?;
    let missing = || ApiError::not_found(format!("Image {id} does not exist."));
    let (path, version) = row.ok_or_else(missing)?;
    let served = s
        .images
        .get(id, &version, std::path::Path::new(&path), q.width)
        .await
        .map_err(|e| {
            tracing::warn!(id, path, error = %e, "image unavailable");
            missing()
        })?;
    let mut resp = served.bytes.into_response();
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(served.content_type),
    );
    // The URL changes with the image (`v`), so it never needs revalidating.
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    Ok(resp)
}
