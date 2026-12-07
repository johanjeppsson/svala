//! End-to-end tests over a tiny generated library: scan → DB → plan → API → streaming → subtitles.
//!
//! Requires `ffmpeg`/`ffprobe` with libx264. If they are missing the tests are skipped, unless
//! `SVALA_REQUIRE_FFMPEG=1` is set (as in CI), in which case they fail.

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use svala_server::plan::{Mode, builtin_profile};
use svala_server::{db, plan, scan, stream, subs};

#[tokio::test]
async fn scan_reads_nfo_sidecars_and_streams() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let all = db::ListParams {
        q: None,
        offset: 0,
        limit: 100,
    };
    let (shows, _) = db::list_series(&env.pool, &all, None, db::Access::ALL)
        .await
        .unwrap();
    assert_eq!(shows.len(), 1);
    assert_eq!(shows[0].title, "The Test Show");
    assert!(shows[0].ids.contains("111111"));

    let (eps, _) = db::list_episodes(&env.pool, shows[0].id, None, &all, db::Access::ALL)
        .await
        .unwrap();
    assert_eq!(eps.len(), 1, "junk under @eaDir must be skipped");
    let ep = &eps[0];
    assert_eq!(
        (ep.title.as_str(), ep.season, ep.episode),
        ("Second Episode", Some(1), Some(2))
    );

    let media = ep.media().unwrap();
    assert_eq!(media.container, "mkv");
    assert_eq!(media.video.as_ref().unwrap().codec, "h264");
    assert_eq!(media.audio[0].codec, "ac3");
    assert_eq!(media.subtitles.len(), 2);
    let sidecars = ep.sidecars();
    assert_eq!(sidecars.len(), 1);
    assert_eq!(sidecars[0].language.as_deref(), Some("sv"));

    // Chrome: MKV + AC-3 → audio-only transcode. Android TV plays it directly.
    let p = plan::plan(&media, &builtin_profile("chrome").unwrap(), None);
    assert_eq!(p.mode, Mode::AudioTranscode);
    assert!(p.video_copy && !p.audio_copy);
    assert_eq!(
        plan::plan(&media, &builtin_profile("android-tv").unwrap(), None).mode,
        Mode::DirectPlay
    );

    // Rescan: nothing changed, nothing re-probed.
    let again = scan::scan(&env.pool, &env.root.join("TV"), scan::LibKind::Tv, 2)
        .await
        .unwrap();
    assert_eq!((again.unchanged, again.probed), (1, 0));
}

#[tokio::test]
async fn api_plan_stream_and_subtitles() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, false).await;
    let show = &json_call(&app, "GET", "/api/v1/series", None).await["items"][0];
    let ep = &json_call(
        &app,
        "GET",
        &format!("/api/v1/series/{}/episodes", show["id"]),
        None,
    )
    .await["items"][0];
    let id = ep["id"].as_i64().unwrap();

    let plan = json_call(
        &app,
        "POST",
        &format!("/api/v1/items/{id}/playback-plan"),
        Some(json!({ "capabilities": chrome_caps() })),
    )
    .await;
    assert_eq!(plan["mode"], "audio_transcode");
    assert_eq!(
        (plan["video"].as_str(), plan["audio"].as_str()),
        (Some("copy"), Some("transcode"))
    );
    assert_eq!(plan["seek_method"], "restart");
    assert!(
        plan["summary"]
            .as_str()
            .unwrap()
            .starts_with("Audio-only transcode")
    );
    assert!(
        plan["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r.as_str().unwrap().contains("AC-3"))
    );
    let subs = plan["subtitles"].as_array().unwrap();
    assert_eq!(subs.len(), 3, "1 sidecar + 2 embedded");

    // Stream: fragmented MP4 with H.264 copied and audio converted to AAC.
    let url = plan["url"].as_str().unwrap();
    let (status, bytes) = call(&app, "GET", url, None).await;
    assert_eq!(status, StatusCode::OK);
    let out = env.root.join("out.mp4");
    std::fs::write(&out, &bytes).unwrap();
    let probed = svala_server::probe::probe(&out).await.unwrap();
    assert_eq!(probed.video.unwrap().codec, "h264");
    assert_eq!(probed.audio[0].codec, "aac");

    // Embedded subtitles: both tracks are extracted in one pass and served as WebVTT.
    for (lang, text) in [("eng", "Hello there"), ("swe", "Hej där")] {
        let s = subs
            .iter()
            .find(|s| s["language"] == lang && s["source"] == "embedded")
            .unwrap();
        let (status, vtt) = call(&app, "GET", s["url"].as_str().unwrap(), None).await;
        assert_eq!(status, StatusCode::OK);
        let vtt = String::from_utf8(vtt).unwrap();
        assert!(
            vtt.starts_with("WEBVTT") && vtt.contains(text),
            "{lang}: {vtt}"
        );
    }
    // Sidecar in Windows-1252 is decoded correctly.
    let sidecar = subs.iter().find(|s| s["id"] == "external-0").unwrap();
    let (_, vtt) = call(&app, "GET", sidecar["url"].as_str().unwrap(), None).await;
    assert!(String::from_utf8(vtt).unwrap().contains("Hej på dig"));

    // The next plan reports the subtitles as ready.
    let plan = json_call(
        &app,
        "POST",
        &format!("/api/v1/items/{id}/playback-plan"),
        Some(json!({ "capabilities": chrome_caps() })),
    )
    .await;
    assert_eq!(plan["subtitles_ready"], true);
}

