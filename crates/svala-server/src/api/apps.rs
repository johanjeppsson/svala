//! The Android apps, served by the server itself so they can update without an app store: the
//! apps ask which version is here and offer to install it when it's newer than theirs.
//!
//! The apps folder holds, per platform, the APK and the `output-metadata.json` Gradle writes
//! next to it, renamed: `phone.apk` + `phone.json`, `tv.apk` + `tv.json`.

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tower::ServiceExt;
use tower_http::services::ServeFile;
use utoipa::ToSchema;

use super::AppState;
use super::error::{ApiError, ApiResult, Problem};

pub const PLATFORMS: [&str; 2] = ["phone", "tv"];

/// An app this server can hand out.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ClientApp {
    /// `phone` or `tv`.
    #[schema(example = "tv")]
    pub platform: String,
    /// Android `versionCode`: a newer build always has a higher one.
    pub version_code: i64,
    #[schema(example = "0.1.240")]
    pub version_name: String,
    pub size_bytes: u64,
    /// Where to download the APK (relative to the server).
    #[schema(example = "/api/v1/apps/tv/apk")]
    pub download_url: String,
}

/// The apps on this server.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ClientAppList {
    pub items: Vec<ClientApp>,
    pub total: i64,
}

/// Gradle's `output-metadata.json`, as far as it matters here.
#[derive(Deserialize)]
struct GradleOutput {
    elements: Vec<GradleElement>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GradleElement {
    version_code: i64,
    version_name: String,
}

fn read(dir: &std::path::Path, platform: &str) -> Option<ClientApp> {
    let apk = std::fs::metadata(dir.join(format!("{platform}.apk"))).ok()?;
    let meta: GradleOutput =
        serde_json::from_slice(&std::fs::read(dir.join(format!("{platform}.json"))).ok()?).ok()?;
    let e = meta.elements.into_iter().next()?;
    Some(ClientApp {
        platform: platform.to_owned(),
        version_code: e.version_code,
        version_name: e.version_name,
        size_bytes: apk.len(),
        download_url: format!("/api/v1/apps/{platform}/apk"),
    })
}

/// The Android apps this server offers, with their versions. No sign-in needed, so an app can
/// check for an update before anyone has signed in.
#[utoipa::path(
    get, path = "/api/v1/apps", operation_id = "getApps", tag = "system",
    responses((status = 200, body = ClientAppList)),
)]
pub async fn list_apps(State(s): State<AppState>) -> Json<ClientAppList> {
    let items = match &s.paths.apps_dir {
        Some(dir) => PLATFORMS.iter().filter_map(|p| read(dir, p)).collect(),
        None => vec![],
    };
    let total = items.len() as i64;
    Json(ClientAppList { items, total })
}

/// Download an app's APK.
#[utoipa::path(
    get, path = "/api/v1/apps/{platform}/apk", operation_id = "downloadApp", tag = "system",
    params(("platform" = String, Path, description = "`phone` or `tv`")),
    responses(
        (status = 200, description = "The APK", content_type = "application/vnd.android.package-archive"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub async fn download_app(
    State(s): State<AppState>,
    Path(platform): Path<String>,
    req: Request,
) -> ApiResult<Response> {
    let missing = || ApiError::not_found(format!("There is no {platform} app on this server."));
    let dir = s.paths.apps_dir.as_ref().ok_or_else(missing)?;
    if !PLATFORMS.contains(&platform.as_str()) || read(dir, &platform).is_none() {
        return Err(missing());
    }
    let mut resp = ServeFile::new(dir.join(format!("{platform}.apk")))
        .oneshot(req)
        .await?
        .into_response();
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.android.package-archive"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"svala-{platform}.apk\""))
            .expect("ASCII header"),
    );
    Ok(resp)
}
