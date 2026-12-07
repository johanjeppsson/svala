//! Identification: matching series and movies to TMDB, the review queue, and manual matches.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::auth::{AdminUser, rfc3339};
use super::error::{ApiError, ApiResult, ErrorCode, Problem};
use super::jobs::job_response;
use super::watch::PageQuery;
use super::{AppState, CandidateList, MatchPage};
use crate::db::{self, Access};
use crate::identify::{self, Candidate as Cand};
use crate::tmdb;

/// Where a match stands.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MatchStatus {
    /// Not identified yet.
    Pending,
    Matched,
    /// Some candidates are similar, none clearly right: a person should pick.
    Review,
    /// Nothing similar found (or the match was removed by hand).
    NotFound,
}

impl MatchStatus {
    fn from_db(s: &str) -> Self {
        match s {
            "matched" => MatchStatus::Matched,
            "review" => MatchStatus::Review,
            "not_found" => MatchStatus::NotFound,
            _ => MatchStatus::Pending,
        }
    }
    fn as_db(self) -> &'static str {
        match self {
            MatchStatus::Pending => "pending",
            MatchStatus::Matched => "matched",
            MatchStatus::Review => "review",
            MatchStatus::NotFound => "not_found",
        }
    }
}

/// How a match was made.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MatchSource {
    /// Provider ids in file or folder names (or NFO files, when used).
    Ids,
    /// Searching by name, automatically.
    Search,
    /// Picked by a person.
    Manual,
}

/// A possible match on TMDB.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Candidate {
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    /// Small poster on TMDB's image server (loaded by the browser), if any.
    pub poster_url: Option<String>,
    /// How well it fits what the files say, 0–1 (null for manual searches).
    pub score: Option<f64>,
}

/// What a series or movie is matched to, and the alternatives considered.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Match {
    pub status: MatchStatus,
    pub source: Option<MatchSource>,
    pub tmdb_id: Option<i64>,
    /// Link to the matched entry on TMDB's website.
    pub tmdb_url: Option<String>,
    /// Confidence of an automatic match, 0–1.
    pub score: Option<f64>,
    /// Candidates from the last automatic search, best first.
    pub candidates: Vec<Candidate>,
    /// What identification goes by: the title and year from the file and folder names (or NFO
    /// files, when used).
    pub search_title: String,
    pub search_year: Option<i64>,
    /// RFC 3339.
    pub matched_at: Option<String>,
}

/// Series or movie.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubjectKind {
    Series,
    Movie,
}

/// A series' or movie's match, for the review queue.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MatchEntry {
    pub kind: SubjectKind,
    /// Series id or item id.
    pub id: i64,
    pub library_id: Option<i64>,
    /// Current display title.
    pub title: String,
    #[serde(rename = "match")]
    pub matching: Match,
}

/// How many series and movies are in each state.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MatchSummary {
    pub pending: i64,
    pub matched: i64,
    pub review: i64,
    pub not_found: i64,
    /// Whether a TMDB access token is set (identification can't run without one).
    pub provider_configured: bool,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MatchQuery {
    /// Only these (omit for all).
    pub status: Option<MatchStatus>,
    pub library_id: Option<i64>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CandidateQuery {
    /// Title to search for, or an id or link: an IMDb id or imdb.com link, a themoviedb.org
    /// link, `tmdb:123` or `tvdb:123`.
    pub query: String,
    pub year: Option<i64>,
}

/// Choose a match by hand.
#[derive(Debug, Deserialize, ToSchema)]
pub struct SetMatch {
    pub tmdb_id: i64,
}

/// Options for identifying a library.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct IdentifyRequest {
    /// Also fetch metadata again for everything already matched (e.g. after changing the
    /// metadata language). Default false: only new and unmatched items.
    #[serde(default)]
    pub refresh: bool,
}

