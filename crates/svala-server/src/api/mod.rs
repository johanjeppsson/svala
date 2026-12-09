//! HTTP API (`/api/v1`), its OpenAPI description, and the (temporary) embedded web page.
//!
//! Conventions are documented in `docs/API.md`.

pub mod apps;
pub mod auth;
pub mod dashboard;
pub mod devices;
pub mod error;
pub mod home;
pub mod identify;
pub mod images;
pub mod jobs;
pub mod libraries;
pub mod library;
pub mod playback;
pub mod system;
pub mod users;
pub mod watch;

use std::sync::Arc;

use axum::Json;
use axum::routing::{delete, get, patch, post, put};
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
    pub login_guard: Arc<crate::accounts::LoginGuard>,
    pub jobs: Arc<crate::jobs::JobRunner>,
    pub activity: Arc<crate::activity::Activity>,
    pub images: Arc<crate::artwork::ImageCache>,
    pub paths: Arc<ServerPaths>,
    /// Unix seconds.
    pub started_at: i64,
}

/// Where the server keeps its files (for the status page). Unknown in some tests.
#[derive(Debug, Default)]
pub struct ServerPaths {
    pub db: Option<std::path::PathBuf>,
    pub cache_dir: Option<std::path::PathBuf>,
    /// Daily database copies ([crate::backup]).
    pub backup_dir: Option<std::path::PathBuf>,
    /// The Android apps to hand out ([apps]).
    pub apps_dir: Option<std::path::PathBuf>,
}

impl AppState {
    pub fn new(
        pool: SqlitePool,
        limits: Limits,
        subs: Arc<SubStore>,
        jobs: Arc<crate::jobs::JobRunner>,
    ) -> Self {
        AppState {
            pool,
            limits,
            sidecars: SidecarCache::default(),
            subs,
            login_guard: Default::default(),
            jobs,
            activity: Default::default(),
            images: crate::artwork::ImageCache::new(None),
            paths: Default::default(),
            started_at: crate::accounts::now(),
        }
    }

    pub fn with_paths(mut self, paths: ServerPaths) -> Self {
        self.images =
            crate::artwork::ImageCache::new(paths.cache_dir.as_ref().map(|c| c.join("images")));
        self.paths = Arc::new(paths);
        self
    }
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
page_type!(ProfilePage, auth::Profile, "A page of sign-in profiles.");
page_type!(UserPage, users::User, "A page of users.");
page_type!(LibraryPage, libraries::Library, "A page of libraries.");
page_type!(JobPage, jobs::Job, "A page of jobs.");
page_type!(DevicePage, devices::Device, "A page of signed-in devices.");
page_type!(
    MatchPage,
    identify::MatchEntry,
    "A page of series and movies with their matches."
);

/// Search results from the metadata provider.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct CandidateList {
    pub items: Vec<identify::Candidate>,
}

/// Registers the authentication schemes: a bearer token, or the session cookie set at sign-in.
struct SecuritySchemes;

