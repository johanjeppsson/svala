//! Identification: matching shows and movies to TMDB from what the files say, then fetching
//! their metadata (titles, plots, episode names, artwork).
//!
//! Works from file and folder names alone. Provider ids (from names, or NFO files when enabled)
//! short-cut the search when present. Searches try several title variants; candidates are scored
//! on name similarity and year, plus how well the episodes on disk fit a show's seasons, or how
//! the runtime fits a movie's. Confident matches with a clear margin are applied; others wait in
//! the review queue.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::Ordering;

use anyhow::Result;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tracing::{info, warn};

use crate::accounts::now;
use crate::scan::{Cancelled, ScanCtl};
use crate::tmdb::{self, Client};

/// A candidate scoring at least this, and `MARGIN` above the next, is applied automatically.
pub const ACCEPT: f64 = 0.8;
pub const MARGIN: f64 = 0.08;
/// Below this nothing is worth suggesting.
pub const SUGGEST: f64 = 0.45;
/// When a search finds a single result, it's accepted at this lower score.
pub const ACCEPT_LONE: f64 = 0.7;

/// Settings: TMDB API Read Access Token, and the language for titles and plots.
pub const SETTING_TOKEN: &str = "tmdb_token";
pub const SETTING_LANGUAGE: &str = "metadata_language";
pub const DEFAULT_LANGUAGE: &str = "en-US";

// ---- Matching (pure)

/// Lower case, `&` → "and", apostrophes dropped, other punctuation as spaces, leading "the" dropped.
pub fn normalize(s: &str) -> String {
    let s = s
        .to_lowercase()
        .replace('&', " and ")
        .replace(['\'', '’', '`'], "");
    let words: Vec<&str> = s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let words = match words.as_slice() {
        ["the", rest @ ..] if !rest.is_empty() => rest,
        w => w,
    };
    words.join(" ")
}

/// Words that don't tell titles apart ("The Fire Within: A Requiem for …").
const MINOR_WORDS: &[&str] = &["a", "an", "and", "the", "of", "in", "on", "to", "for"];

/// How alike two titles are, 0–1. A title also matches the part before a subtitle
/// ("Harbour 2" ~ "Harbour 2: Lost at Sea"), slightly discounted.
pub fn similarity(a: &str, b: &str) -> f64 {
    let main = |s: &str| {
        s.split_once(':')
            .or_else(|| s.split_once(" - "))
            .map(|(m, _)| m.to_owned())
    };
    let mut best = similarity_whole(a, b);
    if let Some(m) = main(b) {
        best = best.max(0.95 * similarity_whole(a, &m));
    }
    if let Some(m) = main(a) {
        best = best.max(0.95 * similarity_whole(&m, b));
    }
    best
}

/// The numbers in a normalized title ("toy story 2" → {"2"}).
fn numbers(s: &str) -> BTreeSet<String> {
    s.split(' ')
        .filter(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit()))
        .map(|w| w.trim_start_matches('0').to_owned())
        .collect()
}

fn similarity_whole(a: &str, b: &str) -> f64 {
    let (a, b) = (normalize(a), normalize(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let sorted = |s: &str| {
        let mut w: Vec<&str> = s.split(' ').collect();
        w.sort_unstable();
        w.join(" ")
    };
    let core = |s: &str| {
        s.split(' ')
            .filter(|w| !MINOR_WORDS.contains(w))
            .collect::<Vec<_>>()
            .join(" ")
    };
    // Word order and small words matter a little ("Harbour of Ice" is not "Ice Harbour").
    let mut sim = strsim::normalized_levenshtein(&a, &b)
        .max(0.9 * strsim::normalized_levenshtein(&sorted(&a), &sorted(&b)));
    let (ca, cb) = (core(&a), core(&b));
    if !ca.is_empty() && !cb.is_empty() {
        sim = sim.max(0.95 * strsim::normalized_levenshtein(&ca, &cb));
    }
    // Sequels: "Harbour 2" is not "Harbour 3", however alike the rest is.
    let (na, nb) = (numbers(&a), numbers(&b));
    if na != nb {
        // Different numbers: another part. A number on one side only: probably a sequel.
        sim *= if na.is_empty() || nb.is_empty() {
            0.8
        } else {
            0.6
        };
    }
    sim
}

/// Search queries to try, best first: the title, without punctuation, then with words dropped
/// from the end (finds misspelled or abbreviated titles among a broader set of results).
pub fn query_variants(title: &str) -> Vec<String> {
    let mut out = vec![title.trim().to_owned()];
    let plain = normalize(title);
    out.push(plain.clone());
    let words: Vec<&str> = plain.split(' ').collect();
    for drop in 1..=2 {
        if words.len() > drop && words.len() - drop >= 2 {
            out.push(words[..words.len() - drop].join(" "));
        }
    }
    let mut seen = BTreeSet::new();
    out.retain(|q| !q.is_empty() && seen.insert(q.to_lowercase()));
    out
}

/// Share of the episodes on disk (specials aside) that exist in these seasons.
pub fn structure_fit(episodes: &[(i64, i64)], seasons: &[tmdb::SeasonSummary]) -> f64 {
    let counts: HashMap<i64, i64> = seasons
        .iter()
        .map(|s| (s.season_number, s.episode_count))
        .collect();
    let relevant: Vec<_> = episodes.iter().filter(|(s, _)| *s > 0).collect();
    if relevant.is_empty() {
        return 0.5;
    }
    let fits = relevant
        .iter()
        .filter(|(s, e)| counts.get(s).is_some_and(|n| e <= n))
        .count();
    fits as f64 / relevant.len() as f64
}

/// `close[d]` when the years are `d` apart, `off` beyond that, nothing without a local year.
/// "Episode 3", "Avsnitt 3": a number standing in for a title.
fn placeholder_title(t: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:episode|avsnitt|afsnit|jakso|folge|épisode|episodio|aflevering|odcinek|ep)\.?\s*\d+$")
            .unwrap()
    });
    RE.is_match(t.trim())
}