fn provider_error(e: tmdb::Error) -> ApiError {
    match e {
        tmdb::Error::NoToken => ApiError::new(
            ErrorCode::ProviderNotConfigured,
            "No TMDB access token is set. Add one in Settings.",
        ),
        tmdb::Error::BadToken => {
            ApiError::new(ErrorCode::InvalidToken, "TMDB rejected the access token.")
        }
        tmdb::Error::NotFound => ApiError::not_found("Not found on TMDB."),
        tmdb::Error::Http(m) => ApiError::new(ErrorCode::ProviderUnavailable, format!("TMDB: {m}")),
    }
}

/// Maps errors from identification: provider errors to their codes, the rest internal.
fn ident_error(e: anyhow::Error) -> ApiError {
    match e.downcast::<tmdb::Error>() {
        Ok(t) => provider_error(t),
        Err(e) => e.into(),
    }
}

/// A TMDB client speaking the language of `library_id` (or the server-wide one).
pub async fn client(s: &AppState, library_id: Option<i64>) -> ApiResult<tmdb::Client> {
    identify::client(&s.pool, &s.jobs.identify, library_id)
        .await?
        .ok_or_else(|| provider_error(tmdb::Error::NoToken))
}

fn poster_url(cfg: &identify::Config, path: Option<&str>) -> Option<String> {
    path.map(|p| format!("{}/w185{p}", cfg.endpoints.images))
}

fn to_candidate(cfg: &identify::Config, c: Cand, scored: bool) -> Candidate {
    Candidate {
        poster_url: poster_url(cfg, c.poster_path.as_deref()),
        tmdb_id: c.tmdb_id,
        title: c.title,
        year: c.year,
        overview: c.overview,
        score: scored.then_some((c.score * 100.0).round() / 100.0),
    }
}

#[derive(sqlx::FromRow)]
struct MatchRow {
    id: i64,
    library_id: Option<i64>,
    title: String,
    match_status: String,
    match_source: Option<String>,
    tmdb_id: Option<i64>,
    match_score: Option<f64>,
    match_candidates: String,
    matched_at: Option<i64>,
    search_title: String,
    search_year: Option<i64>,
}

macro_rules! match_cols {
    () => {
        "id, library_id, title, match_status, match_source, tmdb_id, match_score, match_candidates, matched_at,
         COALESCE(CASE WHEN ?1 THEN json_extract(nfo, '$.title') END, file_title, title) AS search_title,
         COALESCE(CASE WHEN ?1 THEN json_extract(nfo, '$.year') END, file_year) AS search_year"
    };
}

fn to_match(cfg: &identify::Config, tv: bool, r: &MatchRow) -> Match {
    let candidates: Vec<Cand> = serde_json::from_str(&r.match_candidates).unwrap_or_default();
    Match {
        status: MatchStatus::from_db(&r.match_status),
        source: match r.match_source.as_deref() {
            Some("ids") => Some(MatchSource::Ids),
            Some("search") => Some(MatchSource::Search),
            Some("manual") => Some(MatchSource::Manual),
            _ => None,
        },
        tmdb_id: r.tmdb_id,
        tmdb_url: r.tmdb_id.map(|id| {
            format!(
                "https://www.themoviedb.org/{}/{id}",
                if tv { "tv" } else { "movie" }
            )
        }),
        score: r.match_score.map(|s| (s * 100.0).round() / 100.0),
        candidates: candidates
            .into_iter()
            .map(|c| to_candidate(cfg, c, true))
            .collect(),
        search_title: r.search_title.clone(),
        search_year: r.search_year,
        matched_at: r.matched_at.map(rfc3339),
    }
}

async fn load_match(s: &AppState, tv: bool, id: i64) -> ApiResult<Match> {
    let sql = if tv {
        concat!("SELECT ", match_cols!(), " FROM shows WHERE id = ?2")
    } else {
        concat!(
            "SELECT ",
            match_cols!(),
            " FROM items WHERE id = ?2 AND kind = 'movie'"
        )
    };
    let row: Option<MatchRow> = sqlx::query_as(sql)
        .bind(db::use_nfo(&s.pool).await?)
        .bind(id)
        .fetch_optional(&s.pool)
        .await?;
    let row = row.ok_or_else(|| {
        ApiError::not_found(format!(
            "{} {id} does not exist.",
            if tv { "Series" } else { "Movie" }
        ))
    })?;
    Ok(to_match(&s.jobs.identify, tv, &row))
}

