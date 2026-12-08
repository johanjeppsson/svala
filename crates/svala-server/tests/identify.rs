//! Identification against a stand-in for TMDB that serves trimmed copies of real API responses.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use common::*;
use serde_json::{Value, json};
use svala_server::{identify, tmdb};

const TOKEN: &str = "good-token";

#[derive(Clone, Default)]
struct Fake {
    /// Requests seen: "path?query".
    log: Arc<Mutex<Vec<String>>>,
}

fn poster() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(60, 90, image::Rgb([200, 40, 40]));
    let mut out = std::io::Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

fn tv_100() -> Value {
    json!({
        "id": 100, "name": "Test Show", "original_name": "Test Show", "first_air_date": "2020-03-01",
        "overview": "A show used in tests.", "genres": [{"id": 18, "name": "Drama"}], "vote_average": 7.9,
        "status": "Ended", "poster_path": "/p100.jpg", "backdrop_path": "/b100.jpg",
        "seasons": [
            {"season_number": 0, "episode_count": 1, "poster_path": null},
            {"season_number": 1, "episode_count": 10, "poster_path": "/s1.jpg"}
        ],
        "external_ids": {"imdb_id": "tt0000100", "tvdb_id": 111111},
        "content_ratings": {"results": [{"iso_3166_1": "SE", "rating": "15"}, {"iso_3166_1": "US", "rating": "TV-14"}]}
    })
}

fn tv_200() -> Value {
    json!({
        "id": 200, "name": "The Test Show Revisited", "first_air_date": "2015-01-01", "overview": "",
        "genres": [], "seasons": [{"season_number": 1, "episode_count": 1}], "external_ids": {}
    })
}

fn movie(id: i64, title: &str, date: &str, runtime: i64) -> Value {
    json!({
        "id": id, "title": title, "original_title": title, "release_date": date, "runtime": runtime,
        "overview": format!("{title} ({date})."), "genres": [{"id": 35, "name": "Comedy"}],
        "vote_average": 6.1, "poster_path": format!("/m{id}.jpg"), "backdrop_path": null,
        "imdb_id": format!("tt{id:07}"),
        "release_dates": {"results": [
            {"iso_3166_1": "SE", "release_dates": [{"certification": "11"}]},
            {"iso_3166_1": "US", "release_dates": [{"certification": ""}, {"certification": "PG"}]}
        ]}
    })
}

/// A film whose title TMDB gives in the requested language.
fn localized_500(q: &HashMap<String, String>) -> Value {
    // Runtime like the short test video's.
    let mut m = movie(500, "A Film", "2012-01-01", 1);
    if q.get("language").map(String::as_str) == Some("sv-SE") {
        m["title"] = json!("En film");
    }
    m
}

fn summary(v: &Value) -> Value {
    let mut v = v.clone();
    let o = v.as_object_mut().unwrap();
    o.retain(|k, _| {
        [
            "id",
            "name",
            "title",
            "original_name",
            "original_title",
            "first_air_date",
            "release_date",
            "overview",
            "poster_path",
        ]
        .contains(&k.as_str())
    });
    o.insert("popularity".into(), json!(10.0));
    v
}

