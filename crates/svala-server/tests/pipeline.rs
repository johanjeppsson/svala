//! End-to-end tests over a tiny generated library: scan → DB → plan → API → streaming → subtitles.
//!
//! Requires `ffmpeg`/`ffprobe` with libx264. If they are missing the tests are skipped, unless
//! `SVALA_REQUIRE_FFMPEG=1` is set (as in CI), in which case they fail.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use svala_server::plan::{Mode, builtin_profile};
use svala_server::{api, db, plan, scan, stream, subs};
use tower::ServiceExt;

fn ffmpeg_available() -> bool {
    let ok = Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
        && Command::new("ffprobe")
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success());
    if !ok && std::env::var("SVALA_REQUIRE_FFMPEG").as_deref() == Ok("1") {
        panic!("ffmpeg/ffprobe not found but SVALA_REQUIRE_FFMPEG=1");
    }
    if !ok {
        eprintln!("skipping: ffmpeg/ffprobe not available");
    }
    ok
}

const SRT_EN: &str = "1\n00:00:01,000 --> 00:00:02,500\nHello there\n\n2\n00:00:03,000 --> 00:00:04,000\nSecond line\n";
const SRT_SV: &str = "1\n00:00:01,000 --> 00:00:02,500\nHej där\n";

/// Builds `<root>/TV/Test Show (2020)/Season 01/Test.Show.S01E02.mkv` (H.264 + AC-3 + two embedded
/// SRT tracks), a tvshow.nfo, an episode NFO and a Windows-1252 encoded Swedish sidecar subtitle.
fn make_library(root: &Path) -> PathBuf {
    let show = root.join("TV").join("Test Show (2020)");
    let season = show.join("Season 01");
    std::fs::create_dir_all(&season).unwrap();
    std::fs::write(root.join("en.srt"), SRT_EN).unwrap();
    std::fs::write(root.join("sv.srt"), SRT_SV).unwrap();
    let video = season.join("Test.Show.S01E02.mkv");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=5:size=320x240:rate=25",
        ])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=5"])
        .arg("-i")
        .arg(root.join("en.srt"))
        .arg("-i")
        .arg(root.join("sv.srt"))
        .args(["-map", "0", "-map", "1", "-map", "2", "-map", "3"])
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .args(["-c:a", "ac3", "-ac", "2", "-c:s", "srt"])
        .args([
            "-metadata:s:a:0",
            "language=eng",
            "-metadata:s:s:0",
            "language=eng",
            "-metadata:s:s:1",
            "language=swe",
        ])
        .arg(&video)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg fixture generation failed");

    std::fs::write(
        show.join("tvshow.nfo"),
        r#"<?xml version="1.0" encoding="utf-8"?>
<tvshow><title>The Test Show</title><year>2020</year><uniqueid type="tvdb">111111</uniqueid></tvshow>"#,
    )
    .unwrap();
    std::fs::write(
        season.join("Test.Show.S01E02.nfo"),
        "<episodedetails><title>Second Episode</title><season>1</season><episode>2</episode></episodedetails>",
    )
    .unwrap();
    // "Hej på dig" in Windows-1252 (å = 0xE5), as many older Nordic subtitle files are.
    std::fs::write(
        season.join("Test.Show.S01E02.sv.srt"),
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\nHej p\xe5 dig\r\n",
    )
    .unwrap();
    // Noise that must be ignored by the scanner.
    std::fs::create_dir_all(show.join("@eaDir")).unwrap();
    std::fs::write(show.join("@eaDir").join("junk.mkv"), b"not a video").unwrap();
    video
}

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    pool: sqlx::SqlitePool,
}

async fn setup() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_owned();
    make_library(&root);
    let pool = db::open(&root.join("svala.db")).await.unwrap();
    let stats = scan::scan(&pool, &root.join("TV"), scan::LibKind::Tv, 2)
        .await
        .unwrap();
    assert_eq!((stats.files, stats.probed, stats.errors), (1, 1, 0));
    Env {
        _tmp: tmp,
        root,
        pool,
    }
}

fn app(env: &Env, background_subs: bool) -> axum::Router {
    let store = Arc::new(subs::SubStore::new(env.root.join("cache/subs")));
    store.set_background_enabled(background_subs);
    api::router(api::AppState {
        pool: env.pool.clone(),
        limits: stream::Limits::new(1, 2),
        sidecars: stream::SidecarCache::default(),
        subs: store,
    })
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Vec<u8>) {
    let mut req = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(v) => {
            req = req.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    (
        status,
        to_bytes(resp.into_body(), 64 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
}

async fn json_call(app: &axum::Router, method: &str, uri: &str, body: Option<Value>) -> Value {
    let (status, bytes) = call(app, method, uri, body).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{method} {uri}: {}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap()
}

fn chrome_caps() -> Value {
    serde_json::to_value(builtin_profile("chrome").unwrap()).unwrap()
}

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
    let (shows, _) = db::list_series(&env.pool, &all).await.unwrap();
    assert_eq!(shows.len(), 1);
    assert_eq!(shows[0].title, "The Test Show");
    assert!(shows[0].ids.contains("111111"));

    let (eps, _) = db::list_episodes(&env.pool, shows[0].id, None, &all)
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
    let app = app(&env, false);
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
    let app = app(&env, true);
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
        json_call(&app, "GET", "/api/v1/system/jobs", None).await["subtitle_extraction"]["enabled"],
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
    let app = app(&env, false);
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