async fn subject(s: &AppState, tv: bool, id: i64) -> ApiResult<identify::Subject> {
    identify::subject(&s.pool, tv, id).await?.ok_or_else(|| {
        ApiError::not_found(format!(
            "{} {id} does not exist.",
            if tv { "Series" } else { "Movie" }
        ))
    })
}

async fn set_manual(s: &AppState, tv: bool, id: i64, tmdb_id: i64) -> ApiResult<Match> {
    let subj = subject(s, tv, id).await?;
    let c = client(s, subj.library_id).await?;
    // Check it exists (and is the right kind) before changing anything.
    let found = if tv {
        c.tv(tmdb_id).await.map(|_| ())
    } else {
        c.movie(tmdb_id).await.map(|_| ())
    };
    found.map_err(|e| match e {
        tmdb::Error::NotFound => ApiError::new(
            ErrorCode::Unprocessable,
            format!(
                "TMDB has no {} with id {tmdb_id}.",
                if tv { "series" } else { "movie" }
            ),
        ),
        e => provider_error(e),
    })?;
    let candidates: String = sqlx::query_scalar(if tv {
        "SELECT match_candidates FROM shows WHERE id = ?"
    } else {
        "SELECT match_candidates FROM items WHERE id = ?"
    })
    .bind(id)
    .fetch_one(&s.pool)
    .await?;
    let candidates: Vec<Cand> = serde_json::from_str(&candidates).unwrap_or_default();
    let o = identify::Outcome {
        status: "matched",
        source: Some("manual"),
        tmdb_id: Some(tmdb_id),
        score: None,
        candidates: &candidates,
    };
    identify::record_match(&s.pool, &c, &s.jobs.identify, tv, id, &o)
        .await
        .map_err(ident_error)?;
    db::refresh_display(&s.pool, db::use_nfo(&s.pool).await?).await?;
    tracing::info!(tv, id, tmdb_id, "matched by hand");
    load_match(s, tv, id).await
}

async fn unmatch(s: &AppState, tv: bool, id: i64) -> ApiResult<Match> {
    subject(s, tv, id).await?;
    identify::clear_metadata(&s.pool, tv, id).await?;
    sqlx::query(if tv {
        "UPDATE shows SET match_status = 'not_found', match_source = 'manual', tmdb_id = NULL, match_score = NULL, matched_at = NULL WHERE id = ?"
    } else {
        "UPDATE items SET match_status = 'not_found', match_source = 'manual', tmdb_id = NULL, match_score = NULL, matched_at = NULL WHERE id = ?"
    })
    .bind(id)
    .execute(&s.pool)
    .await?;
    db::refresh_display(&s.pool, db::use_nfo(&s.pool).await?).await?;
    load_match(s, tv, id).await
}

async fn reidentify(s: &AppState, tv: bool, id: i64) -> ApiResult<Match> {
    let subj = subject(s, tv, id).await?;
    let c = client(s, subj.library_id).await?;
    identify::identify_one(&s.pool, &c, &s.jobs.identify, tv, &subj)
        .await
        .map_err(ident_error)?;
    db::refresh_display(&s.pool, db::use_nfo(&s.pool).await?).await?;
    load_match(s, tv, id).await
}