async fn api(
    State(f): State<Fake>,
    Path(path): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let mut keys: Vec<_> = q.iter().map(|(k, v)| format!("{k}={v}")).collect();
    keys.sort();
    f.log
        .lock()
        .unwrap()
        .push(format!("/{path}?{}", keys.join("&")));
    if headers.get("authorization").and_then(|h| h.to_str().ok())
        != Some(&format!("Bearer {TOKEN}"))
    {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({"success": false, "status_code": 7, "status_message": "Invalid API key: You must be granted a valid key."})),
        )
            .into_response();
    }
    let query = q.get("query").map(String::as_str).unwrap_or_default();
    let page = |results: Vec<Value>| json!({"page": 1, "results": results, "total_pages": 1, "total_results": results.len()});
    let body = match path.as_str() {
        "configuration" => json!({"images": {"base_url": "http://image.tmdb.org/t/p/"}}),
        "search/tv" if query.eq_ignore_ascii_case("test show") => {
            page(vec![summary(&tv_100()), summary(&tv_200())])
        }
        "search/tv" => page(vec![]),
        "search/movie" if query.eq_ignore_ascii_case("some film") => page(vec![
            summary(&movie(300, "Some Film", "2001-06-01", 1)),
            summary(&movie(301, "Some Film", "1975-01-01", 95)),
        ]),
        // Two films of the same name and year: needs a person to pick.
        "search/movie" if query.eq_ignore_ascii_case("other film") => page(vec![
            summary(&movie(400, "Other Film", "1999-02-01", 100)),
            summary(&movie(401, "Other Film", "1999-09-01", 100)),
        ]),
        // Found by its Swedish title only when searching in Swedish, as TMDB does.
        "search/movie" if query.eq_ignore_ascii_case("en film") => {
            page(vec![summary(&localized_500(&q))])
        }
        "search/movie" => page(vec![]),
        "find/tt0000100" if q.get("external_source").map(String::as_str) == Some("imdb_id") => {
            json!({"movie_results": [], "tv_results": [summary(&tv_100())]})
        }
        "find/111111" if q.get("external_source").map(String::as_str) == Some("tvdb_id") => {
            json!({"movie_results": [], "tv_results": [summary(&tv_100())]})
        }
        "tv/100" => tv_100(),
        "tv/200" => tv_200(),
        "tv/100/season/1" => json!({
            "season_number": 1, "poster_path": "/s1.jpg",
            "episodes": [
                {"episode_number": 1, "name": "Pilot", "overview": "It begins.", "air_date": "2020-03-01"},
                {"episode_number": 2, "name": "The Second One", "overview": "It continues.",
                 "air_date": "2020-03-08", "still_path": "/e2.jpg", "vote_average": 8.0}
            ]
        }),
        "movie/300" => movie(300, "Some Film", "2001-06-01", 1),
        "movie/301" => movie(301, "Some Film", "1975-01-01", 95),
        "movie/500" => localized_500(&q),
        "movie/400" => movie(400, "Other Film", "1999-02-01", 100),
        "movie/401" => movie(401, "Other Film", "1999-09-01", 100),
        _ => {
            return (
                StatusCode::NOT_FOUND,
                axum::Json(json!({"success": false, "status_code": 34, "status_message": "The resource you requested could not be found."})),
            )
                .into_response();
        }
    };
    axum::Json(body).into_response()
}

async fn img(Path(_): Path<(String, String)>) -> Response {
    ([("content-type", "image/jpeg")], poster()).into_response()
}

/// Starts the stand-in and returns where to reach it.
async fn fake_tmdb() -> (Fake, identify::Config, tempfile::TempDir) {
    let fake = Fake::default();
    let router = axum::Router::new()
        .route("/3/{*path}", get(api))
        .route("/img/{size}/{file}", get(img))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let art = tempfile::tempdir().unwrap();
    let cfg = identify::Config {
        endpoints: tmdb::Endpoints {
            api: format!("http://{addr}/3"),
            images: format!("http://{addr}/img"),
        },
        artwork_dir: Some(art.path().to_owned()),
    };
    (fake, cfg, art)
}

async fn identify_jobs(app: &App) -> Vec<Value> {
    let jobs = json_call(app, "GET", "/api/v1/system/jobs", None).await;
    let mut out = vec![];
    for j in jobs["items"].as_array().unwrap() {
        if j["kind"] == "identify" {
            out.push(wait_for_job(app, j["id"].as_i64().unwrap()).await);
        }
    }
    out
}

