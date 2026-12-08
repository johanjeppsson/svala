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

/// Paging and filtering for series and movies.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BrowseQuery {
    /// Only those in this library.
    pub library_id: Option<i64>,
    /// Case-insensitive substring filter on the title.
    pub q: Option<String>,
    /// Number of items to skip.
    #[param(minimum = 0, default = 0)]
    pub offset: Option<i64>,
    /// Maximum number of items to return (1–500).
    #[param(minimum = 1, maximum = 500, default = 100)]
    pub limit: Option<i64>,
}

impl BrowseQuery {
    fn params(&self) -> ApiResult<db::ListParams> {
        ListQuery {
            q: self.q.clone(),
            offset: self.offset,
            limit: self.limit,
        }
        .params()
    }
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

/// Artwork. Each is a URL of `getImage`, valid as long as the image doesn't change (so it can
/// be cached indefinitely). Add `&width=<pixels>` to get a smaller copy.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct Images {
    /// Portrait (2:3) key art.
    pub poster: Option<String>,
    /// Landscape (16:9) background, usually without text.
    pub backdrop: Option<String>,
    /// The title as a transparent logo.
    pub logo: Option<String>,
    /// Wide banner (about 5.4:1).
    pub banner: Option<String>,
    /// Episode still (16:9).
    pub thumb: Option<String>,
}

impl Images {
    /// From the `{"poster": "12?v=abc"}` JSON the database queries produce.
    pub fn from_json(json: Option<&str>) -> Self {
        let map: BTreeMap<String, String> = json
            .and_then(|j| serde_json::from_str(j).ok())
            .unwrap_or_default();
        let url = |k: &str| map.get(k).map(|v| format!("/api/v1/images/{v}"));
        Images {
            poster: url("poster"),
            backdrop: url("backdrop"),
            logo: url("logo"),
            banner: url("banner"),
            thumb: url("thumb"),
        }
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
    /// Episodes the signed-in user has played.
    pub played_episode_count: i64,
    pub images: Images,
    /// From the metadata provider (TMDB), once identified, e.g. `["Comedy", "Family"]`.
    pub genres: Vec<String>,
    /// TMDB user rating, 0–10, once identified.
    pub rating: Option<f64>,
    /// Age rating for the library's country (else the US), ready to show: `7+`, `Btl`, `PG-13`.
    pub age_rating: Option<String>,
}

/// Genres from the JSON array the database queries produce.
fn genres(json: Option<&str>) -> Vec<String> {
    json.and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default()
}

/// An age rating as shown: ages read as `7+` however the country writes them (`7`, `Från 7 år`),
/// others stay as given (`Btl`, `PG-13`).
fn age_rating(c: Option<&str>) -> Option<String> {
    let c = c?.trim();
    let lower = c.to_lowercase();
    let bare = lower
        .strip_prefix("från")
        .unwrap_or(&lower)
        .trim_end_matches('+')
        .trim_end_matches("år")
        .trim();
    match bare.parse::<u8>() {
        Ok(age) => Some(format!("{age}+")),
        Err(_) if !c.is_empty() => Some(c.to_owned()),
        Err(_) => None,
    }
}

/// Ratings rounded to one decimal, as shown.
fn rating(r: Option<f64>) -> Option<f64> {
    r.filter(|r| *r > 0.0).map(|r| (r * 10.0).round() / 10.0)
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
            played_episode_count: r.played_episodes,
            images: Images::from_json(r.images.as_deref()),
            genres: genres(r.genres.as_deref()),
            rating: rating(r.rating),
            age_rating: age_rating(r.certification.as_deref()),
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
    /// Set for episodes.
    pub series_title: Option<String>,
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
    /// The signed-in user's watch state.
    pub user_data: UserItemData,
    /// The item's own artwork: posters and backdrops for movies, `thumb` for episodes.
    pub images: Images,
    /// For episodes: the series' artwork, e.g. for a poster or backdrop when the episode has
    /// no thumb.
    pub series_images: Option<Images>,
    /// For a title split over several files (`cd1`, `cd2`): which part this is, from 1. Lists
    /// show the first part only.
    pub part: Option<i64>,
    /// The part to play when this one ends.
    pub next_part_id: Option<i64>,
    /// For episodes: the episode to offer when this one ends (and its last part, if split).
    /// Only filled in by `getItem`.
    pub next_episode: Option<NextEpisode>,
    /// From the metadata provider (TMDB), once identified, e.g. `["Comedy", "Family"]`. Empty for
    /// episodes (see the series).
    pub genres: Vec<String>,
    /// TMDB user rating, 0–10, once identified.
    pub rating: Option<f64>,
    /// Age rating for the library's country (else the US), ready to show: `7+`, `Btl`, `PG-13`.
    /// Movies only (see the series for episodes).
    pub age_rating: Option<String>,
    /// Every version of this title (other cuts, qualities or copies, listed once as the best of
    /// them), this one included, when there is more than one. Watch state is shared between
    /// them. Only filled in by `getItem`; empty in lists.
    pub versions: Vec<ItemVersion>,
}

/// The episode after another, for an "Up next" card.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct NextEpisode {
    /// Item id to play.
    pub id: i64,
    pub title: String,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    /// The episode's own artwork (`thumb`).
    pub images: Images,
}

/// One version of a title, to choose which file to play.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ItemVersion {
    /// Item id to play.
    pub id: i64,
    /// Short description for a picker, e.g. `1080p HEVC · 4.2 GB`.
    pub label: String,
    pub file_name: String,
}

