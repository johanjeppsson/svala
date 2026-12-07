//! Names come from file and folder names; NFO files are an optional extra source.

mod common;

use common::*;
use serde_json::json;
use svala_server::scan;

#[tokio::test]
async fn nfo_files_are_optional() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    // A movie whose folder carries a provider id, Jellyfin-style.
    let film = env
        .root
        .join("Movies")
        .join("Other Film (1999) [tmdbid-4242]");
    std::fs::create_dir_all(&film).unwrap();
    std::fs::copy(
        env.root
            .join("Movies/Some Film (2001)/Some.Film.2001.1080p.mkv"),
        film.join("Other.Film.1999.mkv"),
    )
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

    // With NFOs (the default): their titles and ids, plus ids from folder names.
    let show = &json_call(&app, "GET", "/api/v1/series", None).await["items"][0];
    assert_eq!(
        (show["title"].as_str(), show["year"].as_i64()),
        (Some("The Test Show"), Some(2020))
    );
    assert_eq!(show["provider_ids"]["tvdb"], "111111");
    let ep_url = format!("/api/v1/series/{}/episodes", show["id"]);
    let ep = &json_call(&app, "GET", &ep_url, None).await["items"][0];
    assert_eq!(ep["title"], "Second Episode");
    let other = &json_call(&app, "GET", "/api/v1/movies?q=Other", None).await["items"][0];
    assert_eq!(
        (other["title"].as_str(), other["year"].as_i64()),
        (Some("Other Film"), Some(1999))
    );
    assert_eq!(other["provider_ids"], json!({ "tmdb": "4242" }));

    // Without: only what the file and folder names say. Applies at once, no rescan.
    let s = json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({ "use_nfo_metadata": false })),
    )
    .await;
    assert_eq!(s["use_nfo_metadata"], false);
    let show = &json_call(&app, "GET", "/api/v1/series", None).await["items"][0];
    assert_eq!(
        (show["title"].as_str(), show["year"].as_i64()),
        (Some("Test Show"), Some(2020))
    );
    assert_eq!(show["provider_ids"], json!({}));
    let ep = &json_call(&app, "GET", &ep_url, None).await["items"][0];
    assert_eq!(
        (
            ep["title"].as_str(),
            ep["season_number"].as_i64(),
            ep["episode_number"].as_i64(),
            ep["overview"].is_null()
        ),
        (Some("Episode 2"), Some(1), Some(2), true)
    );
    let other = &json_call(&app, "GET", "/api/v1/movies?q=Other", None).await["items"][0];
    assert_eq!(
        other["provider_ids"],
        json!({ "tmdb": "4242" }),
        "folder ids are always used"
    );

    // Rescans keep the setting.
    scan::scan(&env.pool, &env.root.join("TV"), scan::LibKind::Tv, 2)
        .await
        .unwrap();
    let show = &json_call(&app, "GET", "/api/v1/series", None).await["items"][0];
    assert_eq!(show["title"], "Test Show");
    json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({ "use_nfo_metadata": true })),
    )
    .await;
    let show = &json_call(&app, "GET", "/api/v1/series", None).await["items"][0];
    assert_eq!(show["title"], "The Test Show");
}

#[tokio::test]
async fn libraries_scanned_before_the_change_get_names_rederived() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    // As if scanned by an older version: names taken from NFOs, no file-name sources.
    sqlx::query("UPDATE items SET file_title = 'stale', file_season = NULL, file_episode = NULL")
        .execute(&env.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE libraries SET names_version = 0")
        .execute(&env.pool)
        .await
        .unwrap();
    let stats = scan::scan(&env.pool, &env.root.join("TV"), scan::LibKind::Tv, 2)
        .await
        .unwrap();
    assert_eq!((stats.unchanged, stats.probed), (1, 0), "no re-probing");
    let (title, season, episode): (String, i64, i64) = sqlx::query_as(
        "SELECT file_title, file_season, file_episode FROM items WHERE kind = 'episode'",
    )
    .fetch_one(&env.pool)
    .await
    .unwrap();
    assert_eq!((title.as_str(), season, episode), ("Episode 2", 1, 2));
}