async fn search(s: &AppState, tv: bool, id: i64, q: CandidateQuery) -> ApiResult<CandidateList> {
    let subj = subject(s, tv, id).await?;
    let query = q.query.trim();
    if query.is_empty() {
        return Err(ApiError::bad_request("query must not be empty."));
    }
    let c = client(s, subj.library_id).await?;
    let cfg = &s.jobs.identify;
    if let Some(r) = identify::reference(query) {
        return Ok(CandidateList {
            items: by_reference(cfg, &c, tv, r).await?,
        });
    }
    let items: Vec<Candidate> = if tv {
        c.search_tv(query, q.year)
            .await
            .map_err(provider_error)?
            .into_iter()
            .map(|r| tv_candidate(cfg, r))
            .collect()
    } else {
        c.search_movie(query, q.year)
            .await
            .map_err(provider_error)?
            .into_iter()
            .map(|r| movie_candidate(cfg, r))
            .collect()
    };
    Ok(CandidateList { items })
}

fn tv_candidate(cfg: &identify::Config, r: tmdb::TvResult) -> Candidate {
    Candidate {
        poster_url: poster_url(cfg, r.poster_path.as_deref()),
        tmdb_id: r.id,
        year: tmdb::year(&r.first_air_date),
        title: r.name,
        overview: r.overview.filter(|o| !o.is_empty()),
        score: None,
    }
}

fn movie_candidate(cfg: &identify::Config, r: tmdb::MovieResult) -> Candidate {
    Candidate {
        poster_url: poster_url(cfg, r.poster_path.as_deref()),
        tmdb_id: r.id,
        year: tmdb::year(&r.release_date),
        title: r.title,
        overview: r.overview.filter(|o| !o.is_empty()),
        score: None,
    }
}

/// The show or movie an id or link names (none if TMDB doesn't know it).
async fn by_reference(
    cfg: &identify::Config,
    c: &tmdb::Client,
    tv: bool,
    r: identify::Reference,
) -> ApiResult<Vec<Candidate>> {
    use identify::Reference;
    let wrong_kind = || {
        ApiError::new(
            ErrorCode::Unprocessable,
            if tv {
                "That link is to a movie on TMDB; this is a series."
            } else {
                "That link is to a series on TMDB; this is a movie."
            },
        )
    };
    let found = match r {
        Reference::Imdb(id) | Reference::Tvdb(id) => {
            let source = if id.starts_with("tt") {
                "imdb_id"
            } else {
                "tvdb_id"
            };
            let f = c.find(&id, source).await.map_err(provider_error)?;
            if tv {
                if f.tv_results.is_empty() && !f.movie_results.is_empty() {
                    return Err(wrong_kind());
                }
                f.tv_results
                    .into_iter()
                    .map(|r| tv_candidate(cfg, r))
                    .collect()
            } else {
                if f.movie_results.is_empty() && !f.tv_results.is_empty() {
                    return Err(wrong_kind());
                }
                f.movie_results
                    .into_iter()
                    .map(|r| movie_candidate(cfg, r))
                    .collect()
            }
        }
        Reference::Tmdb { tv: Some(t), .. } if t != tv => return Err(wrong_kind()),
        Reference::Tmdb { id, .. } if tv => match c.tv(id).await {
            Ok(d) => vec![tv_candidate(
                cfg,
                tmdb::TvResult {
                    id: d.id,
                    name: d.name,
                    original_name: d.original_name,
                    first_air_date: d.first_air_date,
                    overview: d.overview,
                    poster_path: d.poster_path,
                    popularity: 0.0,
                },
            )],
            Err(tmdb::Error::NotFound) => vec![],
            Err(e) => return Err(provider_error(e)),
        },
        Reference::Tmdb { id, .. } => match c.movie(id).await {
            Ok(d) => vec![movie_candidate(
                cfg,
                tmdb::MovieResult {
                    id: d.id,
                    title: d.title,
                    original_title: d.original_title,
                    release_date: d.release_date,
                    overview: d.overview,
                    poster_path: d.poster_path,
                    popularity: 0.0,
                },
            )],
            Err(tmdb::Error::NotFound) => vec![],
            Err(e) => return Err(provider_error(e)),
        },
    };
    Ok(found)
}