/// Share of the local episode titles (season, title) found among a season's episode names
/// (`theirs`: season → names), in any order. `None` when there's too little to compare: fewer
/// than three titles on either side.
pub fn titles_fit(local: &[(i64, String)], theirs: &HashMap<i64, Vec<String>>) -> Option<f64> {
    let relevant: Vec<&(i64, String)> = local
        .iter()
        .filter(|(s, _)| theirs.get(s).is_some_and(|n| n.len() >= 3))
        .collect();
    if relevant.len() < 3 {
        return None;
    }
    let found = relevant
        .iter()
        .filter(|(s, t)| theirs[s].iter().any(|n| similarity(t, n) >= 0.75))
        .count();
    Some(found as f64 / relevant.len() as f64)
}

/// Episode names of up to two seasons of a show, those most of the local titles are in.
async fn season_titles(
    c: &Client,
    tv_id: i64,
    local: &[(i64, String)],
) -> HashMap<i64, Vec<String>> {
    let mut per_season: BTreeMap<i64, usize> = BTreeMap::new();
    for (s, _) in local {
        *per_season.entry(*s).or_default() += 1;
    }
    let mut seasons: Vec<(i64, usize)> = per_season.into_iter().collect();
    seasons.sort_by_key(|(s, n)| (std::cmp::Reverse(*n), *s));
    let mut out = HashMap::new();
    for (season, _) in seasons.into_iter().take(2) {
        if let Ok(se) = c.season(tv_id, season).await {
            let names: Vec<String> = se
                .episodes
                .into_iter()
                .filter_map(|e| e.name)
                .filter(|n| !placeholder_title(n))
                .collect();
            out.insert(season, names);
        }
    }
    out
}

fn year_adjust(local: Option<i64>, theirs: Option<i64>, close: &[f64], off: f64) -> f64 {
    match (local, theirs) {
        (Some(a), Some(b)) => close
            .get((a - b).unsigned_abs() as usize)
            .copied()
            .unwrap_or(off),
        (Some(_), None) => off,
        (None, _) => 0.0,
    }
}

/// A possible match, with how well it fits.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Candidate {
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    /// TMDB image path (e.g. `/abc.jpg`).
    pub poster_path: Option<String>,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Match(i64, f64),
    Review,
    NotFound,
}

/// Applies the thresholds to candidates sorted best first.
pub fn decide(sorted: &[Candidate]) -> Decision {
    match sorted {
        [] => Decision::NotFound,
        [best, rest @ ..] => {
            // Rounded like the scores: 0.96 − 0.88 is 0.08.
            let margin =
                ((best.score - rest.first().map_or(0.0, |c| c.score)) * 100.0).round() / 100.0;
            let accept = if rest.is_empty() { ACCEPT_LONE } else { ACCEPT };
            if best.score >= accept && margin >= MARGIN {
                Decision::Match(best.tmdb_id, best.score)
            } else if best.score >= SUGGEST {
                Decision::Review
            } else {
                Decision::NotFound
            }
        }
    }
}

fn sort_candidates(c: &mut Vec<Candidate>) {
    // Two decimals, as shown: 0.7 + 0.1 is 0.8, not 0.79999….
    for x in c.iter_mut() {
        x.score = (x.score * 100.0).round() / 100.0;
    }
    c.sort_by(|a, b| b.score.total_cmp(&a.score));
    c.truncate(8);
}

/// What we know locally about a show.
#[derive(Debug, Clone)]
pub struct LocalShow {
    pub title: String,
    pub year: Option<i64>,
    /// (season, episode) of each episode on disk.
    pub episodes: Vec<(i64, i64)>,
    /// (season, title) of episodes whose file names carry a title.
    pub episode_titles: Vec<(i64, String)>,
}

/// What we know locally about a movie.
#[derive(Debug, Clone)]
pub struct LocalMovie {
    pub title: String,
    pub year: Option<i64>,
    pub duration_minutes: Option<f64>,
}

/// Searches TMDB for a show and scores the results.
pub async fn search_show(c: &Client, local: &LocalShow) -> tmdb::Result<Vec<Candidate>> {
    let mut results: Vec<(tmdb::TvResult, f64, bool)> = vec![];
    for (i, q) in query_variants(&local.title).into_iter().enumerate() {
        for r in c.search_tv(&q, None).await? {
            if results.iter().any(|(x, _, _)| x.id == r.id) {
                continue;
            }
            let name = similarity(&local.title, &r.name).max(
                r.original_name
                    .as_deref()
                    .map_or(0.0, |o| similarity(&local.title, o)),
            );
            let first = i == 0 && results.is_empty();
            results.push((r, name, first));
        }
        if results.iter().any(|(_, n, _)| *n >= 0.95) {
            break;
        }
    }
    // Name and year narrow it down; the episode structure decides among the best few.
    results.sort_by(|a, b| b.1.total_cmp(&a.1));
    results.truncate(10);
    let mut out = vec![];
    for (i, (r, mut name, first)) in results.into_iter().enumerate() {
        let year = tmdb::year(&r.first_air_date);
        let mut structure = 0.0;
        let mut titles = None;
        if i < 4
            && name >= 0.25
            && let Ok(d) = c.tv(r.id).await
        {
            structure = structure_fit(&local.episodes, &d.seasons);
            name = best_alternative(name, &local.title, &d.name, &d.alternative_titles);
            if local.episode_titles.len() >= 3 && name >= 0.4 {
                let theirs = season_titles(c, r.id, &local.episode_titles).await;
                titles = titles_fit(&local.episode_titles, &theirs);
            }
        }
        let fit =
            year_adjust(local.year, year, &[0.1, 0.03], -0.15) + if first { 0.05 } else { 0.0 };
        // Episode titles in the file names tell same-named shows apart. Only as a bonus: files
        // often carry titles in another language, or of another cut, than TMDB's.
        let score = 0.6 * name + 0.3 * structure + fit + 0.2 * titles.unwrap_or(0.0);
        out.push(Candidate {
            tmdb_id: r.id,
            title: r.name,
            year,
            overview: r.overview.filter(|o| !o.is_empty()),
            poster_path: r.poster_path,
            score: score.clamp(0.0, 1.0),
        });
    }
    sort_candidates(&mut out);
    Ok(out)
}

