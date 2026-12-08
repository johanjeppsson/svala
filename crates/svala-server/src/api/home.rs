//! The home screen, decided by the server so every client shows the same rows.

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::AppState;
use super::auth::CurrentUser;
use super::error::{ApiError, ApiResult, Problem};
use super::library::{Item, Series, with_user_data};
use crate::{db, watch};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HomeQuery {
    /// Most entries per row (1–50).
    #[param(minimum = 1, maximum = 50, default = 20)]
    pub limit: Option<i64>,
}

/// The rows of the home screen, in order. Clients show them as given.
#[derive(Debug, Serialize, ToSchema)]
pub struct Home {
    pub rows: Vec<HomeRow>,
}

/// One row of the home screen. Empty rows are left out.
#[derive(Debug, Serialize, ToSchema)]
pub struct HomeRow {
    /// Stable key for this row (e.g. `continue_watching`, `library-3`), for keeping a client's
    /// place when the home screen is loaded again.
    #[schema(example = "continue_watching")]
    pub id: String,
    pub kind: HomeRowKind,
    /// Heading to show.
    #[schema(example = "Continue watching")]
    pub title: String,
    /// For library rows: the library, so the heading can lead to it.
    pub library_id: Option<i64>,
    /// How the entries are best shown: wide stills for things to resume, posters to browse.
    pub style: HomeRowStyle,
    /// Entries can be hidden from this row (`hideItem`), e.g. something you won't finish.
    pub can_hide: bool,
    pub entries: Vec<HomeEntry>,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HomeRowKind {
    /// Started and not finished (as `/me/continue-watching`).
    ContinueWatching,
    /// The next episode of series being watched (as `/me/next-up`).
    NextUp,
    /// A selection from one library.
    Library,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HomeRowStyle {
    /// 16:9 images with progress: things to play directly.
    Wide,
    /// 2:3 posters: things to browse.
    Poster,
}

/// A movie or episode to play, or a series to open. Exactly one field is set.
// Built and serialized straight away, so the variants' size difference doesn't matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HomeEntry {
    Item(Item),
    Series(Series),
}

/// The home screen for the signed-in profile.
#[utoipa::path(
    get, path = "/api/v1/me/home", tag = "watch", operation_id = "getHome",
    security(("bearer" = []), ("cookie" = [])),
    params(HomeQuery),
    responses(
        (status = 200, body = Home),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_home(
    State(s): State<AppState>,
    me: CurrentUser,
    Query(q): Query<HomeQuery>,
) -> ApiResult<Json<Home>> {
    let limit = q.limit.unwrap_or(20);
    if !(1..=50).contains(&limit) {
        return Err(ApiError::bad_request("limit must be between 1 and 50."));
    }
    let page = db::ListParams {
        q: None,
        offset: 0,
        limit,
    };
    let access = me.access();
    let mut rows = vec![];

    let (cont, _) = watch::continue_watching(&s.pool, access, &page).await?;
    rows.push(HomeRow {
        id: "continue_watching".into(),
        kind: HomeRowKind::ContinueWatching,
        title: "Continue watching".into(),
        library_id: None,
        style: HomeRowStyle::Wide,
        can_hide: true,
        entries: items(&s, &me, &cont).await?,
    });
    let (next, _) = watch::next_up(&s.pool, access, &page).await?;
    rows.push(HomeRow {
        id: "next_up".into(),
        kind: HomeRowKind::NextUp,
        title: "Next up".into(),
        library_id: None,
        style: HomeRowStyle::Wide,
        can_hide: true,
        entries: items(&s, &me, &next).await?,
    });

    for lib in db::libraries(&s.pool, access).await? {
        let mut entries = vec![];
        if lib.kind != "movies" {
            let (series, _) = db::list_series(&s.pool, &page, Some(lib.id), access).await?;
            entries.extend(series.into_iter().map(|r| HomeEntry::Series(r.into())));
        }
        if lib.kind != "tv" {
            let (movies, _) = db::list_movies(&s.pool, &page, Some(lib.id), access).await?;
            entries.extend(items(&s, &me, &movies).await?);
        }
        rows.push(HomeRow {
            id: format!("library-{}", lib.id),
            kind: HomeRowKind::Library,
            title: lib.name,
            library_id: Some(lib.id),
            style: HomeRowStyle::Poster,
            can_hide: false,
            entries,
        });
    }
    rows.retain(|r| !r.entries.is_empty());
    Ok(Json(Home { rows }))
}

async fn items(s: &AppState, me: &CurrentUser, rows: &[db::ItemRow]) -> ApiResult<Vec<HomeEntry>> {
    Ok(with_user_data(s, me.user.id, rows)
        .await?
        .into_iter()
        .map(HomeEntry::Item)
        .collect())
}