macro_rules! subject_endpoints {
    ($tv:expr, $base:literal, $d_get:literal, $d_set:literal, $d_del:literal, $d_re:literal, $d_search:literal, $get:ident, $get_op:literal, $set:ident, $set_op:literal,
     $del:ident, $del_op:literal, $re:ident, $re_op:literal, $search:ident, $search_op:literal) => {
        #[doc = $d_get]
        #[utoipa::path(
            get, path = concat!("/api/v1/", $base, "/{id}/match"), tag = "identification", operation_id = $get_op,
            security(("bearer" = []), ("cookie" = [])),
            params(("id" = i64, Path)),
            responses(
                (status = 200, body = Match),
                (status = 401, body = Problem, content_type = "application/problem+json"),
                (status = 403, body = Problem, content_type = "application/problem+json"),
                (status = 404, body = Problem, content_type = "application/problem+json"),
            )
        )]
        pub async fn $get(State(s): State<AppState>, _a: AdminUser, Path(id): Path<i64>) -> ApiResult<Json<Match>> {
            Ok(Json(load_match(&s, $tv, id).await?))
        }

        #[doc = $d_set]
        #[utoipa::path(
            put, path = concat!("/api/v1/", $base, "/{id}/match"), tag = "identification", operation_id = $set_op,
            security(("bearer" = []), ("cookie" = [])),
            params(("id" = i64, Path)),
            request_body = SetMatch,
            responses(
                (status = 200, body = Match),
                (status = 401, body = Problem, content_type = "application/problem+json"),
                (status = 403, body = Problem, content_type = "application/problem+json"),
                (status = 404, body = Problem, content_type = "application/problem+json"),
                (status = 409, description = "No TMDB access token is set (`provider_not_configured`)", body = Problem, content_type = "application/problem+json"),
                (status = 422, description = "No such TMDB entry", body = Problem, content_type = "application/problem+json"),
                (status = 502, description = "TMDB unreachable or rejected the token", body = Problem, content_type = "application/problem+json"),
            )
        )]
        pub async fn $set(
            State(s): State<AppState>,
            _a: AdminUser,
            Path(id): Path<i64>,
            Json(b): Json<SetMatch>,
        ) -> ApiResult<Json<Match>> {
            Ok(Json(set_manual(&s, $tv, id, b.tmdb_id).await?))
        }

        #[doc = $d_del]
        #[utoipa::path(
            delete, path = concat!("/api/v1/", $base, "/{id}/match"), tag = "identification", operation_id = $del_op,
            security(("bearer" = []), ("cookie" = [])),
            params(("id" = i64, Path)),
            responses(
                (status = 200, body = Match),
                (status = 401, body = Problem, content_type = "application/problem+json"),
                (status = 403, body = Problem, content_type = "application/problem+json"),
                (status = 404, body = Problem, content_type = "application/problem+json"),
            )
        )]
        pub async fn $del(State(s): State<AppState>, _a: AdminUser, Path(id): Path<i64>) -> ApiResult<Json<Match>> {
            Ok(Json(unmatch(&s, $tv, id).await?))
        }

        #[doc = $d_re]
        #[utoipa::path(
            post, path = concat!("/api/v1/", $base, "/{id}/match/identify"), tag = "identification", operation_id = $re_op,
            security(("bearer" = []), ("cookie" = [])),
            params(("id" = i64, Path)),
            responses(
                (status = 200, body = Match),
                (status = 401, body = Problem, content_type = "application/problem+json"),
                (status = 403, body = Problem, content_type = "application/problem+json"),
                (status = 404, body = Problem, content_type = "application/problem+json"),
                (status = 409, description = "No TMDB access token is set", body = Problem, content_type = "application/problem+json"),
                (status = 502, description = "TMDB unreachable or rejected the token", body = Problem, content_type = "application/problem+json"),
            )
        )]
        pub async fn $re(State(s): State<AppState>, _a: AdminUser, Path(id): Path<i64>) -> ApiResult<Json<Match>> {
            Ok(Json(reidentify(&s, $tv, id).await?))
        }

        #[doc = $d_search]
        #[utoipa::path(
            get, path = concat!("/api/v1/", $base, "/{id}/match/candidates"), tag = "identification", operation_id = $search_op,
            security(("bearer" = []), ("cookie" = [])),
            params(("id" = i64, Path), CandidateQuery),
            responses(
                (status = 200, body = CandidateList),
                (status = 400, body = Problem, content_type = "application/problem+json"),
                (status = 401, body = Problem, content_type = "application/problem+json"),
                (status = 403, body = Problem, content_type = "application/problem+json"),
                (status = 404, body = Problem, content_type = "application/problem+json"),
                (status = 409, description = "No TMDB access token is set", body = Problem, content_type = "application/problem+json"),
                (status = 502, description = "TMDB unreachable or rejected the token", body = Problem, content_type = "application/problem+json"),
            )
        )]
        pub async fn $search(
            State(s): State<AppState>,
            _a: AdminUser,
            Path(id): Path<i64>,
            Query(q): Query<CandidateQuery>,
        ) -> ApiResult<Json<CandidateList>> {
            Ok(Json(search(&s, $tv, id, q).await?))
        }
    };
}