/// Searches TMDB for a movie and scores the results.
pub async fn search_movie(c: &Client, local: &LocalMovie) -> tmdb::Result<Vec<Candidate>> {
    let mut results: Vec<(tmdb::MovieResult, f64, bool)> = vec![];
    for (i, q) in query_variants(&local.title).into_iter().enumerate() {
        for r in c.search_movie(&q, None).await? {
            if results.iter().any(|(x, _, _)| x.id == r.id) {
                continue;
            }
            let name = similarity(&local.title, &r.title).max(
                r.original_title
                    .as_deref()
                    .map_or(0.0, |o| similarity(&local.title, o)),
            );
            let first = i == 0 && results.is_empty();
            results.push((r, name, first));
        }
        if results.iter().any(|(_, n, _)| *n >= 0.95) {
            break;
        }
    }
    results.sort_by(|a, b| b.1.total_cmp(&a.1));
    results.truncate(10);
    let mut out = vec![];
    for (i, (r, mut name, first)) in results.into_iter().enumerate() {
        let year = tmdb::year(&r.release_date);
        // Details (other titles, runtime) are only worth a request for the best few. Runtime
        // tells remakes and same-named films apart.
        let mut runtime = 0.0;
        if i < 3
            && name >= 0.25
            && let Ok(m) = c.movie(r.id).await
        {
            name = best_alternative(name, &local.title, &m.title, &m.alternative_titles);
            if let (Some(d), Some(rt)) = (local.duration_minutes, m.runtime.filter(|r| *r > 0)) {
                let diff = (rt as f64 - d).abs();
                if diff <= (d * 0.05).max(5.0) {
                    runtime = 0.1;
                } else if diff > d * 0.2 {
                    runtime = -0.1;
                }
            }
        }
        // Festival premieres and wide releases are often a year or two apart.
        let score = 0.7 * name
            + year_adjust(local.year, year, &[0.2, 0.1, 0.0], -0.25)
            + runtime
            + if first { 0.05 } else { 0.0 };
        out.push(Candidate {
            tmdb_id: r.id,
            title: r.title,
            year,
            overview: r.overview.filter(|o| !o.is_empty()),
            poster_path: r.poster_path,
            score: score.clamp(0.0, 1.0),
        });
    }
    sort_candidates(&mut out);
    Ok(out)
}

/// The name similarity, raised if one of the other titles fits better (e.g. "Precinct 99" for
/// "Precinct Ninety-Nine").
/// Alternative titles without the main title's sequel number are ignored: TMDB lists e.g. the
/// first film's title among a sequel's.
fn best_alternative(
    name: f64,
    local: &str,
    main: &str,
    alternatives: &tmdb::AlternativeTitles,
) -> f64 {
    let wanted = numbers(&normalize(main));
    alternatives
        .iter()
        .filter(|t| numbers(&normalize(t)) == wanted)
        .map(|t| similarity(local, t))
        .fold(name, f64::max)
}

/// A show's or movie's TMDB id from provider ids we already have (names, or NFO when enabled).
pub async fn from_ids(
    c: &Client,
    ids: &BTreeMap<String, String>,
    tv: bool,
) -> tmdb::Result<Option<i64>> {
    if let Some(id) = ids.get("tmdb").and_then(|i| i.parse::<i64>().ok()) {
        let exists = if tv {
            c.tv(id).await.map(|_| ())
        } else {
            c.movie(id).await.map(|_| ())
        };
        match exists {
            Ok(()) => return Ok(Some(id)),
            Err(tmdb::Error::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    for (key, source) in [("imdb", "imdb_id"), ("tvdb", "tvdb_id")] {
        if let Some(ext) = ids.get(key) {
            let found = c.find(ext, source).await?;
            let id = if tv {
                found.tv_results.first().map(|r| r.id)
            } else {
                found.movie_results.first().map(|r| r.id)
            };
            if id.is_some() {
                return Ok(id);
            }
        }
    }
    Ok(None)
}

// ---- Applying matches (database)

/// What TMDB says about a show or movie, stored as JSON in `meta`; display values are taken from
/// it first (see `db::refresh_display`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Meta {
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub overview: Option<String>,
    pub year: Option<i64>,
    /// Release or first air date, `YYYY-MM-DD`.
    pub premiere_date: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    /// TMDB user rating, 0–10.
    pub rating: Option<f64>,
    /// Age rating in the library's country (else the US), as given, e.g. `7`, `Btl`, `PG-13`.
    /// Always stored (as null when unknown), so metadata fetched before it existed can be told
    /// apart and fetched again.
    pub certification: Option<String>,
    /// The youngest age the age rating allows (`7` for `Från 7 år`, `0` for `Btl`), for profiles
    /// with an age limit. Always stored, like `certification`.
    pub age: Option<i64>,
    /// Provider ids, e.g. {"tmdb": "1", "imdb": "tt1"}.
    #[serde(default)]
    pub ids: BTreeMap<String, String>,
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.filter(|x| !x.trim().is_empty())
}

/// Where downloaded artwork goes, and TMDB's endpoints.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub endpoints: tmdb::Endpoints,
    /// None: don't download artwork (tests without a cache).
    pub artwork_dir: Option<PathBuf>,
}

/// A TMDB client from the saved settings, or None if no token is set.
/// A show or movie named by id instead of title, e.g. pasted from IMDb or TMDB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reference {
    /// IMDb id (`tt…`), from an id or an imdb.com link.
    Imdb(String),
    /// TVDB id, written `tvdb:123`.
    Tvdb(String),
    /// TMDB id, from a themoviedb.org link (which says whether it's a show) or `tmdb:123`.
    Tmdb { tv: Option<bool>, id: i64 },
}