/// A user's watch state for an item.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserItemData {
    /// Where to resume; 0 means start from the beginning.
    pub position_seconds: f64,
    /// Watched to the end (or marked played). Stays true while rewatching.
    pub played: bool,
    pub play_count: i64,
    /// RFC 3339 timestamp of the last progress report or mark-played (null if never).
    pub last_played_at: Option<String>,
}

impl From<&crate::watch::StateRow> for UserItemData {
    fn from(s: &crate::watch::StateRow) -> Self {
        UserItemData {
            position_seconds: s.position_seconds,
            played: s.played,
            play_count: s.play_count,
            last_played_at: s.last_played_at.map(super::auth::rfc3339),
        }
    }
}

/// Items with the user's watch state attached.
pub async fn with_user_data(
    s: &AppState,
    user_id: i64,
    rows: &[db::ItemRow],
) -> ApiResult<Vec<Item>> {
    let ids: Vec<i64> = rows.iter().map(|r| r.state_id()).collect();
    let states = crate::watch::states(&s.pool, user_id, &ids).await?;
    Ok(rows
        .iter()
        .map(|r| Item::new(r, states.get(&r.state_id()).cloned().unwrap_or_default()))
        .collect())
}

impl Item {
    pub fn new(r: &db::ItemRow, state: crate::watch::StateRow) -> Self {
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
            series_title: r.series_title.clone(),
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
            user_data: UserItemData::from(&state),
            images: Images::from_json(r.images.as_deref()),
            series_images: r
                .show_id
                .map(|_| Images::from_json(r.series_images.as_deref())),
            part: r.part,
            next_part_id: r.next_part,
            next_episode: None,
            genres: genres(r.genres.as_deref()),
            rating: rating(r.rating),
            age_rating: age_rating(r.certification.as_deref()),
            versions: vec![],
        }
    }
}

/// List series.
#[utoipa::path(
    get, path = "/api/v1/series", operation_id = "listSeries", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "library",
    params(BrowseQuery),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, body = SeriesPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_series(
    State(s): State<AppState>,
    me: CurrentUser,
    Query(q): Query<BrowseQuery>,
) -> ApiResult<Json<SeriesPage>> {
    let (rows, total) = db::list_series(&s.pool, &q.params()?, q.library_id, me.access()).await?;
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
        items: with_user_data(&s, me.user.id, &rows).await?,
        total,
    }))
}

/// List movies.
#[utoipa::path(
    get, path = "/api/v1/movies", operation_id = "listMovies", 
    security(("bearer" = []), ("cookie" = [])),
    tag = "library",
    params(BrowseQuery),
    responses(
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 200, body = ItemPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_movies(
    State(s): State<AppState>,
    me: CurrentUser,
    Query(q): Query<BrowseQuery>,
) -> ApiResult<Json<ItemPage>> {
    let (rows, total) = db::list_movies(&s.pool, &q.params()?, q.library_id, me.access()).await?;
    Ok(Json(ItemPage {
        items: with_user_data(&s, me.user.id, &rows).await?,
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
    let state = crate::watch::state(&s.pool, me.user.id, row.state_id()).await?;
    let mut item = Item::new(&row, state);
    item.versions = versions(&s, &row, me.access()).await?;
    item.next_episode = db::next_episode(&s.pool, &row, me.access())
        .await?
        .map(|n| NextEpisode {
            id: n.id,
            title: n.title.clone(),
            season_number: n.season,
            episode_number: n.episode,
            images: Images::from_json(n.images.as_deref()),
        });
    Ok(Json(item))
}

/// The versions of an item's title, the listed one first, if there are several.
async fn versions(s: &AppState, row: &db::ItemRow, a: db::Access) -> ApiResult<Vec<ItemVersion>> {
    // A later part belongs to its first part's version.
    let head = match row.part_of {
        Some(first) => match db::item(&s.pool, first, a).await? {
            Some(r) => r,
            None => return Ok(vec![]),
        },
        None => row.clone(),
    };
    let listed = head.version_of.unwrap_or(head.id);
    let rows = db::versions(&s.pool, listed, a).await?;
    if rows.len() < 2 {
        return Ok(vec![]);
    }
    let mut out: Vec<ItemVersion> = rows
        .iter()
        .map(|r| {
            let media = r.media();
            let mut label = vec![];
            if let Some(v) = media.as_ref().and_then(|m| m.video.as_ref()) {
                label.push(format!("{}p {}", v.height, v.codec.to_uppercase()));
            }
            label.push(format!("{:.1} GB", r.size as f64 / 1e9));
            ItemVersion {
                id: r.id,
                label: label.join(" · "),
                file_name: PathBuf::from(&r.path)
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            }
        })
        .collect();
    // Versions that look the same by quality and size are told apart by file name.
    let labels: Vec<String> = out.iter().map(|v| v.label.clone()).collect();
    for v in &mut out {
        if labels.iter().filter(|l| **l == v.label).count() > 1 {
            v.label = format!("{} · {}", v.label, v.file_name);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn age_ratings_read_naturally() {
        use super::age_rating;
        assert_eq!(age_rating(Some("7")).as_deref(), Some("7+"));
        assert_eq!(age_rating(Some("Från 15 år")).as_deref(), Some("15+"));
        assert_eq!(age_rating(Some("12+")).as_deref(), Some("12+"));
        assert_eq!(age_rating(Some("Btl")).as_deref(), Some("Btl"));
        assert_eq!(age_rating(Some("PG-13")).as_deref(), Some("PG-13"));
        assert_eq!(age_rating(Some(" ")), None);
        assert_eq!(age_rating(None), None);
    }
}
