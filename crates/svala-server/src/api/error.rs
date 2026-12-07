//! RFC 9457 problem details, used for every error response under `/api`.

use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub const PROBLEM_JSON: &str = "application/problem+json";

/// Error response (RFC 9457). Clients should branch on `code`, never on `detail`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Problem {
    /// Always `about:blank` for now.
    #[serde(rename = "type")]
    #[schema(example = "about:blank")]
    pub kind: String,
    /// Short, human-readable summary of the status code.
    #[schema(example = "Not Found")]
    pub title: String,
    /// HTTP status code.
    #[schema(example = 404)]
    pub status: u16,
    /// Human-readable explanation of this occurrence. May change between versions.
    #[schema(example = "Item 123 does not exist.")]
    pub detail: String,
    /// Stable machine-readable error code.
    pub code: ErrorCode,
}

/// Stable machine-readable error codes. Clients should treat unknown codes like `internal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict,
    Unprocessable,
    Busy,
    Internal,
    /// Wrong PIN, pattern or password (401).
    InvalidCredentials,
    /// Admin action attempted without unlocking with the password first (403).
    ElevationRequired,
    /// Too many wrong sign-in attempts; wait and retry (429).
    TooManyAttempts,
    /// Needs a metadata provider (TMDB) access token, and none is set (409).
    ProviderNotConfigured,
    /// The metadata provider rejected the access token (502 on use; 400 when saving it).
    InvalidToken,
    /// The metadata provider couldn't be reached or failed (502).
    ProviderUnavailable,
}

impl ErrorCode {
    pub fn status(self) -> StatusCode {
        match self {
            ErrorCode::BadRequest => StatusCode::BAD_REQUEST,
            ErrorCode::Unauthorized => StatusCode::UNAUTHORIZED,
            ErrorCode::Forbidden => StatusCode::FORBIDDEN,
            ErrorCode::NotFound => StatusCode::NOT_FOUND,
            ErrorCode::Conflict => StatusCode::CONFLICT,
            ErrorCode::Unprocessable => StatusCode::UNPROCESSABLE_ENTITY,
            ErrorCode::Busy => StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
            ErrorCode::InvalidCredentials => StatusCode::UNAUTHORIZED,
            ErrorCode::ElevationRequired => StatusCode::FORBIDDEN,
            ErrorCode::TooManyAttempts => StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::ProviderNotConfigured => StatusCode::CONFLICT,
            ErrorCode::InvalidToken | ErrorCode::ProviderUnavailable => StatusCode::BAD_GATEWAY,
        }
    }

    fn from_status(status: StatusCode) -> Self {
        match status.as_u16() {
            400 | 405 | 413 | 415 => ErrorCode::BadRequest,
            401 => ErrorCode::Unauthorized,
            403 => ErrorCode::Forbidden,
            404 => ErrorCode::NotFound,
            409 => ErrorCode::Conflict,
            422 => ErrorCode::Unprocessable,
            429 => ErrorCode::TooManyAttempts,
            503 => ErrorCode::Busy,
            _ => ErrorCode::Internal,
        }
    }
}

/// The error type returned by API handlers.
#[derive(Debug)]
pub struct ApiError {
    pub code: ErrorCode,
    pub detail: String,
}

impl ApiError {
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, detail)
    }
    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::BadRequest, detail)
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        let e = e.into();
        tracing::error!(error = format!("{e:#}"), "internal error");
        ApiError::new(ErrorCode::Internal, format!("{e:#}"))
    }
}

fn problem_response(status: StatusCode, code: ErrorCode, detail: String) -> Response {
    let body = Problem {
        kind: "about:blank".into(),
        title: status.canonical_reason().unwrap_or("Error").into(),
        status: status.as_u16(),
        detail,
        code,
    };
    let mut resp = (status, axum::Json(body)).into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(PROBLEM_JSON));
    resp
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        problem_response(self.code.status(), self.code, self.detail)
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

/// Rewrites error responses that didn't come from `ApiError` (axum's extractor rejections for bad
/// JSON, bad path parameters, unknown routes, ...) into problem details, so clients see a single
/// error format.
pub async fn normalize_errors(req: Request, next: Next) -> Response {
    let resp = next.run(req).await;
    let status = resp.status();
    let is_problem = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(PROBLEM_JSON.as_bytes()));
    if !(status.is_client_error() || status.is_server_error()) || is_problem {
        return resp;
    }
    // axum rejects well-formed JSON of the wrong shape with 422. Per our conventions a request that
    // doesn't match the schema is a 400; 422 is reserved for valid requests that can't be fulfilled
    // (those come from `ApiError` and are already problem documents).
    let status = if status == StatusCode::UNPROCESSABLE_ENTITY {
        StatusCode::BAD_REQUEST
    } else {
        status
    };
    let body = to_bytes(resp.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    let mut detail = String::from_utf8_lossy(&body).trim().to_owned();
    if detail.is_empty() {
        detail = status.canonical_reason().unwrap_or("Error").into();
    }
    problem_response(status, ErrorCode::from_status(status), detail)
}

/// Fallback for unknown `/api` routes.
pub async fn unknown_route() -> Response {
    problem_response(
        StatusCode::NOT_FOUND,
        ErrorCode::NotFound,
        "No such API endpoint.".into(),
    )
}