/// Recognises an id or link in a search box. Plain numbers are titles ("1917"), not ids.
pub fn reference(q: &str) -> Option<Reference> {
    static IMDB: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])(tt\d{6,10})(?:$|[^0-9])").unwrap());
    static TMDB_URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)themoviedb\.org/(tv|movie)/(\d+)").unwrap());
    static PREFIXED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^\s*(tmdb|tvdb)(?:id)?\s*[:=-]\s*(\d+)\s*$").unwrap());
    let q = q.trim();
    if let Some(c) = TMDB_URL.captures(q) {
        return Some(Reference::Tmdb {
            tv: Some(c[1].eq_ignore_ascii_case("tv")),
            id: c[2].parse().ok()?,
        });
    }
    if let Some(c) = IMDB.captures(q) {
        return Some(Reference::Imdb(c[1].to_lowercase()));
    }
    let c = PREFIXED.captures(q)?;
    Some(if c[1].eq_ignore_ascii_case("tmdb") {
        Reference::Tmdb {
            tv: None,
            id: c[2].parse().ok()?,
        }
    } else {
        Reference::Tvdb(c[2].to_owned())
    })
}

/// Whether a metadata language looks like `en` or `en-US`.
pub fn valid_language(l: &str) -> bool {
    let b = l.as_bytes();
    (b.len() == 2 || b.len() == 5 && b[2] == b'-' && b[3..].iter().all(u8::is_ascii_uppercase))
        && b[..2].iter().all(u8::is_ascii_lowercase)
}

