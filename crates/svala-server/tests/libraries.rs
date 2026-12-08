//! End-to-end tests for library management, scan jobs, folder browsing and scan settings.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};

fn code(body: &[u8]) -> String {
    serde_json::from_slice::<Value>(body).unwrap()["code"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// `<root>/Extra/Other Film (1999)/Other.Film.1999.mkv`, a copy of the fixture movie.
fn make_extra(env: &Env) -> std::path::PathBuf {
    let dir = env.root.join("Extra").join("Other Film (1999)");
    std::fs::create_dir_all(&dir).unwrap();
    let src = env
        .root
        .join("Movies")
        .join("Some Film (2001)")
        .join("Some.Film.2001.1080p.mkv");
    std::fs::copy(src, dir.join("Other.Film.1999.mkv")).unwrap();
    env.root.join("Extra").canonicalize().unwrap()
}

async fn add_library(app: &App, path: &std::path::Path) -> Value {
    json_call(
        app,
        "POST",
        "/api/v1/libraries",
        Some(json!({ "path": path, "kind": "movies" })),
    )
    .await
}

#[tokio::test]
async fn add_scan_rename_and_remove_a_library() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, false).await;
    let libs = json_call(&app, "GET", "/api/v1/libraries", None).await;
    assert_eq!(libs["total"], 2);
    assert!(
        libs["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["item_count"] == 1)
    );

    // Adding a library starts its first scan.
    let extra = make_extra(&env);
    let lib = add_library(&app, &extra).await;
    assert_eq!(lib["name"], "Extra");
    let id = lib["id"].as_i64().unwrap();
    let job = wait_for_job(
        &app,
        lib["active_scan_job_id"].as_i64().expect("scan queued"),
    )
    .await;
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(
        (job["kind"].as_str(), job["trigger"].as_str()),
        (Some("library_scan"), Some("library_added"))
    );
    assert_eq!(job["library_name"], "Extra");
    assert_eq!(
        (
            job["scan_result"]["files"].as_i64(),
            job["scan_result"]["probed"].as_i64()
        ),
        (Some(1), Some(1))
    );
    assert_eq!(job["progress_done"], 1);
    let lib = json_call(&app, "GET", &format!("/api/v1/libraries/{id}"), None).await;
    assert_eq!(lib["item_count"], 1);
    assert!(lib["last_scanned_at"].is_string());
    assert!(lib["active_scan_job_id"].is_null());
    assert_eq!(
        json_call(&app, "GET", "/api/v1/movies", None).await["total"],
        2
    );

    // Rescans are incremental, and return 202 with the job.
    let (status, body) = call(&app, "POST", &format!("/api/v1/libraries/{id}/scans"), None).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let job: Value = serde_json::from_slice(&body).unwrap();
    let job = wait_for_job(&app, job["id"].as_i64().unwrap()).await;
    assert_eq!(
        (
            job["scan_result"]["unchanged"].as_i64(),
            job["trigger"].as_str()
        ),
        (Some(1), Some("manual"))
    );
    // Cancelling a finished job changes nothing.
    let same = json_call(
        &app,
        "POST",
        &format!("/api/v1/system/jobs/{}/cancel", job["id"]),
        None,
    )
    .await;
    assert_eq!(same["state"], "succeeded");

    // Invalid folders.
    for (path, status, why) in [
        (extra.clone(), StatusCode::CONFLICT, "same folder"),
        (
            extra.join("Other Film (1999)"),
            StatusCode::CONFLICT,
            "inside a library",
        ),
        (
            env.root.canonicalize().unwrap(),
            StatusCode::CONFLICT,
            "contains libraries",
        ),
        (env.root.join("nope"), StatusCode::BAD_REQUEST, "missing"),
        ("relative/path".into(), StatusCode::BAD_REQUEST, "relative"),
    ] {
        let (got, body) = call(
            &app,
            "POST",
            "/api/v1/libraries",
            Some(json!({ "path": path, "kind": "tv" })),
        )
        .await;
        assert_eq!(got, status, "{why}: {}", String::from_utf8_lossy(&body));
    }

    // Rename; names are unique.
    let renamed = json_call(
        &app,
        "PATCH",
        &format!("/api/v1/libraries/{id}"),
        Some(json!({ "name": "Kids films" })),
    )
    .await;
    assert_eq!(renamed["name"], "Kids films");
    let (status, _) = call(
        &app,
        "PATCH",
        &format!("/api/v1/libraries/{id}"),
        Some(json!({ "name": "movies" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Removing drops its items (files stay) and keeps the job history.
    let movie = json_call(&app, "GET", "/api/v1/movies?q=Other", None).await["items"][0]["id"]
        .as_i64()
        .unwrap();
    json_call(
        &app,
        "PUT",
        &format!("/api/v1/me/items/{movie}/progress"),
        Some(json!({ "position_seconds": 2 })),
    )
    .await;
    let (status, _) = call(&app, "DELETE", &format!("/api/v1/libraries/{id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        json_call(&app, "GET", "/api/v1/movies", None).await["total"],
        1
    );
    assert_eq!(
        json_call(&app, "GET", "/api/v1/me/continue-watching", None).await["total"],
        0
    );
    assert!(
        extra
            .join("Other Film (1999)")
            .join("Other.Film.1999.mkv")
            .exists()
    );
    let jobs = json_call(&app, "GET", "/api/v1/system/jobs", None).await;
    assert_eq!(jobs["total"], 2);
    assert!(jobs["items"][0]["library_id"].is_null());
    let (status, _) = call(&app, "GET", &format!("/api/v1/libraries/{id}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_unmounted_share_doesnt_wipe_the_library() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, false).await;
    let extra = make_extra(&env);
    let lib = add_library(&app, &extra).await;
    wait_for_job(&app, lib["active_scan_job_id"].as_i64().unwrap()).await;

    // The share's mount point is still there, but empty.
    std::fs::remove_dir_all(extra.join("Other Film (1999)")).unwrap();
    let job = json_call(
        &app,
        "POST",
        &format!("/api/v1/libraries/{}/scans", lib["id"]),
        None,
    )
    .await;
    let job = wait_for_job(&app, job["id"].as_i64().unwrap()).await;
    assert_eq!(job["state"], "failed");
    assert!(job["error"].as_str().unwrap().contains("mounted"), "{job}");
    assert_eq!(
        json_call(&app, "GET", "/api/v1/movies", None).await["total"],
        2,
        "nothing removed"
    );
}

#[tokio::test]
async fn library_management_is_for_admins() {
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
    let (_, body) = call(
        &admin.as_token(None),
        "POST",
        "/api/v1/auth/sessions",
        Some(json!({ "user_id": kid["id"] })),
    )
    .await;
    let kid = admin.as_token(serde_json::from_slice::<Value>(&body).unwrap()["token"].as_str());

    assert_eq!(
        json_call(&kid, "GET", "/api/v1/libraries", None).await["total"],
        1
    );
    for (method, uri) in [
        ("POST", "/api/v1/libraries".to_string()),
        ("POST", format!("/api/v1/libraries/{movies}/scans")),
        ("DELETE", format!("/api/v1/libraries/{movies}")),
        ("GET", "/api/v1/system/jobs".to_string()),
        ("GET", "/api/v1/system/directories".to_string()),
        ("GET", "/api/v1/system/background-tasks".to_string()),
    ] {
        let body = (method == "POST").then(|| json!({ "path": "/", "kind": "tv" }));
        let body = if uri.ends_with("/scans") { None } else { body };
        let (status, b) = call(&kid, method, &uri, body).await;
        assert_eq!(
            (status, code(&b).as_str()),
            (StatusCode::FORBIDDEN, "forbidden"),
            "{method} {uri}"
        );
    }
}

#[tokio::test]
async fn browse_folders_and_scan_schedule() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, false).await;
    std::fs::create_dir_all(env.root.join(".hidden")).unwrap();
    let root = env.root.canonicalize().unwrap();
    let listing = json_call(
        &app,
        "GET",
        &format!("/api/v1/system/directories?path={}", root.display()),
        None,
    )
    .await;
    let names: Vec<&str> = listing["directories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"TV") && names.contains(&"Movies") && !names.contains(&".hidden"),
        "{names:?}"
    );
    assert_eq!(listing["parent"], root.parent().unwrap().to_str().unwrap());
    let top = json_call(&app, "GET", "/api/v1/system/directories", None).await;
    assert_eq!(
        (top["path"].as_str(), top["parent"].is_null()),
        (Some("/"), true)
    );
    let (status, _) = call(
        &app,
        "GET",
        "/api/v1/system/directories?path=relative",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Scan interval: default 60, configurable, 0 turns it off.
    assert_eq!(
        json_call(&app, "GET", "/api/v1/system/settings", None).await["library_scan_interval_minutes"],
        60
    );
    let s = json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({ "library_scan_interval_minutes": 0 })),
    )
    .await;
    assert_eq!(s["library_scan_interval_minutes"], 0);
    let tasks = json_call(&app, "GET", "/api/v1/system/background-tasks", None).await;
    assert_eq!(
        tasks["scheduled_scans"],
        json!({ "enabled": false, "interval_minutes": 0, "next_run_at": null })
    );
    assert_eq!(tasks["subtitle_extraction"]["enabled"], false);
    let (status, _) = call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({ "library_scan_interval_minutes": 20000 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn age_limits_hide_titles_rated_older() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let admin = app(&env, false).await;
    let ids = |v: &Value| -> Vec<i64> {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["id"].as_i64().unwrap())
            .collect()
    };
    let film = ids(&json_call(&admin, "GET", "/api/v1/movies", None).await)[0];
    let show = ids(&json_call(&admin, "GET", "/api/v1/series", None).await)[0];
    // As identification stores it; the series stays unrated.
    let rate = |age: i64| {
        let pool = env.pool.clone();
        async move {
            sqlx::query("UPDATE items SET meta = json_object('age', ?) WHERE id = ?")
                .bind(age)
                .bind(film)
                .execute(&pool)
                .await
                .unwrap();
            svala_server::db::refresh_display(&pool, false)
                .await
                .unwrap();
        }
    };
    rate(7).await;

    let kid = json_call(
        &admin,
        "POST",
        "/api/v1/users",
        Some(json!({ "name": "Kid", "role": "member", "age_limit": { "max_age": 7 } })),
    )
    .await;
    assert_eq!(
        kid["age_limit"],
        json!({ "max_age": 7, "show_unrated": false })
    );
    let (_, body) = call(
        &admin.as_token(None),
        "POST",
        "/api/v1/auth/sessions",
        Some(json!({ "user_id": kid["id"] })),
    )
    .await;
    let kid_app = admin.as_token(serde_json::from_slice::<Value>(&body).unwrap()["token"].as_str());
    let seen = |path: &'static str| {
        let kid_app = &kid_app;
        async move { ids(&json_call(kid_app, "GET", path, None).await) }
    };
    assert_eq!(seen("/api/v1/movies").await, [film]);
    assert!(seen("/api/v1/series").await.is_empty(), "unrated");
    let (status, _) = call(
        &kid_app,
        "GET",
        &format!("/api/v1/series/{show}/episodes"),
        None,
    )
    .await;
    assert!(
        status == StatusCode::NOT_FOUND
            || json_call(
                &kid_app,
                "GET",
                &format!("/api/v1/series/{show}/episodes"),
                None
            )
            .await["total"]
                == 0,
        "an unrated series' episodes are hidden too"
    );

    // Unrated titles too, when allowed.
    let patch = |limit: Value| {
        let admin = &admin;
        let uri = format!("/api/v1/users/{}", kid["id"]);
        async move { call(admin, "PATCH", &uri, Some(json!({ "age_limit": limit }))).await }
    };
    patch(json!({ "max_age": 7, "show_unrated": true })).await;
    assert_eq!(seen("/api/v1/series").await, [show]);

    // Rated older than the limit: gone, and can't be opened.
    rate(15).await;
    assert!(seen("/api/v1/movies").await.is_empty());
    let (status, _) = call(&kid_app, "GET", &format!("/api/v1/items/{film}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // No limit: everything.
    patch(json!({ "max_age": null })).await;
    assert_eq!(seen("/api/v1/movies").await, [film]);
    let (status, _) = patch(json!({ "max_age": 99 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
