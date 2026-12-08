//! Speed budgets for the endpoints clients hit on every screen, against a large synthetic
//! library. Snappiness is a first-class requirement: a query that starts scanning whole tables
//! fails here instead of making the apps sluggish.
//!
//! Timings only mean something in an optimised build, so this runs only when `SVALA_SPEED=1`:
//!
//! ```sh
//! SVALA_SPEED=1 cargo test --release --test speed -- --nocapture
//! ```

mod common;

use std::time::{Duration, Instant};

use common::*;
use svala_server::db;

const SHOWS: i64 = 400;
const SEASONS: i64 = 3;
const EPISODES: i64 = 12;
const MOVIES: i64 = 4000;
const KIDS_MOVIES: i64 = 600;

/// Builds the library straight in the database: three libraries, 400 series with 14 400
/// episodes, 4 600 movies (some with a second version), artwork for everything, and a watch
/// history with things in progress and series being followed.
async fn big_library(pool: &sqlx::SqlitePool) {
    let media = r#"{"container":"mkv","duration":1500.0,"video":{"index":0,"codec":"h264","pix_fmt":"yuv420p","width":1920,"height":1080},"audio":[],"subtitles":[]}"#;
    let per_show = SEASONS * EPISODES;
    let script = format!(
        r#"
INSERT INTO libraries (id, name, kind, path) VALUES
  (1, 'TV', 'tv', '/lib/tv'), (2, 'Kids', 'mixed', '/lib/kids'), (3, 'Movies', 'movies', '/lib/movies');

WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {SHOWS})
INSERT INTO shows (id, folder, title, file_title, year, library_id)
SELECT i, '/lib/' || (CASE i % 2 WHEN 0 THEN 'tv' ELSE 'kids' END) || '/Show ' || i,
       'Show ' || i, 'Show ' || i, 1980 + i % 40, 1 + i % 2 FROM n;

WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < {SHOWS} * {per_show} - 1)
INSERT INTO items (kind, show_id, season, episode, title, file_title, file_season, file_episode,
                   path, size, mtime, media, library_id)
SELECT 'episode', i / {per_show} + 1, (i % {per_show}) / {EPISODES} + 1, i % {EPISODES} + 1,
       'Episode title ' || i, 'Episode title ' || i,
       (i % {per_show}) / {EPISODES} + 1, i % {EPISODES} + 1,
       '/lib/show' || (i / {per_show} + 1) || '/e' || i || '.mkv', 900000000, 0, '{media}',
       1 + (i / {per_show} + 1) % 2 FROM n;

WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {MOVIES} + {KIDS_MOVIES})
INSERT INTO items (kind, title, file_title, year, file_year, path, size, mtime, media, library_id)
SELECT 'movie', 'Film ' || i, 'Film ' || i, 1950 + i % 75, 1950 + i % 75,
       '/lib/movies/Film ' || i || '.mkv', 4000000000, 0, '{media}',
       CASE WHEN i > {MOVIES} THEN 2 ELSE 3 END FROM n;

-- Every 20th movie has a second, smaller copy.
INSERT INTO items (kind, title, file_title, year, file_year, path, size, mtime, media, library_id)
SELECT 'movie', title, file_title, year, file_year, path || '.copy.mkv', 1000000000, 0, media, library_id
FROM items WHERE kind = 'movie' AND id % 20 = 0;

INSERT INTO images (show_id, kind, source, path, version)
SELECT id, k.kind, 'local', '/img/s' || id || k.kind, 'v1' FROM shows, (SELECT 'poster' AS kind UNION ALL SELECT 'backdrop') k;
INSERT INTO images (item_id, kind, source, path, version)
SELECT id, CASE kind WHEN 'episode' THEN 'thumb' ELSE 'poster' END, 'local', '/img/i' || id, 'v1' FROM items;
INSERT INTO images (item_id, kind, source, path, version)
SELECT id, 'backdrop', 'local', '/img/b' || id, 'v1' FROM items WHERE kind = 'movie';

-- Age ratings on most titles (episodes take their series'), some unrated.
UPDATE shows SET age = CASE WHEN id % 7 = 0 THEN NULL ELSE (id % 4) * 5 END;
UPDATE items SET age = CASE WHEN show_id IS NOT NULL THEN (SELECT age FROM shows WHERE shows.id = items.show_id)
  WHEN id % 7 = 0 THEN NULL ELSE (id % 4) * 5 END;
"#
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(script))
        .execute(pool)
        .await
        .unwrap();
    svala_server::versions::regroup(pool).await.unwrap();
}

/// A watch history for user `user`: the first episodes of 60 series watched (so Next up has
/// 60 series to look at), 30 episodes and 30 movies in progress.
async fn history(pool: &sqlx::SqlitePool, user: i64) {
    let script = format!(
        r#"
INSERT INTO user_item_state (user_id, item_id, position_seconds, played, play_count, last_played_at)
SELECT {user}, id, 0, 1, 1, 1000 + id FROM items
WHERE kind = 'episode' AND show_id <= 60 AND season = 1 AND episode <= 4;
INSERT INTO user_item_state (user_id, item_id, position_seconds, played, play_count, last_played_at)
SELECT {user}, id, 600, 0, 0, 5000 + id FROM items
WHERE kind = 'episode' AND show_id BETWEEN 100 AND 129 AND season = 2 AND episode = 3;
INSERT INTO user_item_state (user_id, item_id, position_seconds, played, play_count, last_played_at)
SELECT {user}, id, 900, 0, 0, 6000 + id FROM items
WHERE kind = 'movie' AND version_of IS NULL AND id % 150 = 1;
"#
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(script))
        .execute(pool)
        .await
        .unwrap();
}

