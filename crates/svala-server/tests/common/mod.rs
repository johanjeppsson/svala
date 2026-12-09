//! Shared helpers for end-to-end tests: a tiny generated media library and an HTTP test client.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use svala_server::plan::builtin_profile;
use svala_server::{api, db, scan, stream, subs};
use tower::ServiceExt;

pub fn ffmpeg_available() -> bool {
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
pub fn make_library(root: &Path) -> PathBuf {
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
    // A movie library with one film (same media as the episode).
    let film = root.join("Movies").join("Some Film (2001)");
    std::fs::create_dir_all(&film).unwrap();
    std::fs::copy(&video, film.join("Some.Film.2001.1080p.mkv")).unwrap();
    video
}

pub struct Env {
    pub _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub pool: sqlx::SqlitePool,
}

/// A scanned library: one TV episode (in a "TV" library) and one movie (in a "Movies" library).
pub async fn setup() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_owned();
    make_library(&root);
    let pool = db::open(&root.join("svala.db")).await.unwrap();
    let stats = scan::scan(&pool, &root.join("TV"), scan::LibKind::Tv, 2)
        .await
        .unwrap();
    assert_eq!((stats.files, stats.probed, stats.errors), (1, 1, 0));
    let stats = scan::scan(&pool, &root.join("Movies"), scan::LibKind::Movies, 2)
        .await
        .unwrap();
    assert_eq!((stats.files, stats.errors), (1, 0));
    Env {
        _tmp: tmp,
        root,
        pool,
    }
}

/// The router plus the token used for requests (the first admin's, unlocked, by default).
#[derive(Clone)]
pub struct App {
    pub router: axum::Router,
    pub token: Option<String>,
}

impl App {
    pub fn as_token(&self, token: Option<&str>) -> App {
        App {
            router: self.router.clone(),
            token: token.map(str::to_owned),
        }
    }
}

pub const ADMIN_PASSWORD: &str = "correct horse battery";

/// Router over `env`, with the first admin created via `POST /setup`.
pub async fn app(env: &Env, background_subs: bool) -> App {
    app_with(env, background_subs, Default::default()).await
}

/// Like `app`, with identification reaching TMDB (or a stand-in) as configured.
pub async fn app_with(
    env: &Env,
    background_subs: bool,
    identify: svala_server::identify::Config,
) -> App {
    let store = Arc::new(subs::SubStore::new(env.root.join("cache/subs")));
    store.set_background_enabled(background_subs);
    let router = api::router(
        api::AppState::new(
            env.pool.clone(),
            stream::Limits::new(1, 2),
            store,
            svala_server::jobs::JobRunner::start_with(env.pool.clone(), identify)
                .await
                .unwrap(),
        )
        .with_paths(api::ServerPaths {
            backup_dir: Some(env.root.join("backups")),
            apps_dir: Some(env.root.join("apps")),
            ..Default::default()
        }),
    );
    let anon = App {
        router,
        token: None,
    };
    let (status, body) = call(
        &anon,
        "POST",
        "/api/v1/setup",
        Some(json!({ "name": "Admin", "password": ADMIN_PASSWORD })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let session: Value = serde_json::from_slice(&body).unwrap();
    anon.as_token(session["token"].as_str())
}

pub async fn call(
    app: &App,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Vec<u8>) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(t) = &app.token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    let body = match body {
        Some(v) => {
            req = req.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app
        .router
        .clone()
        .oneshot(req.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    (
        status,
        to_bytes(resp.into_body(), 64 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
}

/// Polls a job until it finishes (30 s timeout) and returns it.
pub async fn wait_for_job(app: &App, id: i64) -> Value {
    for _ in 0..300 {
        let job = json_call(app, "GET", &format!("/api/v1/system/jobs/{id}"), None).await;
        if !["queued", "running"].contains(&job["state"].as_str().unwrap()) {
            return job;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("job {id} didn't finish");
}

/// Calls and expects a 2xx JSON response.
pub async fn json_call(app: &App, method: &str, uri: &str, body: Option<Value>) -> Value {
    let (status, bytes) = call(app, method, uri, body).await;
    assert!(
        status.is_success(),
        "{method} {uri}: {status} {}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap()
}

pub fn chrome_caps() -> Value {
    serde_json::to_value(builtin_profile("chrome").unwrap()).unwrap()
}
