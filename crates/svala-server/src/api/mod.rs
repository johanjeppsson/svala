//! HTTP API (`/api/v1`), its OpenAPI description, and the (temporary) embedded web page.
//!
//! Conventions are documented in `docs/API.md`.

pub mod error;
pub mod library;
pub mod playback;
pub mod system;

use std::sync::Arc;

use axum::Json;
use axum::response::Html;
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::{OpenApi, ToSchema};

use crate::stream::{Limits, SidecarCache};
use crate::subs::SubStore;

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub limits: Limits,
    pub sidecars: SidecarCache,
    pub subs: Arc<SubStore>,
}

/// Declares a concrete list-envelope type (`{ "items": [...], "total": n }`). Concrete types give
/// generated clients readable names (`SeriesPage`) instead of `Page_Series`.
macro_rules! page_type {
    ($name:ident, $item:ty, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Serialize, Deserialize, ToSchema)]
        pub struct $name {
            pub items: Vec<$item>,
            /// Total number of matching items (across all pages).
            pub total: i64,
        }
    };
}

page_type!(SeriesPage, library::Series, "A page of series.");
page_type!(ItemPage, library::Item, "A page of items.");

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Svala API",
        version = "1",
        description = "Svala media server API. Conventions: https://github.com/johanjeppsson/svala/blob/main/docs/API.md",
        license(name = "AGPL-3.0-or-later", identifier = "AGPL-3.0-or-later"),
    ),
    paths(
        library::list_series,
        library::get_series,
        library::list_episodes,
        library::list_movies,
        library::get_item,
        playback::playback_plan,
        playback::file,
        playback::stream_item,
        playback::subtitle,
        system::info,
        system::get_settings,
        system::patch_settings,
        system::jobs,
        system::playback_report,
        openapi_json,
    ),
    tags(
        (name = "library", description = "Browse series, episodes and movies"),
        (name = "playback", description = "Decide how to play an item, and fetch media and subtitles"),
        (name = "system", description = "Server information, settings and background jobs"),
    )
)]
pub struct ApiDoc;

/// The OpenAPI description of this API.
#[utoipa::path(get, path = "/api/v1/openapi.json", operation_id = "getOpenApi", tag = "system", responses((status = 200, description = "OpenAPI 3.1 document", content_type = "application/json")))]
pub async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

pub fn openapi_pretty() -> String {
    ApiDoc::openapi()
        .to_pretty_json()
        .expect("serializable OpenAPI")
        + "\n"
}

pub fn router(state: AppState) -> axum::Router {
    let api = axum::Router::new()
        .route("/series", get(library::list_series))
        .route("/series/{id}", get(library::get_series))
        .route("/series/{id}/episodes", get(library::list_episodes))
        .route("/movies", get(library::list_movies))
        .route("/items/{id}", get(library::get_item))
        .route("/items/{id}/playback-plan", post(playback::playback_plan))
        .route("/items/{id}/file", get(playback::file))
        .route("/items/{id}/stream", get(playback::stream_item))
        .route(
            "/items/{id}/subtitles/{subtitle_id}",
            get(playback::subtitle),
        )
        .route("/system/info", get(system::info))
        .route(
            "/system/settings",
            get(system::get_settings).patch(system::patch_settings),
        )
        .route("/system/jobs", get(system::jobs))
        .route("/system/reports/playback", get(system::playback_report))
        .route("/openapi.json", get(openapi_json))
        .fallback(error::unknown_route)
        .layer(axum::middleware::from_fn(error::normalize_errors));

    axum::Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../../web/index.html")) }),
        )
        .nest("/api/v1", api)
        .fallback(error::unknown_route)
        .with_state(state)
}
