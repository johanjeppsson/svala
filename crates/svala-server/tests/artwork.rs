//! End-to-end tests for artwork: local images are found by scans, exposed on series and items,
//! served resized, and hidden from profiles without access to the library.

mod common;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use common::*;
use serde_json::{Value, json};
use svala_server::scan;
use tower::ServiceExt;

fn save(path: &std::path::Path, w: u32, h: u32) {
    image::RgbImage::from_pixel(w, h, image::Rgb([200, 30, 30]))
        .save(path)
        .unwrap();
}

/// GET with the app's token; returns status, content type and body.
async fn fetch(app: &App, uri: &str) -> (StatusCode, String, Vec<u8>) {
    let mut req = Request::get(uri);
    if let Some(t) = &app.token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    let resp = app
        .router
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_owned())
        .unwrap_or_default();
    let status = resp.status();
    (
        status,
        ct,
        to_bytes(resp.into_body(), 64 << 20).await.unwrap().to_vec(),
    )
}

async fn rescan(env: &Env) {
    for (dir, kind) in [("TV", scan::LibKind::Tv), ("Movies", scan::LibKind::Movies)] {
        scan::scan(&env.pool, &env.root.join(dir), kind, 2)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn local_artwork_is_found_and_served() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let show = env.root.join("TV").join("Test Show (2020)");
    let film = env.root.join("Movies").join("Some Film (2001)");
    save(&show.join("poster.jpg"), 600, 900);
    save(&show.join("fanart.jpg"), 1920, 1080);
    save(
        &show.join("Season 01").join("Test.Show.S01E02-thumb.jpg"),
        640,
        360,
    );
    save(&film.join("Some.Film.2001.1080p-poster.jpg"), 1000, 1500);
    image::RgbaImage::from_pixel(400, 100, image::Rgba([0, 0, 0, 0]))
        .save(film.join("clearlogo.png"))
        .unwrap();
    rescan(&env).await;
    let app = app(&env, false).await;

    let series = &json_call(&app, "GET", "/api/v1/series", None).await["items"][0];
    let poster = series["images"]["poster"].as_str().expect("series poster");
    assert!(
        poster.starts_with("/api/v1/images/") && poster.contains("?v="),
        "{poster}"
    );
    assert!(series["images"]["backdrop"].is_string() && series["images"]["logo"].is_null());
    let ep = &json_call(
        &app,
        "GET",
        &format!("/api/v1/series/{}/episodes", series["id"]),
        None,
    )
    .await["items"][0];
    assert!(ep["images"]["thumb"].is_string(), "{ep}");
    assert_eq!(ep["series_images"]["poster"], series["images"]["poster"]);
    let movie = &json_call(&app, "GET", "/api/v1/movies", None).await["items"][0];
    assert!(
        movie["images"]["poster"].is_string() && movie["images"]["logo"].is_string(),
        "{movie}"
    );
    assert!(movie["series_images"].is_null());

    // Original, and resized (rounded up to a standard width, keeping the aspect ratio).
    let (status, ct, body) = fetch(&app, poster).await;
    assert_eq!((status, ct.as_str()), (StatusCode::OK, "image/jpeg"));
    assert_eq!(image::load_from_memory(&body).unwrap().width(), 600);
    let (status, ct, body) = fetch(&app, &format!("{poster}&width=300")).await;
    assert_eq!((status, ct.as_str()), (StatusCode::OK, "image/jpeg"));
    let img = image::load_from_memory(&body).unwrap();
    assert_eq!((img.width(), img.height()), (320, 480));
    // Transparent logos stay PNG.
    let logo = movie["images"]["logo"].as_str().unwrap();
    let (_, ct, _) = fetch(&app, &format!("{logo}&width=160")).await;
    assert_eq!(ct, "image/png");
    assert_eq!(
        fetch(&app, &format!("{poster}&width=0")).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        fetch(&app, "/api/v1/images/9999").await.0,
        StatusCode::NOT_FOUND
    );

    // A profile without access to the TV library can't fetch its artwork.
    let libs = json_call(&app, "GET", "/api/v1/libraries", None).await;
    let movies_lib = libs["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == "Movies")
        .unwrap()["id"]
        .clone();
    let kid = json_call(&app, "POST", "/api/v1/users", Some(json!({ "name": "Kid", "role": "member", "library_access": { "all": false, "library_ids": [movies_lib] } }))).await;
    let (_, body) = call(
        &app.as_token(None),
        "POST",
        "/api/v1/auth/sessions",
        Some(json!({ "user_id": kid["id"] })),
    )
    .await;
    let kid = app.as_token(serde_json::from_slice::<Value>(&body).unwrap()["token"].as_str());
    assert_eq!(fetch(&kid, poster).await.0, StatusCode::NOT_FOUND);
    assert_eq!(fetch(&kid, logo).await.0, StatusCode::OK);

    // Replacing a file changes its URL; deleting it removes it.
    std::fs::remove_file(show.join("fanart.jpg")).unwrap();
    save(&show.join("poster.jpg"), 700, 1050);
    let t = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(show.join("poster.jpg"))
        .unwrap()
        .set_modified(t)
        .unwrap();
    rescan(&env).await;
    let series2 = &json_call(&app, "GET", "/api/v1/series", None).await["items"][0];
    assert!(series2["images"]["backdrop"].is_null());
    let poster2 = series2["images"]["poster"].as_str().unwrap();
    assert_ne!(poster2, poster);
    assert_eq!(
        poster2.split('?').next(),
        poster.split('?').next(),
        "same image id, new version"
    );
}