/// A TMDB client, if a token is set, speaking the library's metadata language (or the
/// server-wide one).
pub async fn client(
    pool: &SqlitePool,
    cfg: &Config,
    library_id: Option<i64>,
) -> Result<Option<Client>> {
    let token: Option<String> = crate::db::get_setting(pool, SETTING_TOKEN).await?;
    let Some(token) = token.filter(|t| !t.trim().is_empty()) else {
        return Ok(None);
    };
    let own: Option<String> = match library_id {
        Some(id) => sqlx::query_scalar("SELECT metadata_language FROM libraries WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await?
            .flatten(),
        None => None,
    };
    let lang: String = match own {
        Some(l) => l,
        None => crate::db::get_setting(pool, SETTING_LANGUAGE)
            .await?
            .unwrap_or_else(|| DEFAULT_LANGUAGE.into()),
    };
    Ok(Some(Client::new(cfg.endpoints.clone(), &token, &lang)?))
}

/// Saves TMDB artwork for a slot that has no local image. Returns quietly on download errors.
#[allow(clippy::too_many_arguments)]
async fn save_artwork(
    pool: &SqlitePool,
    c: &Client,
    cfg: &Config,
    show_id: Option<i64>,
    item_id: Option<i64>,
    season: Option<i64>,
    kind: &str,
    tmdb_path: Option<&str>,
    size: &str,
) -> Result<()> {
    let (Some(dir), Some(tmdb_path)) = (&cfg.artwork_dir, tmdb_path) else {
        return Ok(());
    };
    let existing: Option<(String, String)> = sqlx::query_as(
        "SELECT source, version FROM images WHERE show_id IS ? AND item_id IS ? AND season IS ? AND kind = ?",
    )
    .bind(show_id)
    .bind(item_id)
    .bind(season)
    .bind(kind)
    .fetch_optional(pool)
    .await?;
    let version = tmdb_path.trim_start_matches('/').replace(['/', '.'], "_");
    match &existing {
        Some((source, _)) if source == "local" => return Ok(()),
        Some((_, v)) if *v == version => return Ok(()),
        _ => {}
    }
    let file = dir.join(tmdb_path.trim_start_matches('/'));
    if !file.exists() {
        match c.download(&c.image_url(size, tmdb_path)).await {
            Ok(bytes) => {
                tokio::fs::create_dir_all(dir).await?;
                tokio::fs::write(&file, bytes).await?;
            }
            Err(e) => {
                warn!(path = tmdb_path, error = %e, "artwork download failed");
                return Ok(());
            }
        }
    }
    let path = file.to_string_lossy();
    if existing.is_some() {
        sqlx::query(
            "UPDATE images SET source = 'tmdb', path = ?, version = ?
             WHERE show_id IS ? AND item_id IS ? AND season IS ? AND kind = ?",
        )
        .bind(&*path)
        .bind(&version)
        .bind(show_id)
        .bind(item_id)
        .bind(season)
        .bind(kind)
        .execute(pool)
        .await?;
    } else {
        sqlx::query(
            "INSERT INTO images (show_id, item_id, season, kind, source, path, version) VALUES (?, ?, ?, ?, 'tmdb', ?, ?)",
        )
        .bind(show_id)
        .bind(item_id)
        .bind(season)
        .bind(kind)
        .bind(&*path)
        .bind(&version)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// Fetches a matched show's details and seasons, and stores them on the show and its episodes.
pub async fn apply_show(
    pool: &SqlitePool,
    c: &Client,
    cfg: &Config,
    show_id: i64,
    tmdb_id: i64,
) -> Result<()> {
    let d = c.tv(tmdb_id).await?;
    let mut ids = BTreeMap::from([("tmdb".to_owned(), d.id.to_string())]);
    if let Some(i) = &d.external_ids.imdb_id {
        ids.insert("imdb".into(), i.clone());
    }
    if let Some(i) = d.external_ids.tvdb_id {
        ids.insert("tvdb".into(), i.to_string());
    }
    let rated = d.age_rating(c.country());
    let meta = Meta {
        title: Some(d.name.clone()),
        original_title: d.original_name.clone(),
        overview: nonempty(d.overview.clone()),
        year: tmdb::year(&d.first_air_date),
        premiere_date: nonempty(d.first_air_date.clone()),
        genres: d.genres.iter().map(|g| g.name.clone()).collect(),
        rating: d.vote_average.filter(|r| *r > 0.0),
        certification: rated.as_ref().map(|r| r.label.clone()),
        age: rated.and_then(|r| r.age),
        ids,
    };
    sqlx::query("UPDATE shows SET meta = ?, meta_updated_at = ? WHERE id = ?")
        .bind(serde_json::to_string(&meta)?)
        .bind(now())
        .bind(show_id)
        .execute(pool)
        .await?;
    save_artwork(
        pool,
        c,
        cfg,
        Some(show_id),
        None,
        None,
        "poster",
        d.poster_path.as_deref(),
        "w780",
    )
    .await?;
    save_artwork(
        pool,
        c,
        cfg,
        Some(show_id),
        None,
        None,
        "backdrop",
        d.backdrop_path.as_deref(),
        "w1280",
    )
    .await?;

    let episodes: Vec<(i64, Option<i64>, Option<i64>)> =
        sqlx::query_as("SELECT id, season, episode FROM items WHERE show_id = ?")
            .bind(show_id)
            .fetch_all(pool)
            .await?;
    let seasons: BTreeSet<i64> = episodes.iter().filter_map(|(_, s, _)| *s).collect();
    for n in seasons {
        if !d.seasons.iter().any(|s| s.season_number == n) {
            continue;
        }
        let season = match c.season(tmdb_id, n).await {
            Ok(s) => s,
            Err(tmdb::Error::NotFound) => continue,
            Err(e) => return Err(e.into()),
        };
        save_artwork(
            pool,
            c,
            cfg,
            Some(show_id),
            None,
            Some(n),
            "poster",
            season.poster_path.as_deref(),
            "w780",
        )
        .await?;
        for (item, _, e) in episodes.iter().filter(|(_, s, _)| *s == Some(n)) {
            let Some(ep) = e.and_then(|e| season.episodes.iter().find(|x| x.episode_number == e))
            else {
                continue;
            };
            let meta = Meta {
                title: nonempty(ep.name.clone()),
                overview: nonempty(ep.overview.clone()),
                year: tmdb::year(&ep.air_date),
                premiere_date: nonempty(ep.air_date.clone()),
                rating: ep.vote_average.filter(|r| *r > 0.0),
                ..Default::default()
            };
            sqlx::query("UPDATE items SET meta = ?, meta_updated_at = ? WHERE id = ?")
                .bind(serde_json::to_string(&meta)?)
                .bind(now())
                .bind(item)
                .execute(pool)
                .await?;
            save_artwork(
                pool,
                c,
                cfg,
                None,
                Some(*item),
                None,
                "thumb",
                ep.still_path.as_deref(),
                "w780",
            )
            .await?;
        }
    }
    Ok(())
}

/// Fetches a matched movie's details and stores them.
pub async fn apply_movie(
    pool: &SqlitePool,
    c: &Client,
    cfg: &Config,
    item_id: i64,
    tmdb_id: i64,
) -> Result<()> {
    let d = c.movie(tmdb_id).await?;
    let mut ids = BTreeMap::from([("tmdb".to_owned(), d.id.to_string())]);
    if let Some(i) = &d.imdb_id {
        ids.insert("imdb".into(), i.clone());
    }
    let rated = d.age_rating(c.country());
    let meta = Meta {
        title: Some(d.title.clone()),
        original_title: d.original_title.clone(),
        overview: nonempty(d.overview.clone()),
        year: tmdb::year(&d.release_date),
        premiere_date: nonempty(d.release_date.clone()),
        genres: d.genres.iter().map(|g| g.name.clone()).collect(),
        rating: d.vote_average.filter(|r| *r > 0.0),
        certification: rated.as_ref().map(|r| r.label.clone()),
        age: rated.and_then(|r| r.age),
        ids,
    };
    sqlx::query("UPDATE items SET meta = ?, meta_updated_at = ? WHERE id = ?")
        .bind(serde_json::to_string(&meta)?)
        .bind(now())
        .bind(item_id)
        .execute(pool)
        .await?;
    save_artwork(
        pool,
        c,
        cfg,
        None,
        Some(item_id),
        None,
        "poster",
        d.poster_path.as_deref(),
        "w780",
    )
    .await?;
    save_artwork(
        pool,
        c,
        cfg,
        None,
        Some(item_id),
        None,
        "backdrop",
        d.backdrop_path.as_deref(),
        "w1280",
    )
    .await?;
    Ok(())
}

/// What a show or movie row looks like for identification.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Subject {
    pub id: i64,
    pub library_id: Option<i64>,
    pub title: String,
    pub year: Option<i64>,
    pub ids: String,
    pub match_status: String,
    pub tmdb_id: Option<i64>,
    pub has_meta: bool,
}

/// Outcome of identifying a library.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub struct Stats {
    /// Newly matched automatically.
    pub matched: usize,
    /// Needing a person to pick (see the review queue).
    pub review: usize,
    pub not_found: usize,
    /// Matched ones whose metadata was (re)fetched.
    pub updated: usize,
    /// Couldn't be processed (network errors etc.); retried next time.
    pub failed: usize,
}

/// The result of identifying a show or movie.
#[derive(Debug, Clone, Default)]
pub struct Outcome<'a> {
    /// 'matched' | 'review' | 'not_found'.
    pub status: &'a str,
    /// 'ids' | 'search' | 'manual'.
    pub source: Option<&'a str>,
    pub tmdb_id: Option<i64>,
    pub score: Option<f64>,
    pub candidates: &'a [Candidate],
}