#[tokio::test]
async fn identifies_from_ids_and_names() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let (fake, cfg, _art) = fake_tmdb().await;
    let app = app_with(&env, false, cfg).await;

    // Nothing to identify with yet.
    let (status, body) = call(&app, "POST", "/api/v1/libraries/1/identify", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["code"],
        "provider_not_configured"
    );

    // A wrong token is refused, a right one saved but never returned.
    let (status, body) = call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({"tmdb_token": "nope"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["code"],
        "invalid_token"
    );
    let s = json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({"tmdb_token": TOKEN})),
    )
    .await;
    assert_eq!(s["tmdb_token_set"], true);
    assert!(!s.to_string().contains(TOKEN));

    // Saving the token identifies every library.
    let jobs = identify_jobs(&app).await;
    assert_eq!(jobs.len(), 2);
    for j in &jobs {
        assert_eq!(j["state"], "succeeded", "{j}");
    }

    // The show: matched by the tvdb id from its NFO; title, plot and episode names from TMDB.
    let show = &json_call(&app, "GET", "/api/v1/series", None).await["items"][0];
    assert_eq!(show["title"], "Test Show");
    assert_eq!(show["overview"], "A show used in tests.");
    assert_eq!(
        (&show["genres"], &show["rating"]),
        (&json!(["Drama"]), &json!(7.9))
    );
    assert_eq!(
        show["provider_ids"],
        json!({"tmdb": "100", "imdb": "tt0000100", "tvdb": "111111"})
    );
    let id = show["id"].as_i64().unwrap();
    let m = json_call(&app, "GET", &format!("/api/v1/series/{id}/match"), None).await;
    assert_eq!(
        (
            m["status"].as_str(),
            m["source"].as_str(),
            m["tmdb_id"].as_i64()
        ),
        (Some("matched"), Some("ids"), Some(100))
    );
    let ep =
        &json_call(&app, "GET", &format!("/api/v1/series/{id}/episodes"), None).await["items"][0];
    assert_eq!(
        (ep["title"].as_str(), ep["overview"].as_str()),
        (Some("The Second One"), Some("It continues."))
    );
    // Artwork the folder lacks comes from TMDB.
    let poster_url = show["images"]["poster"].as_str().expect("poster from TMDB");
    let (status, bytes) = call(&app, "GET", poster_url, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, poster());
    assert!(ep["images"]["thumb"].is_string(), "episode still");

    // The movie: no ids, so by name, year and runtime.
    let film = &json_call(&app, "GET", "/api/v1/movies", None).await["items"][0];
    assert_eq!(
        (film["title"].as_str(), film["year"].as_i64()),
        (Some("Some Film"), Some(2001))
    );
    assert_eq!(film["provider_ids"]["tmdb"], "300");
    assert_eq!(
        (&film["genres"], &film["rating"]),
        (&json!(["Comedy"]), &json!(6.1))
    );
    let m = json_call(
        &app,
        "GET",
        &format!("/api/v1/movies/{}/match", film["id"]),
        None,
    )
    .await;
    assert_eq!(
        (m["source"].as_str(), m["candidates"][0]["tmdb_id"].as_i64()),
        (Some("search"), Some(300))
    );
    assert!(m["score"].as_f64().unwrap() >= identify::ACCEPT);

    // Requests carry the language.
    assert!(
        fake.log
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.contains("language=en-US"))
    );

    // Without NFO data the show is found by searching its folder name, with its episode
    // numbers telling it apart from a similarly named one.
    json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({"use_nfo_metadata": false})),
    )
    .await;
    let m = json_call(
        &app,
        "POST",
        &format!("/api/v1/series/{id}/match/identify"),
        None,
    )
    .await;
    assert_eq!(
        (
            m["status"].as_str(),
            m["source"].as_str(),
            m["tmdb_id"].as_i64()
        ),
        (Some("matched"), Some("search"), Some(100)),
        "{m}"
    );
    assert_eq!(m["search_title"], "Test Show");

    let summary = json_call(&app, "GET", "/api/v1/matches/summary", None).await;
    assert_eq!(
        summary,
        json!({"pending": 0, "matched": 2, "review": 0, "not_found": 0, "provider_configured": true})
    );
}

