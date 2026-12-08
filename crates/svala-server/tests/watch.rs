//! End-to-end tests for watch state: progress, played, continue watching and next up.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use svala_server::scan;

/// Adds S01E01, S01E03 and S02E01 (copies of the 5-second fixture episode S01E02) and rescans.
async fn more_episodes(env: &Env) {
    let show = env.root.join("TV").join("Test Show (2020)");
    let src = show.join("Season 01").join("Test.Show.S01E02.mkv");
    std::fs::copy(&src, show.join("Season 01").join("Test.Show.S01E01.mkv")).unwrap();
    std::fs::copy(&src, show.join("Season 01").join("Test.Show.S01E03.mkv")).unwrap();
    std::fs::create_dir_all(show.join("Season 02")).unwrap();
    std::fs::copy(&src, show.join("Season 02").join("Test.Show.S02E01.mkv")).unwrap();
    let stats = scan::scan(&env.pool, &env.root.join("TV"), scan::LibKind::Tv, 2)
        .await
        .unwrap();
    assert_eq!((stats.files, stats.errors), (4, 0));
}

fn ids(page: &Value) -> Vec<(i64, i64)> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["season_number"].as_i64().unwrap(),
                i["episode_number"].as_i64().unwrap(),
            )
        })
        .collect()
}

async fn progress(app: &App, id: i64, pos: f64) -> Value {
    json_call(
        app,
        "PUT",
        &format!("/api/v1/me/items/{id}/progress"),
        Some(json!({ "position_seconds": pos })),
    )
    .await
}