async fn kid_id(app: &App) -> i64 {
    json_call(app, "GET", "/api/v1/me", None).await["user"]["id"]
        .as_i64()
        .unwrap()
}

/// Median time of `runs` calls, after a few to warm up.
async fn median(app: &App, uri: &str, runs: usize) -> Duration {
    for _ in 0..3 {
        json_call(app, "GET", uri, None).await;
    }
    let mut times: Vec<Duration> = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t = Instant::now();
        json_call(app, "GET", uri, None).await;
        times.push(t.elapsed());
    }
    times.sort();
    times[runs / 2]
}

#[tokio::test(flavor = "multi_thread")]
async fn hot_endpoints_stay_within_budget() {
    if std::env::var("SVALA_SPEED").as_deref() != Ok("1") {
        eprintln!("skipped: set SVALA_SPEED=1 and build with --release to check speed budgets");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let pool = db::open(&tmp.path().join("svala.db")).await.unwrap();
    big_library(&pool).await;
    let env = Env {
        root: tmp.path().to_owned(),
        pool: pool.clone(),
        _tmp: tmp,
    };
    let app = app(&env, false).await;
    let me = json_call(&app, "GET", "/api/v1/me", None).await["user"]["id"]
        .as_i64()
        .unwrap();
    history(&pool, me).await;

    let show = SHOWS / 2;
    let movie: i64 = sqlx::query_scalar("SELECT MIN(id) FROM items WHERE kind = 'movie'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let home = json_call(&app, "GET", "/api/v1/me/home?limit=24", None).await;
    let rows: Vec<&str> = home["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        rows,
        [
            "continue_watching",
            "next_up",
            "library-2",
            "library-3",
            "library-1"
        ],
        "the synthetic library should fill every kind of Home row"
    );

    // Budgets: what a client may wait for one screen's data, server side, on a CI runner.
    let checks: &[(&str, String, u64)] = &[
        ("Home", "/api/v1/me/home?limit=24".into(), 50),
        (
            "Series in a library",
            "/api/v1/series?library_id=1&limit=100".into(),
            25,
        ),
        (
            "Movies in a library",
            "/api/v1/movies?library_id=3&limit=100".into(),
            25,
        ),
        (
            "Search movies",
            "/api/v1/movies?q=Film%2012&limit=100".into(),
            25,
        ),
        ("A series", format!("/api/v1/series/{show}"), 10),
        (
            "A series' episodes",
            format!("/api/v1/series/{show}/episodes?limit=500"),
            25,
        ),
        ("An item", format!("/api/v1/items/{movie}"), 10),
        (
            "Continue watching",
            "/api/v1/me/continue-watching?limit=24".into(),
            20,
        ),
        ("Next up", "/api/v1/me/next-up?limit=24".into(), 25),
    ];
    // A child's profile with an age limit, whose every query checks ratings.
    let kid = json_call(
        &app,
        "POST",
        "/api/v1/users",
        Some(serde_json::json!({ "name": "Kid", "role": "member", "age_limit": { "max_age": 7, "show_unrated": true } })),
    )
    .await;
    let (_, body) = call(
        &app.as_token(None),
        "POST",
        "/api/v1/auth/sessions",
        Some(serde_json::json!({ "user_id": kid["id"] })),
    )
    .await;
    let kid =
        app.as_token(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["token"].as_str());
    history(&pool, kid_id(&kid).await).await;
    let kid_checks: &[(&str, String, u64)] = &[
        ("Home (age limit)", "/api/v1/me/home?limit=24".into(), 50),
        (
            "Series (age limit)",
            "/api/v1/series?library_id=2&limit=100".into(),
            25,
        ),
        (
            "Movies (age limit)",
            "/api/v1/movies?library_id=2&limit=100".into(),
            25,
        ),
        (
            "Next up (age limit)",
            "/api/v1/me/next-up?limit=24".into(),
            25,
        ),
    ];

    let mut over = vec![];
    println!("{:<22} {:>9} {:>8}", "endpoint", "median", "budget");
    let all = checks
        .iter()
        .map(|c| (&app, c))
        .chain(kid_checks.iter().map(|c| (&kid, c)));
    for (app, (name, uri, budget)) in all {
        let t = median(app, uri, 15).await;
        let ms = t.as_secs_f64() * 1000.0;
        println!("{name:<22} {ms:>7.1}ms {budget:>6}ms");
        if ms > *budget as f64 {
            over.push(format!("{name} ({uri}): {ms:.1} ms, budget {budget} ms"));
        }
    }
    assert!(
        over.is_empty(),
        "over the speed budget:\n{}",
        over.join("\n")
    );
}