/// Records a match (or not) for a show (`tv`) or movie, applying its metadata when matched.
pub async fn record_match(
    pool: &SqlitePool,
    c: &Client,
    cfg: &Config,
    tv: bool,
    id: i64,
    o: &Outcome<'_>,
) -> Result<()> {
    if let Some(t) = o.tmdb_id {
        if tv {
            apply_show(pool, c, cfg, id, t).await?;
        } else {
            apply_movie(pool, c, cfg, id, t).await?;
        }
    } else {
        clear_metadata(pool, tv, id).await?;
    }
    let table = if tv { "shows" } else { "items" };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {table} SET match_status = ?, match_source = ?, tmdb_id = ?, match_score = ?,
         match_candidates = ?, matched_at = ? WHERE id = ?"
    )))
    .bind(o.status)
    .bind(o.source)
    .bind(o.tmdb_id)
    .bind(o.score)
    .bind(serde_json::to_string(o.candidates)?)
    .bind(now())
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Forgets fetched metadata (and downloaded artwork) for a show or movie.
pub async fn clear_metadata(pool: &SqlitePool, tv: bool, id: i64) -> Result<()> {
    if tv {
        sqlx::query("UPDATE shows SET meta = NULL WHERE id = ?")
            .bind(id)
            .execute(pool)
            .await?;
        sqlx::query("UPDATE items SET meta = NULL WHERE show_id = ?")
            .bind(id)
            .execute(pool)
            .await?;
        sqlx::query(
            "DELETE FROM images WHERE source = 'tmdb' AND (show_id = ?1 OR item_id IN (SELECT id FROM items WHERE show_id = ?1))",
        )
        .bind(id)
        .execute(pool)
        .await?;
    } else {
        sqlx::query("UPDATE items SET meta = NULL WHERE id = ?")
            .bind(id)
            .execute(pool)
            .await?;
        sqlx::query("DELETE FROM images WHERE source = 'tmdb' AND item_id = ?")
            .bind(id)
            .execute(pool)
            .await?;
    }
    Ok(())
}

async fn local_show(pool: &SqlitePool, s: &Subject) -> Result<LocalShow> {
    let rows: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT season, episode, file_title FROM items
         WHERE show_id = ? AND season IS NOT NULL AND episode IS NOT NULL",
    )
    .bind(s.id)
    .fetch_all(pool)
    .await?;
    let episode_titles = rows
        .iter()
        .filter_map(|(season, _, t)| {
            let t = t.as_deref()?;
            (!placeholder_title(t)).then(|| (*season, t.to_owned()))
        })
        .collect();
    Ok(LocalShow {
        title: s.title.clone(),
        year: s.year,
        episodes: rows.iter().map(|(s, e, _)| (*s, *e)).collect(),
        episode_titles,
    })
}

async fn local_movie(pool: &SqlitePool, s: &Subject) -> Result<LocalMovie> {
    let media: Option<String> = sqlx::query_scalar("SELECT media FROM items WHERE id = ?")
        .bind(s.id)
        .fetch_one(pool)
        .await?;
    let duration = media
        .and_then(|m| serde_json::from_str::<crate::probe::MediaInfo>(&m).ok())
        .and_then(|m| m.duration)
        .map(|d| d / 60.0);
    Ok(LocalMovie {
        title: s.title.clone(),
        year: s.year,
        duration_minutes: duration,
    })
}

/// Matches one show or movie (by ids, else by search) and records the outcome.
pub async fn identify_one(
    pool: &SqlitePool,
    c: &Client,
    cfg: &Config,
    tv: bool,
    s: &Subject,
) -> Result<&'static str> {
    let ids: BTreeMap<String, String> = serde_json::from_str(&s.ids).unwrap_or_default();
    if let Some(t) = from_ids(c, &ids, tv).await? {
        let o = Outcome {
            status: "matched",
            source: Some("ids"),
            tmdb_id: Some(t),
            score: Some(1.0),
            candidates: &[],
        };
        record_match(pool, c, cfg, tv, s.id, &o).await?;
        return Ok("matched");
    }
    let candidates = if tv {
        search_show(c, &local_show(pool, s).await?).await?
    } else {
        search_movie(c, &local_movie(pool, s).await?).await?
    };
    let (status, tmdb_id, score) = match decide(&candidates) {
        Decision::Match(id, score) => ("matched", Some(id), Some(score)),
        Decision::Review => ("review", None, candidates.first().map(|c| c.score)),
        Decision::NotFound => ("not_found", None, candidates.first().map(|c| c.score)),
    };
    let o = Outcome {
        status,
        source: Some("search"),
        tmdb_id,
        score,
        candidates: &candidates,
    };
    record_match(pool, c, cfg, tv, s.id, &o).await?;
    Ok(status)
}

