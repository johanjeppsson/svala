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

#[tokio::test]
async fn mixed_libraries_hold_series_and_movies() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let sample = env
        .root
        .join("Movies/Some Film (2001)/Some.Film.2001.1080p.mkv");
    let kids = env.root.join("Kids");
    for f in [
        "Loose Film.mkv",
        "Boxed Film (2010)/boxed.mkv",
        "A Collection/Alpha.Film.2005.mkv",
        "A Collection/Beta_Film_2006.mkv",
        "Parted Film/Parted.Film.cd1.mkv",
        "Parted Film/Parted.Film.cd2.mkv",
        "Cartoon/S01/Cartoon_S01E01_Pilot.mkv",
        "Cartoon/Season 2 (5.1)/Unnumbered.mkv",
    ] {
        let p = kids.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::copy(&sample, &p).unwrap();
    }
    scan::scan(&env.pool, &kids, scan::LibKind::Mixed, 2)
        .await
        .unwrap();
    let app = app(&env, false).await;

    let movies = json_call(&app, "GET", "/api/v1/movies?limit=100", None).await;
    let mut titles: Vec<(String, Option<i64>)> = movies["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["title"].as_str().unwrap().to_owned(), m["year"].as_i64()))
        .filter(|(t, _)| t != "Some Film") // from the movies library set up for every test
        .collect();
    titles.sort();
    assert_eq!(
        titles,
        [
            ("Alpha Film".to_owned(), Some(2005)),
            ("Beta Film".to_owned(), Some(2006)),
            ("Boxed Film".to_owned(), Some(2010)),
            ("Loose Film".to_owned(), None),
            ("Parted Film".to_owned(), None),
            ("Parted Film".to_owned(), None),
        ]
    );
    let series = json_call(&app, "GET", "/api/v1/series?q=Cartoon", None).await;
    assert_eq!(series["total"], 1);
    let eps = json_call(
        &app,
        "GET",
        &format!("/api/v1/series/{}/episodes", series["items"][0]["id"]),
        None,
    )
    .await;
    assert_eq!(eps["total"], 2);
    let libs = json_call(&app, "GET", "/api/v1/libraries", None).await;
    let kids_lib = libs["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "Kids")
        .unwrap();
    assert_eq!(kids_lib["kind"], "mixed");
}

#[tokio::test]
async fn a_library_can_change_kind() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let sample = env
        .root
        .join("Movies/Some Film (2001)/Some.Film.2001.1080p.mkv");
    let kids = env.root.join("Kids");
    for f in ["Loose Film.mkv", "Cartoon/S01/Cartoon_S01E01_Pilot.mkv"] {
        let p = kids.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::copy(&sample, &p).unwrap();
    }
    // Added as TV by mistake: the loose film becomes a "series" of its own.
    scan::scan(&env.pool, &kids, scan::LibKind::Tv, 2)
        .await
        .unwrap();
    let app = app(&env, false).await;
    let libs = json_call(&app, "GET", "/api/v1/libraries", None).await;
    let id = libs["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "Kids")
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let in_lib = |what: &str| format!("/api/v1/{what}?library_id={id}");
    assert_eq!(
        json_call(&app, "GET", &in_lib("series"), None).await["total"],
        2
    );
    assert_eq!(
        json_call(&app, "GET", &in_lib("movies"), None).await["total"],
        0
    );

    let lib = json_call(
        &app,
        "PATCH",
        &format!("/api/v1/libraries/{id}"),
        Some(json!({"kind": "mixed"})),
    )
    .await;
    assert_eq!(lib["kind"], "mixed");
    let scan = wait_for_job(&app, lib["active_scan_job_id"].as_i64().unwrap()).await;
    assert_eq!(scan["state"], "succeeded", "{scan}");
    assert_eq!(
        scan["scan_result"]["probed"], 0,
        "files aren't analysed again"
    );

    let series = json_call(&app, "GET", &in_lib("series"), None).await;
    assert_eq!(series["total"], 1);
    assert_eq!(series["items"][0]["title"], "Cartoon");
    let movies = json_call(&app, "GET", &in_lib("movies"), None).await;
    assert_eq!(movies["total"], 1);
    assert_eq!(movies["items"][0]["title"], "Loose Film");
    // Other libraries are left out.
    assert_eq!(
        json_call(&app, "GET", "/api/v1/movies", None).await["total"],
        2
    );
}