impl utoipa::Modify for SecuritySchemes {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{
            ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme,
        };
        let c = openapi.components.get_or_insert_with(Default::default);
        c.add_security_scheme(
            "bearer",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
        );
        c.add_security_scheme(
            "cookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(auth::COOKIE))),
        );
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Svala API",
        version = "1",
        description = "Svala media server API. Conventions: https://github.com/johanjeppsson/svala/blob/main/docs/API.md",
        license(name = "AGPL-3.0-or-later", identifier = "AGPL-3.0-or-later"),
    ),
    modifiers(&SecuritySchemes),
    // Referenced only from query parameters, which utoipa doesn't collect automatically.
    components(schemas(crate::stream::VideoOut, crate::stream::AudioOut)),
    paths(
        identify::list_matches,
        identify::match_summary,
        identify::identify_library,
        identify::get_series_match,
        identify::set_series_match,
        identify::delete_series_match,
        identify::identify_series,
        identify::search_series_candidates,
        identify::get_movie_match,
        identify::set_movie_match,
        identify::delete_movie_match,
        identify::identify_movie,
        identify::search_movie_candidates,
        auth::setup,
        auth::list_profiles,
        auth::sign_in,
        auth::sign_out,
        auth::elevate,
        auth::get_me,
        devices::list_my_devices,
        devices::update_my_device,
        devices::delete_my_device,
        devices::list_user_devices,
        devices::delete_user_device,
        devices::delete_user_devices,
        users::list_users,
        users::create_user,
        users::get_user,
        users::update_user,
        users::delete_user,
        users::set_lock,
        users::set_password,
        libraries::list_libraries,
        libraries::get_library,
        libraries::create_library,
        libraries::update_library,
        libraries::delete_library,
        libraries::scan_library,
        jobs::list_jobs,
        jobs::get_job,
        jobs::cancel_job,
        jobs::background_tasks,
        system::browse_directory,
        watch::report_progress,
        watch::mark_played,
        watch::hide_item,
        watch::unhide_item,
        watch::mark_unplayed,
        watch::mark_series_played,
        watch::mark_series_unplayed,
        watch::continue_watching,
        watch::next_up,
        home::get_home,
        library::list_series,
        library::get_series,
        library::list_episodes,
        library::list_movies,
        library::get_item,
        images::get_image,
        playback::playback_plan,
        playback::file,
        playback::stream_item,
        playback::subtitle,
        system::info,
        system::get_settings,
        system::patch_settings,

        system::playback_report,
        dashboard::now_playing,
        dashboard::stop_playback,
        dashboard::server_status,
        dashboard::recent_logs,
        apps::list_apps,
        apps::download_app,
        openapi_json,
    ),
    tags(
        (name = "auth", description = "First-run setup, sign-in and the current user"),
        (name = "users", description = "Manage users (profiles), their locks and library access"),
        (name = "watch", description = "Your watch state: resume points, played flags, continue watching, next up"),
        (name = "library", description = "Browse series, episodes and movies"),
        (name = "playback", description = "Decide how to play an item, and fetch media and subtitles"),
        (name = "system", description = "Server information, settings and background jobs"),
        (name = "identification", description = "Match series and movies to TMDB for titles, plots and artwork; review uncertain matches"),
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
        .route("/setup", post(auth::setup))
        .route("/auth/profiles", get(auth::list_profiles))
        .route("/auth/sessions", post(auth::sign_in))
        .route("/auth/sessions/current", delete(auth::sign_out))
        .route("/auth/sessions/current/elevate", post(auth::elevate))
        .route("/me", get(auth::get_me))
        .route("/me/devices", get(devices::list_my_devices))
        .route(
            "/me/devices/{id}",
            patch(devices::update_my_device).delete(devices::delete_my_device),
        )
        .route(
            "/users/{id}/devices",
            get(devices::list_user_devices).delete(devices::delete_user_devices),
        )
        .route(
            "/users/{id}/devices/{device_id}",
            delete(devices::delete_user_device),
        )
        .route("/users", get(users::list_users).post(users::create_user))
        .route(
            "/users/{id}",
            get(users::get_user)
                .patch(users::update_user)
                .delete(users::delete_user),
        )
        .route("/users/{id}/lock", put(users::set_lock))
        .route("/users/{id}/password", put(users::set_password))
        .route(
            "/libraries",
            get(libraries::list_libraries).post(libraries::create_library),
        )
        .route(
            "/libraries/{id}",
            get(libraries::get_library)
                .patch(libraries::update_library)
                .delete(libraries::delete_library),
        )
        .route("/libraries/{id}/scans", post(libraries::scan_library))
        .route("/libraries/{id}/identify", post(identify::identify_library))
        .route("/matches", get(identify::list_matches))
        .route("/matches/summary", get(identify::match_summary))
        .route(
            "/series/{id}/match",
            get(identify::get_series_match)
                .put(identify::set_series_match)
                .delete(identify::delete_series_match),
        )
        .route(
            "/series/{id}/match/identify",
            post(identify::identify_series),
        )
        .route(
            "/series/{id}/match/candidates",
            get(identify::search_series_candidates),
        )
        .route(
            "/movies/{id}/match",
            get(identify::get_movie_match)
                .put(identify::set_movie_match)
                .delete(identify::delete_movie_match),
        )
        .route(
            "/movies/{id}/match/identify",
            post(identify::identify_movie),
        )
        .route(
            "/movies/{id}/match/candidates",
            get(identify::search_movie_candidates),
        )
        .route("/system/jobs/{id}", get(jobs::get_job))
        .route("/system/jobs/{id}/cancel", post(jobs::cancel_job))
        .route("/system/background-tasks", get(jobs::background_tasks))
        .route("/system/directories", get(system::browse_directory))
        .route("/me/home", get(home::get_home))
        .route("/me/items/{id}/progress", put(watch::report_progress))
        .route(
            "/me/items/{id}/played",
            put(watch::mark_played).delete(watch::mark_unplayed),
        )
        .route(
            "/me/items/{id}/hidden",
            put(watch::hide_item).delete(watch::unhide_item),
        )
        .route(
            "/me/series/{id}/played",
            put(watch::mark_series_played).delete(watch::mark_series_unplayed),
        )
        .route("/me/continue-watching", get(watch::continue_watching))
        .route("/me/next-up", get(watch::next_up))
        .route("/series", get(library::list_series))
        .route("/series/{id}", get(library::get_series))
        .route("/series/{id}/episodes", get(library::list_episodes))
        .route("/movies", get(library::list_movies))
        .route("/items/{id}", get(library::get_item))
        .route("/images/{id}", get(images::get_image))
        .route("/items/{id}/playback-plan", post(playback::playback_plan))
        .route("/items/{id}/file", get(playback::file))
        .route("/items/{id}/stream", get(playback::stream_item))
        .route(
            "/items/{id}/subtitles/{subtitle_id}",
            get(playback::subtitle),
        )
        .route("/system/info", get(system::info))
        .route("/apps", get(apps::list_apps))
        .route("/apps/{platform}/apk", get(apps::download_app))
        .route(
            "/system/settings",
            get(system::get_settings).patch(system::patch_settings),
        )
        .route("/system/jobs", get(jobs::list_jobs))
        .route("/system/now-playing", get(dashboard::now_playing))
        .route(
            "/system/now-playing/{id}/stop",
            post(dashboard::stop_playback),
        )
        .route("/system/status", get(dashboard::server_status))
        .route("/system/logs", get(dashboard::recent_logs))
        .route("/system/reports/playback", get(system::playback_report))
        .route("/openapi.json", get(openapi_json))
        .fallback(error::unknown_route)
        .layer(axum::middleware::from_fn(error::normalize_errors));

    axum::Router::new()
        .nest("/api/v1", api)
        .fallback(crate::web::serve)
        .with_state(state)
}
