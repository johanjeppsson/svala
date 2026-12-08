//! A small client for The Movie Database (TMDB) API v3: search, details, seasons and lookups by
//! other providers' ids. Authenticates with an API Read Access Token (Bearer).

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

pub const DEFAULT_API: &str = "https://api.themoviedb.org/3";
pub const DEFAULT_IMAGES: &str = "https://image.tmdb.org/t/p";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no TMDB access token is set")]
    NoToken,
    #[error("TMDB rejected the access token")]
    BadToken,
    #[error("not found on TMDB")]
    NotFound,
    #[error("TMDB request failed: {0}")]
    Http(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Where to reach TMDB (overridable for tests).
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub api: String,
    pub images: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            api: DEFAULT_API.into(),
            images: DEFAULT_IMAGES.into(),
        }
    }
}

pub struct Client {
    http: reqwest::Client,
    pub endpoints: Endpoints,
    token: String,
    language: String,
    /// TMDB allows roughly 40 requests a second; stay well below.
    permits: Semaphore,
}

#[derive(Debug, Clone, Deserialize)]
struct Page<T> {
    #[serde(default = "Vec::new")]
    results: Vec<T>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TvResult {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub original_name: Option<String>,
    #[serde(default)]
    pub first_air_date: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub poster_path: Option<String>,
    #[serde(default)]
    pub popularity: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MovieResult {
    pub id: i64,
    pub title: String,
    #[serde(default)]
    pub original_title: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub poster_path: Option<String>,
    #[serde(default)]
    pub popularity: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Genre {
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ExternalIds {
    #[serde(default)]
    pub imdb_id: Option<String>,
    #[serde(default)]
    pub tvdb_id: Option<i64>,
}

/// A show's age ratings per country (`content_ratings`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ContentRatings {
    #[serde(default)]
    pub results: Vec<ContentRating>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ContentRating {
    pub iso_3166_1: String,
    #[serde(default)]
    pub rating: String,
}

/// A movie's releases per country, with their age ratings (`release_dates`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ReleaseDates {
    #[serde(default)]
    pub results: Vec<CountryReleases>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CountryReleases {
    pub iso_3166_1: String,
    #[serde(default)]
    pub release_dates: Vec<Release>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Release {
    #[serde(default)]
    pub certification: String,
}

/// The age rating for `country`, else the US one: the first non-empty of each, with the country
/// it is from.
fn pick_rating<'a>(
    country: &str,
    ratings: impl Iterator<Item = (&'a str, &'a str)> + Clone,
) -> Option<(String, String)> {
    [country, "US"].iter().find_map(|c| {
        ratings
            .clone()
            .find(|(rc, r)| rc.eq_ignore_ascii_case(c) && !r.trim().is_empty())
            .map(|(_, r)| (c.to_ascii_uppercase(), r.trim().to_owned()))
    })
}

/// The youngest age a rating allows, from any country's system: `Btl`, `G`, `TV-Y` → 0,
/// `7`, `Från 7 år`, `TV-Y7` → 7, `PG-13` → 13, `R`, `TV-MA` → 17. None if unknown.
pub fn age_of(rating: &str) -> Option<i64> {
    let r = rating.trim().to_lowercase();
    match r.as_str() {
        "btl" | "g" | "tv-y" | "tv-g" | "u" | "l" | "al" | "all" | "e" => return Some(0),
        "pg" => return Some(8),
        "tv-pg" => return Some(10),
        "r" | "tv-ma" => return Some(17),
        _ => {}
    }
    let digits: String = r
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok().filter(|a| *a <= 21)
}

/// An age rating as stored: the label to show and the age it allows.
#[derive(Debug, Clone, PartialEq)]
pub struct AgeRating {
    /// As the library's country writes it (`7`, `Btl`, `PG-13`). A rating that had to come from
    /// the US is rewritten as an age (`TV-Y7` → `7`, `TV-Y` → `Btl` in Sweden), so one library
    /// doesn't mix systems.
    pub label: String,
    pub age: Option<i64>,
}

fn age_rating(country: &str, found: Option<(String, String)>) -> Option<AgeRating> {
    let (from, label) = found?;
    let age = age_of(&label);
    let label = match age {
        _ if from.eq_ignore_ascii_case(country) => label,
        Some(0) if country.eq_ignore_ascii_case("SE") => "Btl".into(),
        Some(0) => "All".into(),
        Some(a) => a.to_string(),
        None => label,
    };
    Some(AgeRating { label, age })
}

/// Other titles a show or movie is known by (`results` for shows, `titles` for movies).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AlternativeTitles {
    #[serde(default, alias = "results")]
    pub titles: Vec<AlternativeTitle>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AlternativeTitle {
    pub title: String,
}

impl AlternativeTitles {
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.titles.iter().map(|t| t.title.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SeasonSummary {
    pub season_number: i64,
    #[serde(default)]
    pub episode_count: i64,
    #[serde(default)]
    pub poster_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TvDetails {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub original_name: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub first_air_date: Option<String>,
    #[serde(default)]
    pub genres: Vec<Genre>,
    #[serde(default)]
    pub vote_average: Option<f64>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub poster_path: Option<String>,
    #[serde(default)]
    pub backdrop_path: Option<String>,
    #[serde(default)]
    pub seasons: Vec<SeasonSummary>,
    #[serde(default)]
    pub external_ids: ExternalIds,
    #[serde(default)]
    pub alternative_titles: AlternativeTitles,
    #[serde(default)]
    pub content_ratings: ContentRatings,
}

impl TvDetails {
    /// The age rating in `country` (e.g. `SE`), else in the US.
    pub fn age_rating(&self, country: &str) -> Option<AgeRating> {
        let all = self
            .content_ratings
            .results
            .iter()
            .map(|r| (r.iso_3166_1.as_str(), r.rating.as_str()));
        age_rating(country, pick_rating(country, all))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Episode {
    pub episode_number: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub air_date: Option<String>,
    #[serde(default)]
    pub still_path: Option<String>,
    #[serde(default)]
    pub vote_average: Option<f64>,
    #[serde(default)]
    pub runtime: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Season {
    pub season_number: i64,
    #[serde(default)]
    pub episodes: Vec<Episode>,
    #[serde(default)]
    pub poster_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MovieDetails {
    pub id: i64,
    pub title: String,
    #[serde(default)]
    pub original_title: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub runtime: Option<i64>,
    #[serde(default)]
    pub genres: Vec<Genre>,
    #[serde(default)]
    pub vote_average: Option<f64>,
    #[serde(default)]
    pub poster_path: Option<String>,
    #[serde(default)]
    pub backdrop_path: Option<String>,
    #[serde(default)]
    pub imdb_id: Option<String>,
    #[serde(default)]
    pub alternative_titles: AlternativeTitles,
    #[serde(default)]
    pub release_dates: ReleaseDates,
}

impl MovieDetails {
    /// The age rating in `country` (e.g. `SE`), else in the US.
    pub fn age_rating(&self, country: &str) -> Option<AgeRating> {
        let all = self.release_dates.results.iter().flat_map(|c| {
            c.release_dates
                .iter()
                .map(|r| (c.iso_3166_1.as_str(), r.certification.as_str()))
        });
        age_rating(country, pick_rating(country, all))
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FindResults {
    #[serde(default)]
    pub tv_results: Vec<TvResult>,
    #[serde(default)]
    pub movie_results: Vec<MovieResult>,
}

/// The year of a TMDB date ("2021-12-19").
pub fn year(date: &Option<String>) -> Option<i64> {
    date.as_deref()?.get(..4)?.parse().ok()
}

impl Client {
    pub fn new(endpoints: Endpoints, token: &str, language: &str) -> Result<Self> {
        if token.trim().is_empty() {
            return Err(Error::NoToken);
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(concat!("Svala/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| Error::Http(e.to_string()))?;
        Ok(Client {
            http,
            endpoints,
            token: token.trim().to_owned(),
            language: language.to_owned(),
            permits: Semaphore::new(4),
        })
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T> {
        let _permit = self
            .permits
            .acquire()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let url = format!("{}{path}", self.endpoints.api);
        let mut attempt = 0;
        loop {
            let resp = self
                .http
                .get(&url)
                .bearer_auth(&self.token)
                .query(&[("language", self.language.as_str())])
                .query(query)
                .send()
                .await
                .map_err(|e| Error::Http(e.to_string()))?;
            match resp.status().as_u16() {
                200..=299 => {
                    return resp
                        .json()
                        .await
                        .map_err(|e| Error::Http(format!("{path}: {e}")));
                }
                401 => return Err(Error::BadToken),
                404 => return Err(Error::NotFound),
                429 | 500..=599 if attempt < 3 => {
                    attempt += 1;
                    let wait = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok()?.parse().ok())
                        .unwrap_or(attempt * 2);
                    tokio::time::sleep(Duration::from_secs(wait.min(30))).await;
                }
                s => return Err(Error::Http(format!("{path}: HTTP {s}"))),
            }
        }
    }

    /// The country whose age ratings to show: the region of the language (`sv-SE` → `SE`),
    /// else the US.
    pub fn country(&self) -> &str {
        self.language
            .split_once('-')
            .map(|(_, c)| c)
            .filter(|c| c.len() == 2)
            .unwrap_or("US")
    }

    /// Checks that the token works.
    pub async fn check(&self) -> Result<()> {
        self.get::<serde_json::Value>("/configuration", &[])
            .await
            .map(|_| ())
    }

    pub async fn search_tv(&self, query: &str, year: Option<i64>) -> Result<Vec<TvResult>> {
        let mut q = vec![("query", query.to_owned())];
        if let Some(y) = year {
            q.push(("first_air_date_year", y.to_string()));
        }
        Ok(self.get::<Page<TvResult>>("/search/tv", &q).await?.results)
    }

    pub async fn search_movie(&self, query: &str, year: Option<i64>) -> Result<Vec<MovieResult>> {
        let mut q = vec![("query", query.to_owned())];
        if let Some(y) = year {
            q.push(("year", y.to_string()));
        }
        Ok(self
            .get::<Page<MovieResult>>("/search/movie", &q)
            .await?
            .results)
    }

    pub async fn tv(&self, id: i64) -> Result<TvDetails> {
        self.get(
            &format!("/tv/{id}"),
            &[(
                "append_to_response",
                "external_ids,alternative_titles,content_ratings".into(),
            )],
        )
        .await
    }

    pub async fn season(&self, tv_id: i64, season: i64) -> Result<Season> {
        self.get(&format!("/tv/{tv_id}/season/{season}"), &[]).await
    }

    pub async fn movie(&self, id: i64) -> Result<MovieDetails> {
        self.get(
            &format!("/movie/{id}"),
            &[(
                "append_to_response",
                "alternative_titles,release_dates".into(),
            )],
        )
        .await
    }

    /// Looks up by another provider's id: `source` is `imdb_id` or `tvdb_id`.
    pub async fn find(&self, external_id: &str, source: &str) -> Result<FindResults> {
        self.get(
            &format!("/find/{external_id}"),
            &[("external_source", source.into())],
        )
        .await
    }

    /// Full URL of an image at a TMDB size such as `w780` or `original`.
    pub fn image_url(&self, size: &str, path: &str) -> String {
        format!("{}/{size}{path}", self.endpoints.images)
    }

    /// Downloads an image.
    pub async fn download(&self, url: &str) -> Result<Vec<u8>> {
        let _permit = self
            .permits
            .acquire()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| Error::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::Http(format!("{url}: HTTP {}", resp.status())));
        }
        Ok(resp
            .bytes()
            .await
            .map_err(|e| Error::Http(e.to_string()))?
            .to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn age_rating_prefers_the_country_then_the_us() {
        let r = [("US", "TV-Y7"), ("SE", ""), ("SE", "7"), ("DE", "6")];
        let pick = |c: &str, r: &[(&'static str, &'static str)]| {
            age_rating(c, pick_rating(c, r.iter().copied())).map(|a| (a.label, a.age))
        };
        assert_eq!(pick("SE", &r), Some(("7".into(), Some(7))));
        // From the US for a Swedish library: written as an age, the Swedish way.
        assert_eq!(pick("SE", &[("US", "TV-Y")]), Some(("Btl".into(), Some(0))));
        assert_eq!(pick("NO", &r), Some(("7".into(), Some(7))));
        assert_eq!(pick("US", &r), Some(("TV-Y7".into(), Some(7))));
        assert_eq!(pick("NO", &[("DE", "6")]), None);
    }

    #[test]
    fn ages_from_any_system() {
        for (r, age) in [
            ("Btl", Some(0)),
            ("Från 15 år", Some(15)),
            ("11", Some(11)),
            ("PG-13", Some(13)),
            ("TV-MA", Some(17)),
            ("G", Some(0)),
            ("NR", None),
        ] {
            assert_eq!(age_of(r), age, "{r}");
        }
    }
}