/// What the files say (names, and NFO when enabled), ignoring any earlier match: what to
/// identify by.
macro_rules! subject_cols {
    () => {
        "id, library_id, COALESCE(CASE WHEN ?1 THEN json_extract(nfo, '$.title') END, file_title, title) AS title,
         COALESCE(CASE WHEN ?1 THEN json_extract(nfo, '$.year') END, file_year) AS year,
         json_patch(CASE WHEN ?1 THEN COALESCE(json_extract(nfo, '$.ids'), '{}') ELSE '{}' END, file_ids) AS ids,
         match_status, tmdb_id,
         -- Metadata from before age ratings were fetched counts as missing.
         json_type(meta, '$.age') IS NOT NULL AS has_meta"
    };
}

/// Shows (or movies) of a library to consider.
async fn subjects(pool: &SqlitePool, tv: bool, library_id: i64) -> Result<Vec<Subject>> {
    let sql = if tv {
        concat!("SELECT ", subject_cols!(), " FROM shows
         WHERE library_id = ?2 AND EXISTS (SELECT 1 FROM items WHERE show_id = shows.id) ORDER BY title")
    } else {
        concat!(
            "SELECT ",
            subject_cols!(),
            " FROM items WHERE library_id = ?2 AND kind = 'movie' ORDER BY title"
        )
    };
    let use_nfo = crate::db::use_nfo(pool).await?;
    Ok(sqlx::query_as(sql)
        .bind(use_nfo)
        .bind(library_id)
        .fetch_all(pool)
        .await?)
}

/// One show (`tv`) or movie, by id.
pub async fn subject(pool: &SqlitePool, tv: bool, id: i64) -> Result<Option<Subject>> {
    let sql = if tv {
        concat!("SELECT ", subject_cols!(), " FROM shows WHERE id = ?2")
    } else {
        concat!(
            "SELECT ",
            subject_cols!(),
            " FROM items WHERE id = ?2 AND kind = 'movie'"
        )
    };
    let use_nfo = crate::db::use_nfo(pool).await?;
    Ok(sqlx::query_as(sql)
        .bind(use_nfo)
        .bind(id)
        .fetch_optional(pool)
        .await?)
}

/// Identifies what's new in a library, and fills in metadata for matched shows with new
/// episodes. With `refresh`, also re-fetches metadata for everything matched.
pub async fn identify_library(
    pool: &SqlitePool,
    c: &Client,
    cfg: &Config,
    library_id: i64,
    refresh: bool,
    ctl: &ScanCtl,
) -> Result<Stats> {
    let kind: String = sqlx::query_scalar("SELECT kind FROM libraries WHERE id = ?")
        .bind(library_id)
        .fetch_one(pool)
        .await?;
    // Mixed libraries hold both: series first, then movies.
    let kinds: &[bool] = match kind.as_str() {
        "tv" => &[true],
        "movies" => &[false],
        _ => &[true, false],
    };
    // Matched shows with episodes that have no metadata yet (new episodes since the last fetch).
    let stale_shows: BTreeSet<i64> = sqlx::query_scalar(
        "SELECT DISTINCT show_id FROM items WHERE library_id = ? AND meta IS NULL AND show_id IS NOT NULL",
    )
    .bind(library_id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect();
    let mut todo: Vec<(bool, Subject)> = vec![];
    for &tv in kinds {
        todo.extend(
            subjects(pool, tv, library_id)
                .await?
                .into_iter()
                .filter(|s| match s.match_status.as_str() {
                    "pending" => true,
                    "matched" => refresh || !s.has_meta || (tv && stale_shows.contains(&s.id)),
                    _ => false,
                })
                .map(|s| (tv, s)),
        );
    }
    *ctl.total.lock().unwrap() = Some(todo.len());
    let mut stats = Stats::default();
    for (i, (tv, s)) in todo.iter().enumerate() {
        let tv = *tv;
        if ctl.cancel.load(Ordering::Relaxed) {
            return Err(Cancelled.into());
        }
        *ctl.current.lock().unwrap() = Some(s.title.clone());
        let outcome = if s.match_status == "matched"
            && let Some(t) = s.tmdb_id
        {
            let r = if tv {
                apply_show(pool, c, cfg, s.id, t).await
            } else {
                apply_movie(pool, c, cfg, s.id, t).await
            };
            r.map(|_| "updated")
        } else {
            identify_one(pool, c, cfg, tv, s).await
        };
        match outcome {
            Ok("matched") => stats.matched += 1,
            Ok("review") => stats.review += 1,
            Ok("not_found") => stats.not_found += 1,
            Ok(_) => stats.updated += 1,
            Err(e) => {
                // A bad token fails everything: stop and say so.
                if matches!(e.downcast_ref::<tmdb::Error>(), Some(tmdb::Error::BadToken)) {
                    return Err(e);
                }
                warn!(title = %s.title, error = %e, "identification failed");
                stats.failed += 1;
            }
        }
        ctl.done.store(i + 1, Ordering::Relaxed);
    }
    crate::db::refresh_display(pool, crate::db::use_nfo(pool).await?).await?;
    info!(library_id, ?stats, "identification finished");
    Ok(stats)
}

/// Path of the directory for downloaded artwork, under the cache directory.
pub fn artwork_dir(cache_dir: &Path) -> PathBuf {
    cache_dir.join("artwork").join("tmdb")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_compare_loosely() {
        assert_eq!(
            normalize("The Fall of the Lighthouse"),
            "fall of the lighthouse"
        );
        assert_eq!(
            normalize("Glass Harbour: A Quiet Mystery"),
            "glass harbour a quiet mystery"
        );
        assert_eq!(
            normalize("Ada Lane: It's Been Fun"),
            "ada lane its been fun"
        );
        assert_eq!(
            similarity(
                "Glass Harbour A Quiet Mystery",
                "Glass Harbour: A Quiet Mystery"
            ),
            1.0
        );
        assert_eq!(similarity("Law & Order", "Law and Order"), 1.0);
        // A misspelling still matches; a sibling series doesn't.
        assert!(similarity("Harbour Watch Mediteranian", "Harbour Watch Mediterranean") > 0.85);
        assert!(similarity("Harbour Watch Mediteranian", "Harbour Watch Sailing Yacht") < 0.7);
        assert!(similarity("Severance", "Silo") < 0.5);
        // Subtitles, small words, sequel numbers.
        assert!(similarity("Lost Harbour 2", "Lost Harbour 2: Back at Sea") >= 0.95);
        assert!(similarity("Lost Harbour 2", "Lost Harbour 3") < 0.6);
        assert!(similarity("Lost Harbour", "Lost Harbour 2") < 0.75);
        assert!(similarity("Ice Harbour", "Harbour of Ice") < 0.9);
        assert!(similarity("The Glow Requiem for Ada", "The Glow: A Requiem for Ada") >= 0.95);
    }

    #[test]
    fn references() {
        assert_eq!(
            reference("https://www.imdb.com/title/tt0000123/?ref_=x"),
            Some(Reference::Imdb("tt0000123".into()))
        );
        assert_eq!(
            reference(" tt0000123 "),
            Some(Reference::Imdb("tt0000123".into()))
        );
        assert_eq!(
            reference("https://www.themoviedb.org/tv/4242-some-show?language=sv-SE"),
            Some(Reference::Tmdb {
                tv: Some(true),
                id: 4242
            })
        );
        assert_eq!(
            reference("themoviedb.org/movie/77"),
            Some(Reference::Tmdb {
                tv: Some(false),
                id: 77
            })
        );
        assert_eq!(
            reference("tmdb:77"),
            Some(Reference::Tmdb { tv: None, id: 77 })
        );
        assert_eq!(reference("TVDB-5"), Some(Reference::Tvdb("5".into())));
        assert_eq!(reference("1917"), None);
        assert_eq!(reference("Pattern tt Show"), None);
    }

    #[test]
    fn query_variants_drop_words() {
        assert_eq!(
            query_variants("Harbour Watch Mediteranian"),
            ["Harbour Watch Mediteranian", "harbour watch"]
        );
        assert_eq!(query_variants("Silo"), ["Silo"]);
        assert_eq!(
            query_variants("Tom Field - Our Man In"),
            [
                "Tom Field - Our Man In",
                "tom field our man in",
                "tom field our man",
                "tom field our"
            ]
        );
    }

    #[test]
    fn episode_titles_fit() {
        let local: Vec<(i64, String)> =
            ["The Golden Key", "A Rainy Day", "Lost and Found", "Bonus"]
                .iter()
                .map(|t| (1, t.to_string()))
                .collect();
        let theirs = HashMap::from([(
            1,
            vec![
                "A rainy day".to_owned(),
                "The Golden Key".into(),
                "Lost & Found".into(),
                "Other".into(),
            ],
        )]);
        assert_eq!(titles_fit(&local, &theirs), Some(0.75));
        let other = HashMap::from([(1, vec!["X".to_owned(), "Y".into(), "Z".into()])]);
        assert_eq!(titles_fit(&local, &other), Some(0.0));
        assert_eq!(titles_fit(&local[..2], &theirs), None, "too few to tell");
        assert!(placeholder_title("Episode 4") && placeholder_title("Avsnitt 12"));
        assert!(!placeholder_title("Episode Four Thousand"));
    }

    #[test]
    fn structure_fits() {
        let seasons = [
            tmdb::SeasonSummary {
                season_number: 0,
                episode_count: 2,
                poster_path: None,
            },
            tmdb::SeasonSummary {
                season_number: 1,
                episode_count: 10,
                poster_path: None,
            },
            tmdb::SeasonSummary {
                season_number: 2,
                episode_count: 8,
                poster_path: None,
            },
        ];
        assert_eq!(structure_fit(&[(1, 1), (1, 10), (2, 8)], &seasons), 1.0);
        assert_eq!(structure_fit(&[(1, 1), (3, 1)], &seasons), 0.5);
        assert_eq!(
            structure_fit(&[(0, 5), (1, 2)], &seasons),
            1.0,
            "specials don't count"
        );
    }

    fn cand(id: i64, score: f64) -> Candidate {
        Candidate {
            tmdb_id: id,
            title: String::new(),
            year: None,
            overview: None,
            poster_path: None,
            score,
        }
    }

    #[test]
    fn decisions() {
        assert_eq!(
            decide(&[cand(1, 0.95), cand(2, 0.5)]),
            Decision::Match(1, 0.95)
        );
        assert_eq!(
            decide(&[cand(1, 0.95), cand(2, 0.9)]),
            Decision::Review,
            "too close"
        );
        assert_eq!(
            decide(&[cand(1, 0.75)]),
            Decision::Match(1, 0.75),
            "a lone result needs less"
        );
        assert_eq!(decide(&[cand(1, 0.75), cand(2, 0.4)]), Decision::Review);
        assert_eq!(decide(&[cand(1, 0.6)]), Decision::Review);
        assert_eq!(
            decide(&[cand(1, 0.96), cand(2, 0.88)]),
            Decision::Match(1, 0.96),
            "exactly the margin"
        );
        assert_eq!(decide(&[cand(1, 0.3)]), Decision::NotFound);
        assert_eq!(decide(&[]), Decision::NotFound);
    }
}