#[tokio::test]
async fn background_subtitle_setting_persists_and_worker_extracts() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, true).await;
    assert_eq!(
        json_call(&app, "GET", "/api/v1/system/settings", None).await["background_subtitle_extraction"],
        true
    );

    let off = json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({ "background_subtitle_extraction": false })),
    )
    .await;
    assert_eq!(off["background_subtitle_extraction"], false);
    assert_eq!(
        db::get_setting::<bool>(&env.pool, subs::SETTING_BACKGROUND)
            .await
            .unwrap(),
        Some(false)
    );
    assert_eq!(
        json_call(&app, "GET", "/api/v1/system/background-tasks", None).await["subtitle_extraction"]
            ["enabled"],
        false
    );

    // With the worker enabled it extracts the episode's subtitles on its own.
    let store = Arc::new(subs::SubStore::new(env.root.join("cache/worker")));
    store.set_background_enabled(true);
    let item = db::all_items(&env.pool).await.unwrap().remove(0);
    let worker = tokio::spawn(subs::run_worker(
        store.clone(),
        env.pool.clone(),
        stream::Limits::new(1, 1),
    ));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !store.is_ready(&item) {
        assert!(
            std::time::Instant::now() < deadline,
            "worker did not extract subtitles in time"
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    worker.abort();
}

#[tokio::test]
async fn errors_are_problem_details() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, false).await;
    let check = |status: StatusCode, code: &'static str| {
        move |(got, body): (StatusCode, Vec<u8>)| {
            assert_eq!(got, status, "{}", String::from_utf8_lossy(&body));
            let p: Value = serde_json::from_slice(&body).expect("problem JSON body");
            assert_eq!(p["code"], code);
            assert_eq!(p["status"], status.as_u16());
            assert!(p["detail"].as_str().is_some_and(|d| !d.is_empty()));
        }
    };
    // Unknown route, unknown resource.
    check(StatusCode::NOT_FOUND, "not_found")(call(&app, "GET", "/api/v1/nope", None).await);
    check(StatusCode::NOT_FOUND, "not_found")(
        call(&app, "GET", "/api/v1/items/999999", None).await,
    );
    check(StatusCode::NOT_FOUND, "not_found")(
        call(&app, "GET", "/api/v1/series/999999/episodes", None).await,
    );
    // Extractor rejections (bad path parameter, bad query, bad JSON) use the same format.
    check(StatusCode::BAD_REQUEST, "bad_request")(
        call(&app, "GET", "/api/v1/items/abc", None).await,
    );
    check(StatusCode::BAD_REQUEST, "bad_request")(
        call(&app, "GET", "/api/v1/series?limit=0", None).await,
    );
    let id = db::all_items(&env.pool).await.unwrap()[0].id;
    let (status, body) = call(
        &app,
        "POST",
        &format!("/api/v1/items/{id}/playback-plan"),
        Some(json!({ "nope": 1 })),
    )
    .await;
    assert!(status.is_client_error());
    assert!(serde_json::from_slice::<Value>(&body).unwrap()["code"].is_string());
    check(StatusCode::BAD_REQUEST, "bad_request")(
        call(
            &app,
            "POST",
            &format!("/api/v1/items/{id}/playback-plan"),
            Some(json!({ "capabilities": chrome_caps(), "audio_stream_index": 99 })),
        )
        .await,
    );
    check(StatusCode::BAD_REQUEST, "bad_request")(
        call(
            &app,
            "PATCH",
            "/api/v1/system/settings",
            Some(json!({ "unknown_setting": true })),
        )
        .await,
    );
    // Lists are envelopes and honour paging.
    let page = json_call(&app, "GET", "/api/v1/series?limit=1&q=test", None).await;
    assert_eq!(
        (
            page["items"].as_array().unwrap().len(),
            page["total"].as_i64()
        ),
        (1, Some(1))
    );
    let none = json_call(&app, "GET", "/api/v1/series?q=does-not-exist", None).await;
    assert_eq!(
        (
            none["items"].as_array().unwrap().len(),
            none["total"].as_i64()
        ),
        (0, Some(0))
    );
}