subject_endpoints!(
    true,
    "series",
    "What a series is matched to on TMDB, and the alternatives considered.",
    "Match a series to a TMDB entry by hand, and fetch its metadata. Automatic identification leaves it alone afterwards.",
    "Remove a series' match: forget fetched metadata and artwork, and show what the files say. Automatic identification leaves it alone afterwards.",
    "Identify a series automatically again, now.",
    "Search TMDB for a series, to pick a match by hand.",
    get_series_match,
    "getSeriesMatch",
    set_series_match,
    "setSeriesMatch",
    delete_series_match,
    "deleteSeriesMatch",
    identify_series,
    "identifySeries",
    search_series_candidates,
    "searchSeriesCandidates"
);
subject_endpoints!(
    false,
    "movies",
    "What a movie is matched to on TMDB, and the alternatives considered.",
    "Match a movie to a TMDB entry by hand, and fetch its metadata. Automatic identification leaves it alone afterwards.",
    "Remove a movie's match: forget fetched metadata and artwork, and show what the files say. Automatic identification leaves it alone afterwards.",
    "Identify a movie automatically again, now.",
    "Search TMDB for a movie, to pick a match by hand.",
    get_movie_match,
    "getMovieMatch",
    set_movie_match,
    "setMovieMatch",
    delete_movie_match,
    "deleteMovieMatch",
    identify_movie,
    "identifyMovie",
    search_movie_candidates,
    "searchMovieCandidates"
);

