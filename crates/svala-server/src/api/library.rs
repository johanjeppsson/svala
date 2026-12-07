//! Browsing: series, episodes, movies and items.

use std::collections::BTreeMap;
use std::path::PathBuf;

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::auth::CurrentUser;
use super::error::{ApiError, ApiResult, Problem};
use super::{AppState, ItemPage, SeriesPage};
use crate::db;

/// Paging and filtering for list endpoints.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// Case-insensitive substring filter on the title.
    pub q: Option<String>,
    /// Number of items to skip.
    #[param(minimum = 0, default = 0)]
    pub offset: Option<i64>,
    /// Maximum number of items to return (1–500).
    #[param(minimum = 1, maximum = 500, default = 100)]
    pub limit: Option<i64>,
}

impl ListQuery {
    pub fn params(&self) -> ApiResult<db::ListParams> {
        let offset = self.offset.unwrap_or(0);
        let limit = self.limit.unwrap_or(100);
        if offset < 0 {
            return Err(ApiError::bad_request("offset must be >= 0"));
        }
        if !(1..=500).contains(&limit) {
            return Err(ApiError::bad_request("limit must be between 1 and 500"));
        }
        Ok(db::ListParams {
            q: self.q.clone(),
            offset,
            limit,
        })
    }
}

/// A TV series.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Series {
    pub id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    /// External ids by provider, e.g. `{"tvdb": "12345", "imdb": "tt0000001"}`.
    pub provider_ids: BTreeMap<String, String>,
    pub episode_count: i64,
}

impl From<db::ShowRow> for Series {
    fn from(r: db::ShowRow) -> Self {
        Series {
            id: r.id,
            title: r.title,
            year: r.year,
            overview: r.plot,
            provider_ids: serde_json::from_str(&r.ids).unwrap_or_default(),
            episode_count: r.episodes,
        }
    }
}

/// Kind of playable item.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Movie,
    Episode,
}

/// The main video stream of an item.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct VideoInfo {
    /// ffmpeg codec name, e.g. `h264`, `hevc`.
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub bit_depth: u32,
}

/// A playable item (movie or episode).
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Item {
    pub id: i64,
    pub kind: ItemKind,
    pub title: String,
    /// Set for episodes.
    pub series_id: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub provider_ids: BTreeMap<String, String>,
    pub duration_seconds: Option<f64>,
    /// Container, derived from the file extension: `mkv`, `mp4`, ...
    pub container: Option<String>,
    pub video: Option<VideoInfo>,
    pub file_name: String,
    pub size_bytes: i64,
    /// Set when the file couldn't be analysed; such items can't be played.
    pub probe_error: Option<String>,
}

impl From<&db::ItemRow> for Item {
    fn from(r: &db::ItemRow) -> Self {
        let media = r.media();
        Item {
            id: r.id,
            kind: if r.kind == "episode" {
                ItemKind::Episode
            } else {
                ItemKind::Movie
            },
            title: r.title.clone(),
            series_id: r.show_id,
            season_number: r.season,
            episode_number: r.episode,
            year: r.year,
            overview: r.plot.clone(),
            provider_ids: serde_json::from_str(&r.ids).unwrap_or_default(),
            duration_seconds: media.as_ref().and_then(|m| m.duration),
            container: media.as_ref().map(|m| m.container.clone()),
            video: media
                .as_ref()
                .and_then(|m| m.video.as_ref())
                .map(|v| VideoInfo {
                    codec: v.codec.clone(),
                    width: v.width,
                    height: v.height,
                    bit_depth: v.bit_depth(),
                }),
            file_name: PathBuf::from(&r.path)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default(),
            size_bytes: r.size,
            probe_error: r.probe_error.clone(),
        }
    }
}

/// List series.
#[utoipa::path(
    get, path = "/api/v1/series", operation_id = "listSeries", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "library",
    params(ListQuery),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, body = SeriesPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_series(
    State(s): State<AppState>,
    me: CurrentUser,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<SeriesPage>> {
    let (rows, total) = db::list_series(&s.pool, &q.params()?, me.access()).await?;
    Ok(Json(SeriesPage {
        items: rows.into_iter().map(Series::from).collect(),
        total,
    }))
}

/// Get one series.
#[utoipa::path(
    get, path = "/api/v1/series/{id}", operation_id = "getSeries", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "library",
    params(("id" = i64, Path, description = "Series id")),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, body = Series),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_series(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Series>> {
    let row = db::series(&s.pool, id, me.access())
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Series {id} does not exist.")))?;
    Ok(Json(row.into()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EpisodeQuery {
    /// Only episodes of this season.
    pub season: Option<i64>,
    #[param(minimum = 0, default = 0)]
    pub offset: Option<i64>,
    #[param(minimum = 1, maximum = 500, default = 100)]
    pub limit: Option<i64>,
}

/// List a series' episodes, ordered by season and episode number.
#[utoipa::path(
    get, path = "/api/v1/series/{id}/episodes", operation_id = "listEpisodes", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "library",
    params(("id" = i64, Path, description = "Series id"), EpisodeQuery),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, body = ItemPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_episodes(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<EpisodeQuery>,
) -> ApiResult<Json<ItemPage>> {
    db::series(&s.pool, id, me.access())
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Series {id} does not exist.")))?;
    let p = ListQuery {
        q: None,
        offset: q.offset,
        limit: q.limit,
    }
    .params()?;
    let (rows, total) = db::list_episodes(&s.pool, id, q.season, &p, me.access()).await?;
    Ok(Json(ItemPage {
        items: rows.iter().map(Item::from).collect(),
        total,
    }))
}

/// List movies.
#[utoipa::path(
    get, path = "/api/v1/movies", operation_id = "listMovies", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "library",
    params(ListQuery),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, body = ItemPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_movies(
    State(s): State<AppState>,
    me: CurrentUser,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<ItemPage>> {
    let (rows, total) = db::list_movies(&s.pool, &q.params()?, me.access()).await?;
    Ok(Json(ItemPage {
        items: rows.iter().map(Item::from).collect(),
        total,
    }))
}

/// Get one item (movie or episode).
#[utoipa::path(
    get, path = "/api/v1/items/{id}", operation_id = "getItem", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "library",
    params(("id" = i64, Path, description = "Item id")),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, body = Item),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_item(
    State(s): State<AppState>,
    me: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Json<Item>> {
    let row = db::item(&s.pool, id, me.access())
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Item {id} does not exist.")))?;
    Ok(Json(Item::from(&row)))
}