#[tokio::test]
async fn watch_state_drives_continue_watching_and_next_up() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    more_episodes(&env).await;
    let app = app(&env, false).await;
    let series = json_call(&app, "GET", "/api/v1/series", None).await["items"][0].clone();
    let sid = series["id"].as_i64().unwrap();
    assert_eq!(series["played_episode_count"], 0);
    let eps = json_call(&app, "GET", &format!("/api/v1/series/{sid}/episodes"), None).await;
    let ep = |s: i64, e: i64| {
        eps["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["season_number"] == s && i["episode_number"] == e)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let (e1, e2, e3) = (ep(1, 1), ep(1, 2), ep(1, 3));
    assert_eq!(
        eps["items"][0]["user_data"],
        json!({ "position_seconds": 0.0, "played": false, "play_count": 0, "last_played_at": null })
    );

    // Just opened: no resume point yet. Then part-way: continue watching.
    assert_eq!(progress(&app, e1, 0.2).await["position_seconds"], 0.0);
    let d = progress(&app, e1, 2.0).await;
    assert_eq!(
        (d["position_seconds"].as_f64(), d["played"].as_bool()),
        (Some(2.0), Some(false))
    );
    assert!(d["last_played_at"].is_string());
    let cont = json_call(&app, "GET", "/api/v1/me/continue-watching", None).await;
    assert_eq!(ids(&cont), [(1, 1)]);
    assert_eq!(
        cont["items"][0]["series_title"], series["title"],
        "episodes carry their series title"
    );
    assert_eq!(
        json_call(&app, "GET", "/api/v1/me/next-up", None).await["total"],
        0
    );
    let item = json_call(&app, "GET", &format!("/api/v1/items/{e1}"), None).await;
    assert_eq!(item["user_data"]["position_seconds"], 2.0);

    // Near the end: played, resume point gone, next up is E02.
    let d = progress(&app, e1, 4.8).await;
    assert_eq!(
        (
            d["played"].as_bool(),
            d["play_count"].as_i64(),
            d["position_seconds"].as_f64()
        ),
        (Some(true), Some(1), Some(0.0))
    );
    assert_eq!(
        json_call(&app, "GET", "/api/v1/me/continue-watching", None).await["total"],
        0
    );
    assert_eq!(
        ids(&json_call(&app, "GET", "/api/v1/me/next-up", None).await),
        [(1, 2)]
    );

    // E02 in progress: it's in continue watching, so not in next up.
    progress(&app, e2, 2.0).await;
    assert_eq!(
        ids(&json_call(&app, "GET", "/api/v1/me/continue-watching", None).await),
        [(1, 2)]
    );
    assert_eq!(
        json_call(&app, "GET", "/api/v1/me/next-up", None).await["total"],
        0
    );

    // Marking E02 played moves next up to E03; E03 → season 2.
    json_call(&app, "PUT", &format!("/api/v1/me/items/{e2}/played"), None).await;
    assert_eq!(
        ids(&json_call(&app, "GET", "/api/v1/me/next-up", None).await),
        [(1, 3)]
    );
    json_call(&app, "PUT", &format!("/api/v1/me/items/{e3}/played"), None).await;
    assert_eq!(
        ids(&json_call(&app, "GET", "/api/v1/me/next-up", None).await),
        [(2, 1)]
    );
    assert_eq!(
        json_call(&app, "GET", &format!("/api/v1/series/{sid}"), None).await["played_episode_count"],
        3
    );

    // Unplayed clears state for that item only.
    let d = json_call(
        &app,
        "DELETE",
        &format!("/api/v1/me/items/{e3}/played"),
        None,
    )
    .await;
    assert_eq!(d["played"], false);
    assert_eq!(
        ids(&json_call(&app, "GET", "/api/v1/me/next-up", None).await),
        [(1, 3)]
    );

    // Whole series.
    let s = json_call(
        &app,
        "PUT",
        &format!("/api/v1/me/series/{sid}/played"),
        None,
    )
    .await;
    assert_eq!(s["played_episode_count"], 4);
    assert_eq!(
        json_call(&app, "GET", "/api/v1/me/next-up", None).await["total"],
        0
    );
    let s = json_call(
        &app,
        "DELETE",
        &format!("/api/v1/me/series/{sid}/played"),
        None,
    )
    .await;
    assert_eq!(s["played_episode_count"], 0);
    // Play counts survive marking unplayed.
    let item = json_call(&app, "GET", &format!("/api/v1/items/{e1}"), None).await;
    assert_eq!(
        (
            item["user_data"]["played"].as_bool(),
            item["user_data"]["play_count"].as_i64()
        ),
        (Some(false), Some(1))
    );

    // Validation.
    let (status, _) = call(
        &app,
        "PUT",
        &format!("/api/v1/me/items/{e1}/progress"),
        Some(json!({ "position_seconds": -1 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &app,
        "PUT",
        "/api/v1/me/items/999999/progress",
        Some(json!({ "position_seconds": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn watch_state_is_per_user_and_respects_access() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let admin = app(&env, false).await;
    let libs = json_call(&admin, "GET", "/api/v1/libraries", None).await;
    let movies = libs["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "Movies")
        .unwrap()["id"]
        .clone();
    let kid = json_call(
        &admin,
        "POST",
        "/api/v1/users",
        Some(json!({ "name": "Kid", "role": "member", "library_access": { "all": false, "library_ids": [movies] } })),
    )
    .await;
    let anon = admin.as_token(None);
    let (_, body) = call(
        &anon,
        "POST",
        "/api/v1/auth/sessions",
        Some(json!({ "user_id": kid["id"] })),
    )
    .await;
    let session: Value = serde_json::from_slice(&body).unwrap();
    let kid = admin.as_token(session["token"].as_str());

    let movie = json_call(&admin, "GET", "/api/v1/movies", None).await["items"][0]["id"]
        .as_i64()
        .unwrap();
    let episode = json_call(&admin, "GET", "/api/v1/series", None).await["items"][0]["id"]
        .as_i64()
        .unwrap();
    let episode = json_call(
        &admin,
        "GET",
        &format!("/api/v1/series/{episode}/episodes"),
        None,
    )
    .await["items"][0]["id"]
        .as_i64()
        .unwrap();

    progress(&admin, movie, 2.0).await;
    assert_eq!(
        json_call(&admin, "GET", "/api/v1/me/continue-watching", None).await["total"],
        1
    );
    assert_eq!(
        json_call(&kid, "GET", "/api/v1/me/continue-watching", None).await["total"],
        0
    );
    let m = json_call(&kid, "GET", "/api/v1/movies", None).await;
    assert_eq!(m["items"][0]["user_data"]["position_seconds"], 0.0);

    // The kid can't record progress on items outside their libraries.
    let (status, _) = call(
        &kid,
        "PUT",
        &format!("/api/v1/me/items/{episode}/progress"),
        Some(json!({ "position_seconds": 2 })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &kid,
        "PUT",
        &format!("/api/v1/me/items/{episode}/played"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn home_lists_rows_in_order_and_leaves_out_empty_ones() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, false).await;
    let row_ids = |home: &Value| -> Vec<String> {
        home["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let libs = json_call(&app, "GET", "/api/v1/libraries", None).await;
    let lib_rows: Vec<String> = libs["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| format!("library-{}", l["id"]))
        .collect();

    // Nothing watched: just a row per library, browsed by poster.
    let home = json_call(&app, "GET", "/api/v1/me/home", None).await;
    assert_eq!(row_ids(&home), lib_rows);
    let row = &home["rows"][0];
    assert_eq!(
        (row["kind"].as_str(), row["style"].as_str()),
        (Some("library"), Some("poster"))
    );
    assert_eq!(row["library_id"], libs["items"][0]["id"]);
    let entries = row["entries"].as_array().unwrap();
    assert!(!entries.is_empty());
    assert!(
        entries.iter().all(|e| e.as_object().unwrap().len() == 1
            && (e["series"]["episode_count"].is_number() || e["item"]["kind"] == "movie")),
        "each entry is either a series or an item: {entries:?}"
    );

    // Started something: continue watching comes first, with the item and its progress.
    let ep = json_call(&app, "GET", "/api/v1/series", None).await["items"][0]["id"]
        .as_i64()
        .unwrap();
    let ep = json_call(&app, "GET", &format!("/api/v1/series/{ep}/episodes"), None).await["items"]
        [0]["id"]
        .as_i64()
        .unwrap();
    progress(&app, ep, 2.0).await;
    let home = json_call(&app, "GET", "/api/v1/me/home?limit=5", None).await;
    assert_eq!(row_ids(&home)[0], "continue_watching");
    assert_eq!(home["rows"][0]["style"], "wide");
    assert_eq!(home["rows"][0]["entries"][0]["item"]["id"], ep);
    assert_eq!(
        home["rows"][0]["entries"][0]["item"]["user_data"]["position_seconds"],
        2.0
    );

    let (status, _) = call(&app, "GET", "/api/v1/me/home?limit=0", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn versions_are_listed_once_and_parts_play_as_one() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    // A second version of the episode, and a film split over two files.
    let season = env
        .root
        .join("TV")
        .join("Test Show (2020)")
        .join("Season 01");
    let src = season.join("Test.Show.S01E02.mkv");
    std::fs::copy(&src, season.join("Test.Show.S01E02.Extended.mkv")).unwrap();
    let coll = env.root.join("Movies").join("Collection");
    std::fs::create_dir_all(&coll).unwrap();
    std::fs::copy(&src, coll.join("Made.Up.Film.2003.cd1.mkv")).unwrap();
    std::fs::copy(&src, coll.join("Made.Up.Film.2003.cd2.mkv")).unwrap();
    std::fs::copy(&src, coll.join("Another.Film.2004.mkv")).unwrap();
    scan::scan(&env.pool, &env.root.join("TV"), scan::LibKind::Tv, 2)
        .await
        .unwrap();
    scan::scan(
        &env.pool,
        &env.root.join("Movies"),
        scan::LibKind::Movies,
        2,
    )
    .await
    .unwrap();
    let app = app(&env, false).await;

    // One episode, with two versions sharing watch state.
    let series = json_call(&app, "GET", "/api/v1/series", None).await["items"][0].clone();
    assert_eq!(series["episode_count"], 1);
    let sid = series["id"].as_i64().unwrap();
    let eps = json_call(&app, "GET", &format!("/api/v1/series/{sid}/episodes"), None).await;
    assert_eq!(eps["total"], 1);
    let listed = eps["items"][0]["id"].as_i64().unwrap();
    assert_eq!(
        eps["items"][0]["versions"],
        json!([]),
        "lists leave versions out"
    );
    let item = json_call(&app, "GET", &format!("/api/v1/items/{listed}"), None).await;
    let versions = item["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0]["id"], listed);
    let other = versions[1]["id"].as_i64().unwrap();
    progress(&app, other, 2.0).await;
    let item = json_call(&app, "GET", &format!("/api/v1/items/{listed}"), None).await;
    assert_eq!(item["user_data"]["position_seconds"], 2.0);
    let cont = json_call(&app, "GET", "/api/v1/me/continue-watching", None).await;
    assert_eq!(cont["total"], 1);
    assert_eq!(cont["items"][0]["id"], listed);

    // The two parts are one film; finishing part 1 moves on, finishing part 2 finishes it.
    let movies = json_call(&app, "GET", "/api/v1/movies?q=Made", None).await;
    assert_eq!(movies["total"], 1);
    let film = &movies["items"][0];
    assert_eq!(film["title"], "Made Up Film");
    assert_eq!(film["part"], 1);
    let (p1, p2) = (
        film["id"].as_i64().unwrap(),
        film["next_part_id"].as_i64().unwrap(),
    );
    let d = progress(&app, p1, 4.9).await;
    assert_eq!(
        (d["played"].as_bool(), d["position_seconds"].as_f64()),
        (Some(false), Some(0.0))
    );
    let part2 = json_call(&app, "GET", &format!("/api/v1/items/{p2}"), None).await;
    assert_eq!(
        (part2["part"].as_i64(), part2["next_part_id"].as_i64()),
        (Some(2), None)
    );
    progress(&app, p2, 2.0).await;
    let cont = json_call(&app, "GET", "/api/v1/me/continue-watching", None).await;
    assert!(
        cont["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["id"] == p2)
    );
    progress(&app, p2, 4.9).await;
    let film = json_call(&app, "GET", &format!("/api/v1/items/{p1}"), None).await;
    assert_eq!(film["user_data"]["played"], true);
    assert_eq!(
        json_call(&app, "GET", "/api/v1/movies", None).await["total"],
        3
    );
}

#[tokio::test]
async fn hidden_items_leave_continue_watching_and_next_up_until_played_again() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    more_episodes(&env).await;
    let app = app(&env, false).await;
    let sid = json_call(&app, "GET", "/api/v1/series", None).await["items"][0]["id"]
        .as_i64()
        .unwrap();
    let eps = json_call(&app, "GET", &format!("/api/v1/series/{sid}/episodes"), None).await;
    let id = |n: usize| eps["items"][n]["id"].as_i64().unwrap();
    let (e1, e2) = (id(0), id(1));

    // Started e2; finished e1 (so e2 would be next up, but it's in progress: continue watching).
    progress(&app, e1, 4.9).await;
    progress(&app, e2, 2.0).await;
    let cont = json_call(&app, "GET", "/api/v1/me/continue-watching", None).await;
    assert_eq!(cont["total"], 1);
    let home = json_call(&app, "GET", "/api/v1/me/home", None).await;
    assert_eq!(home["rows"][0]["id"], "continue_watching");
    assert_eq!(home["rows"][0]["can_hide"], true);

    let (status, _) = call(&app, "PUT", &format!("/api/v1/me/items/{e2}/hidden"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let cont = json_call(&app, "GET", "/api/v1/me/continue-watching", None).await;
    assert_eq!(cont["total"], 0);
    // The resume point is kept, and it isn't offered as next up either.
    let item = json_call(&app, "GET", &format!("/api/v1/items/{e2}"), None).await;
    assert_eq!(item["user_data"]["position_seconds"], 2.0);
    assert_eq!(
        json_call(&app, "GET", "/api/v1/me/next-up", None).await["total"],
        0
    );

    // Undo, then hide again and play: back either way.
    call(
        &app,
        "DELETE",
        &format!("/api/v1/me/items/{e2}/hidden"),
        None,
    )
    .await;
    assert_eq!(
        json_call(&app, "GET", "/api/v1/me/continue-watching", None).await["total"],
        1
    );
    call(&app, "PUT", &format!("/api/v1/me/items/{e2}/hidden"), None).await;
    progress(&app, e2, 3.0).await;
    assert_eq!(
        json_call(&app, "GET", "/api/v1/me/continue-watching", None).await["total"],
        1
    );

    // Next up: finish e2; e3 is next. Hiding it removes it until another episode is played.
    progress(&app, e2, 4.9).await;
    let next = json_call(&app, "GET", "/api/v1/me/next-up", None).await;
    assert_eq!(next["total"], 1);
    let e3 = next["items"][0]["id"].as_i64().unwrap();
    call(&app, "PUT", &format!("/api/v1/me/items/{e3}/hidden"), None).await;
    assert_eq!(
        json_call(&app, "GET", "/api/v1/me/next-up", None).await["total"],
        0
    );

    let (status, _) = call(&app, "PUT", "/api/v1/me/items/999999/hidden", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_episode_knows_the_next_one() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    more_episodes(&env).await;
    // Two specials, which follow each other but never lead into or out of the regular seasons.
    let show = env.root.join("TV").join("Test Show (2020)");
    let src = show.join("Season 01").join("Test.Show.S01E02.mkv");
    std::fs::create_dir_all(show.join("Season 00")).unwrap();
    std::fs::copy(&src, show.join("Season 00").join("Test.Show.S00E01.mkv")).unwrap();
    std::fs::copy(&src, show.join("Season 00").join("Test.Show.S00E02.mkv")).unwrap();
    scan::scan(&env.pool, &env.root.join("TV"), scan::LibKind::Tv, 2)
        .await
        .unwrap();
    let app = app(&env, false).await;

    let series = json_call(&app, "GET", "/api/v1/series", None).await["items"][0]["id"].clone();
    let episodes = json_call(
        &app,
        "GET",
        &format!("/api/v1/series/{series}/episodes"),
        None,
    )
    .await;
    let id_of = |s: i64, e: i64| {
        episodes["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["season_number"] == s && i["episode_number"] == e)
            .unwrap_or_else(|| panic!("S{s}E{e} is listed"))["id"]
            .as_i64()
            .unwrap()
    };
    let next_of = async |s: i64, e: i64| {
        let item = json_call(&app, "GET", &format!("/api/v1/items/{}", id_of(s, e)), None).await;
        let n = &item["next_episode"];
        if n.is_null() {
            None
        } else {
            assert_eq!(
                n["id"].as_i64(),
                Some(id_of(
                    n["season_number"].as_i64().unwrap(),
                    n["episode_number"].as_i64().unwrap()
                ))
            );
            Some((
                n["season_number"].as_i64().unwrap(),
                n["episode_number"].as_i64().unwrap(),
            ))
        }
    };
    assert_eq!(next_of(1, 1).await, Some((1, 2)));
    assert_eq!(next_of(1, 3).await, Some((2, 1)), "on into the next season");
    assert_eq!(next_of(2, 1).await, None, "the last episode has none");
    assert_eq!(next_of(0, 1).await, Some((0, 2)));
    assert_eq!(
        next_of(0, 2).await,
        None,
        "specials don't lead into season 1"
    );

    // Movies have none.
    let movie = json_call(&app, "GET", "/api/v1/movies", None).await["items"][0]["id"].clone();
    let movie = json_call(&app, "GET", &format!("/api/v1/items/{movie}"), None).await;
    assert!(movie["next_episode"].is_null());
}

#[tokio::test]
async fn playing_the_next_episode_is_a_profile_setting() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, false).await;
    let me = json_call(&app, "GET", "/api/v1/me", None).await;
    assert_eq!(me["user"]["autoplay_next"], true, "on by default");

    let kid = json_call(
        &app,
        "POST",
        "/api/v1/users",
        Some(json!({ "name": "Kid", "role": "member", "autoplay_next": false })),
    )
    .await;
    assert_eq!(kid["autoplay_next"], false);
    let id = kid["id"].as_i64().unwrap();
    let kid = json_call(
        &app,
        "PATCH",
        &format!("/api/v1/users/{id}"),
        Some(json!({ "autoplay_next": true })),
    )
    .await;
    assert_eq!(kid["autoplay_next"], true);
}