/// Series and movies with their matches, e.g. those waiting for review. Series first, then
/// movies, each by title.
#[utoipa::path(
    get, path = "/api/v1/matches", tag = "identification", operation_id = "listMatches",
    security(("bearer" = []), ("cookie" = [])),
    params(MatchQuery, PageQuery),
    responses(
        (status = 200, body = MatchPage),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn list_matches(
    State(s): State<AppState>,
    _a: AdminUser,
    Query(m): Query<MatchQuery>,
    Query(q): Query<PageQuery>,
) -> ApiResult<Json<MatchPage>> {
    let p = q.params()?;
    let status = m.status.map(|s| s.as_db());
    let use_nfo = db::use_nfo(&s.pool).await?;
    // ?1 use_nfo, ?2 status, ?3 library
    let filter = "(?2 IS NULL OR match_status = ?2) AND (?3 IS NULL OR library_id = ?3)";
    let sql = format!(
        "SELECT * FROM (
           SELECT 0 AS tv_order, {cols} FROM shows WHERE {filter} AND EXISTS (SELECT 1 FROM items WHERE show_id = shows.id)
           UNION ALL
           SELECT 1, {cols} FROM items WHERE kind = 'movie' AND {filter})
         ORDER BY tv_order, title COLLATE NOCASE LIMIT ?4 OFFSET ?5",
        cols = match_cols!(),
    );
    let raw = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(use_nfo)
        .bind(status)
        .bind(m.library_id)
        .bind(p.limit)
        .bind(p.offset)
        .fetch_all(&s.pool)
        .await?;
    let mut items = vec![];
    for r in raw {
        use sqlx::{FromRow, Row};
        let tv = r.get::<i64, _>("tv_order") == 0;
        let row = MatchRow::from_row(&r)?;
        items.push(MatchEntry {
            kind: if tv {
                SubjectKind::Series
            } else {
                SubjectKind::Movie
            },
            id: row.id,
            library_id: row.library_id,
            title: row.title.clone(),
            matching: to_match(&s.jobs.identify, tv, &row),
        });
    }
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT (SELECT COUNT(*) FROM shows WHERE {filter} AND EXISTS (SELECT 1 FROM items WHERE show_id = shows.id))
              + (SELECT COUNT(*) FROM items WHERE kind = 'movie' AND {filter})"
    )))
    .bind(use_nfo)
    .bind(status)
    .bind(m.library_id)
    .fetch_one(&s.pool)
    .await?;
    Ok(Json(MatchPage { items, total }))
}

/// How many series and movies are matched, waiting for review, and so on.
#[utoipa::path(
    get, path = "/api/v1/matches/summary", tag = "identification", operation_id = "getMatchSummary",
    security(("bearer" = []), ("cookie" = [])),
    responses(
        (status = 200, body = MatchSummary),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn match_summary(
    State(s): State<AppState>,
    _a: AdminUser,
) -> ApiResult<Json<MatchSummary>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT match_status, COUNT(*) FROM (
           SELECT match_status FROM shows WHERE EXISTS (SELECT 1 FROM items WHERE show_id = shows.id)
           UNION ALL SELECT match_status FROM items WHERE kind = 'movie')
         GROUP BY match_status",
    )
    .fetch_all(&s.pool)
    .await?;
    let n = |k: &str| rows.iter().find(|(s, _)| s == k).map_or(0, |(_, n)| *n);
    Ok(Json(MatchSummary {
        pending: n("pending"),
        matched: n("matched"),
        review: n("review"),
        not_found: n("not_found"),
        provider_configured: identify::client(&s.pool, &s.jobs.identify, None)
            .await?
            .is_some(),
    }))
}

/// Identify a library's series or movies on TMDB and fetch their metadata.
///
/// New and unmatched items are identified; matched series get metadata for new episodes. Scans
/// queue this automatically once a TMDB access token is set. If identification of this library
/// is already queued or running, that job is returned instead.
#[utoipa::path(
    post, path = "/api/v1/libraries/{id}/identify", tag = "identification", operation_id = "identifyLibrary",
    security(("bearer" = []), ("cookie" = [])),
    params(("id" = i64, Path, description = "Library id")),
    request_body = IdentifyRequest,
    responses(
        (status = 202, body = super::jobs::Job, description = "Queued; follow it at the `Location` header"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
        (status = 403, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "No TMDB access token is set (`provider_not_configured`)", body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn identify_library(
    State(s): State<AppState>,
    _a: AdminUser,
    Path(id): Path<i64>,
    body: Option<Json<IdentifyRequest>>,
) -> ApiResult<Response> {
    db::library(&s.pool, id, Access::ALL)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("Library {id} does not exist.")))?;
    client(&s, Some(id)).await?;
    let refresh = body.is_some_and(|b| b.refresh);
    let job = s.jobs.enqueue_identify(id, "manual", refresh).await?;
    let location = format!("/api/v1/system/jobs/{}", job.id);
    let mut resp = (StatusCode::ACCEPTED, Json(job_response(&s, job).await?)).into_response();
    resp.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(&location).map_err(anyhow::Error::from)?,
    );
    Ok(resp)
}