#[tokio::test]
async fn uncertain_matches_wait_for_review() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let (_fake, cfg, _art) = fake_tmdb().await;
    let app = app_with(&env, false, cfg).await;
    json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({"tmdb_token": TOKEN})),
    )
    .await;
    identify_jobs(&app).await;

    // A new film whose name fits two entries equally well.
    let film = env.root.join("Movies").join("Other Film (1999)");
    std::fs::create_dir_all(&film).unwrap();
    std::fs::copy(
        env.root
            .join("Movies/Some Film (2001)/Some.Film.2001.1080p.mkv"),
        film.join("Other.Film.mkv"),
    )
    .unwrap();
    let job = json_call(&app, "POST", "/api/v1/libraries/2/scans", None).await;
    wait_for_job(&app, job["id"].as_i64().unwrap()).await;
    // The scan queues identification of what it found.
    let jobs = json_call(&app, "GET", "/api/v1/system/jobs", None).await;
    let next = jobs["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["trigger"] == "after_scan")
        .expect("identify after scan")
        .clone();
    let next = wait_for_job(&app, next["id"].as_i64().unwrap()).await;
    assert_eq!(next["identify_result"]["review"], 1, "{next}");

    let page = json_call(&app, "GET", "/api/v1/matches?status=review", None).await;
    assert_eq!(page["total"], 1);
    let entry = &page["items"][0];
    assert_eq!(
        (entry["kind"].as_str(), entry["title"].as_str()),
        (Some("movie"), Some("Other Film"))
    );
    let cands: Vec<i64> = entry["match"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["tmdb_id"].as_i64().unwrap())
        .collect();
    assert_eq!(cands.len(), 2);
    assert!(cands.contains(&400) && cands.contains(&401));
    assert!(
        entry["match"]["candidates"][0]["poster_url"]
            .as_str()
            .unwrap()
            .ends_with("/w185/m400.jpg")
            || entry["match"]["candidates"][0]["poster_url"]
                .as_str()
                .unwrap()
                .ends_with("/w185/m401.jpg")
    );

    // Searching by hand, then picking.
    let id = entry["id"].as_i64().unwrap();
    let found = json_call(
        &app,
        "GET",
        &format!("/api/v1/movies/{id}/match/candidates?query=Other%20Film&year=1999"),
        None,
    )
    .await;
    assert_eq!(found["items"].as_array().unwrap().len(), 2);
    assert!(found["items"][0]["score"].is_null());
    let m = json_call(
        &app,
        "PUT",
        &format!("/api/v1/movies/{id}/match"),
        Some(json!({"tmdb_id": 401})),
    )
    .await;
    assert_eq!(
        (
            m["status"].as_str(),
            m["source"].as_str(),
            m["tmdb_id"].as_i64()
        ),
        (Some("matched"), Some("manual"), Some(401))
    );
    let item = json_call(&app, "GET", &format!("/api/v1/items/{id}"), None).await;
    assert_eq!(item["overview"], "Other Film (1999-09-01).");
    let (status, _) = call(
        &app,
        "PUT",
        &format!("/api/v1/movies/{id}/match"),
        Some(json!({"tmdb_id": 999})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Later runs leave hand-made choices alone.
    let job = json_call(
        &app,
        "POST",
        "/api/v1/libraries/2/identify",
        Some(json!({"refresh": true})),
    )
    .await;
    let job = wait_for_job(&app, job["id"].as_i64().unwrap()).await;
    assert_eq!(job["identify_result"]["updated"], 2, "{job}");
    let m = json_call(&app, "GET", &format!("/api/v1/movies/{id}/match"), None).await;
    assert_eq!(m["tmdb_id"], 401);

    // Removing the match goes back to what the files say, and stays that way.
    let m = json_call(&app, "DELETE", &format!("/api/v1/movies/{id}/match"), None).await;
    assert_eq!(
        (m["status"].as_str(), m["tmdb_id"].as_i64()),
        (Some("not_found"), None)
    );
    let item = json_call(&app, "GET", &format!("/api/v1/items/{id}"), None).await;
    assert!(item["overview"].is_null());
    assert!(item["provider_ids"].get("tmdb").is_none());
    assert!(
        item["images"]["poster"].is_null(),
        "downloaded poster dropped"
    );
    let job = json_call(&app, "POST", "/api/v1/libraries/2/identify", None).await;
    wait_for_job(&app, job["id"].as_i64().unwrap()).await;
    let m = json_call(&app, "GET", &format!("/api/v1/movies/{id}/match"), None).await;
    assert_eq!(m["status"], "not_found");
}

#[tokio::test]
async fn a_revoked_token_fails_the_job_clearly() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let (_fake, cfg, _art) = fake_tmdb().await;
    let app = app_with(&env, false, cfg).await;
    // As if the token was revoked after saving.
    svala_server::db::set_setting(&env.pool, identify::SETTING_TOKEN, &"revoked")
        .await
        .unwrap();
    let job = json_call(&app, "POST", "/api/v1/libraries/1/identify", None).await;
    let job = wait_for_job(&app, job["id"].as_i64().unwrap()).await;
    assert_eq!(job["state"], "failed");
    assert!(
        job["error"]
            .as_str()
            .unwrap()
            .contains("rejected the access token"),
        "{job}"
    );
}

#[tokio::test]
async fn settings_validate_language() {
    let env = tempfile::tempdir().unwrap();
    let pool = svala_server::db::open(&env.path().join("db"))
        .await
        .unwrap();
    let e = Env {
        _tmp: env,
        root: Default::default(),
        pool,
    };
    let app = app(&e, false).await;
    let (status, _) = call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({"metadata_language": "english"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let s = json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({"metadata_language": "sv-SE"})),
    )
    .await;
    assert_eq!(
        (
            s["metadata_language"].as_str(),
            s["tmdb_token_set"].as_bool()
        ),
        (Some("sv-SE"), Some(false))
    );
}

#[tokio::test]
async fn libraries_can_have_their_own_language() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let (fake, cfg, _art) = fake_tmdb().await;
    let app = app_with(&env, false, cfg).await;
    json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({"tmdb_token": TOKEN})),
    )
    .await;
    identify_jobs(&app).await;

    // A mixed library named in Swedish: a movie and a series side by side.
    let sample = env
        .root
        .join("Movies/Some Film (2001)/Some.Film.2001.1080p.mkv");
    let kids = env.root.join("Kids");
    for f in ["En film.mkv", "Tecknat/S01/Tecknat_S01E01_Början.mkv"] {
        let p = kids.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::copy(&sample, &p).unwrap();
    }
    let (status, _) = call(
        &app,
        "POST",
        "/api/v1/libraries",
        Some(json!({"path": kids.to_string_lossy(), "kind": "mixed", "metadata_language": "svenska"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let lib = json_call(
        &app,
        "POST",
        "/api/v1/libraries",
        Some(
            json!({"path": kids.to_string_lossy(), "kind": "mixed", "metadata_language": "sv-SE"}),
        ),
    )
    .await;
    assert_eq!(
        (lib["kind"].as_str(), lib["metadata_language"].as_str()),
        (Some("mixed"), Some("sv-SE"))
    );
    let scan = wait_for_job(&app, lib["active_scan_job_id"].as_i64().unwrap()).await;
    assert_eq!(scan["state"], "succeeded", "{scan}");
    // The scan queues identification of what it found.
    for j in identify_jobs(&app).await {
        assert_eq!(j["state"], "succeeded", "{j}");
    }

    // Searched for in Swedish, so the Swedish file name matches.
    let film = &json_call(&app, "GET", "/api/v1/movies?q=film", None).await["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["provider_ids"]["tmdb"] == "500")
        .cloned()
        .expect("the Swedish film is matched");
    assert_eq!(film["title"], "En film");
    {
        let log = fake.log.lock().unwrap();
        assert!(
            log.iter().any(|r| r.starts_with("/search/tv?")
                && r.contains("language=sv-SE")
                && r.contains("query=Tecknat")),
            "{log:?}"
        );
        // Other libraries keep the server-wide language.
        assert!(
            log.iter()
                .any(|r| r.starts_with("/search/movie?") && r.contains("language=en-US"))
        );
    }

    // Back to the server-wide language: fetched again, now in English.
    let id = lib["id"].as_i64().unwrap();
    let lib = json_call(
        &app,
        "PATCH",
        &format!("/api/v1/libraries/{id}"),
        Some(json!({"metadata_language": null})),
    )
    .await;
    assert!(lib["metadata_language"].is_null());
    for j in identify_jobs(&app).await {
        assert_eq!(j["state"], "succeeded", "{j}");
    }
    let movies = json_call(&app, "GET", "/api/v1/movies?limit=100", None).await;
    let film = movies["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == film["id"])
        .unwrap();
    assert_eq!(film["title"], "A Film");
}

#[tokio::test]
async fn tricky_ones_can_be_found_by_link() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let (_fake, cfg, _art) = fake_tmdb().await;
    let app = app_with(&env, false, cfg).await;
    json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({"tmdb_token": TOKEN})),
    )
    .await;
    identify_jobs(&app).await;
    let show = &json_call(&app, "GET", "/api/v1/series", None).await["items"][0];
    let film = &json_call(&app, "GET", "/api/v1/movies", None).await["items"][0];
    let search = |base: &str, id: &Value, q: &str| {
        format!(
            "/api/v1/{base}/{id}/match/candidates?query={}",
            q.replace(':', "%3A")
                .replace('/', "%2F")
                .replace('?', "%3F")
        )
    };

    // An IMDb page, a TMDB page, or a prefixed id.
    for q in [
        "https://www.imdb.com/title/tt0000100/",
        "https://www.themoviedb.org/tv/100-test-show",
        "tmdb:100",
    ] {
        let r = json_call(&app, "GET", &search("series", &show["id"], q), None).await;
        assert_eq!(r["items"][0]["tmdb_id"], 100, "{q}");
        assert_eq!(r["items"][0]["title"], "Test Show");
    }
    let r = json_call(
        &app,
        "GET",
        &search("movies", &film["id"], "themoviedb.org/movie/301"),
        None,
    )
    .await;
    assert_eq!(
        (
            r["items"][0]["tmdb_id"].as_i64(),
            r["items"][0]["year"].as_i64()
        ),
        (Some(301), Some(1975))
    );
    // A series' link for a movie is refused, unknown ids find nothing.
    let (status, _) = call(
        &app,
        "GET",
        &search("movies", &film["id"], "themoviedb.org/tv/100"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let r = json_call(
        &app,
        "GET",
        &search("movies", &film["id"], "tmdb:999"),
        None,
    )
    .await;
    assert_eq!(r["items"], json!([]));
}
