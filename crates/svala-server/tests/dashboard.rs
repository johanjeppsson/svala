//! End-to-end tests for the admin dashboard: now playing, stopping streams, status, logs and the
//! stream limits as settings.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use serde_json::{Value, json};
use tower::ServiceExt;

/// Starts a stream and returns the response without reading its body.
async fn open_stream(app: &App, url: &str) -> axum::response::Response {
    let req = Request::get(url)
        .header(
            "authorization",
            format!("Bearer {}", app.token.as_deref().unwrap()),
        )
        .body(Body::empty())
        .unwrap();
    app.router.clone().oneshot(req).await.unwrap()
}

#[tokio::test]
async fn now_playing_shows_and_stops_streams() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, false).await;
    assert_eq!(
        json_call(&app, "GET", "/api/v1/system/now-playing", None).await["sessions"],
        json!([])
    );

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

    // Planning shows who, what, how and why.
    let s = &json_call(&app, "GET", "/api/v1/system/now-playing", None).await["sessions"][0];
    assert_eq!(
        (
            s["user_name"].as_str(),
            s["item_id"].as_i64(),
            s["mode"].as_str()
        ),
        (Some("Admin"), Some(id), Some("audio_transcode"))
    );
    assert_eq!(s["series_title"], show["title"]);
    assert_eq!(s["summary"], plan["summary"]);
    assert_eq!(s["reasons"], plan["reasons"]);
    assert_eq!(
        (s["playing"].as_bool(), s["stoppable"].as_bool()),
        (Some(true), Some(false))
    );

    // Streaming makes it stoppable and uses a slot; progress shows up.
    let url = plan["url"].as_str().unwrap();
    let resp = open_stream(&app, url).await;
    assert_eq!(resp.status(), StatusCode::OK);
    json_call(
        &app,
        "PUT",
        &format!("/api/v1/me/items/{id}/progress"),
        Some(json!({ "position_seconds": 1.5 })),
    )
    .await;
    let s = json_call(&app, "GET", "/api/v1/system/now-playing", None).await["sessions"][0].clone();
    assert_eq!(
        (s["stoppable"].as_bool(), s["position_seconds"].as_f64()),
        (Some(true), Some(1.5))
    );
    let status = json_call(&app, "GET", "/api/v1/system/status", None).await;
    assert_eq!(status["streams"]["remux_active"], 1);

    // The remux limit is a live setting: with 1 slot, a second stream is refused.
    json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({ "max_remux": 1 })),
    )
    .await;
    let (busy, body) = call(&app, "GET", url, None).await;
    assert_eq!(
        busy,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        String::from_utf8_lossy(&body)
    );

    // Stopping ends the stream and frees the slot.
    let (stopped, _) = call(
        &app,
        "POST",
        &format!("/api/v1/system/now-playing/{}/stop", s["id"]),
        None,
    )
    .await;
    assert_eq!(stopped, StatusCode::NO_CONTENT);
    let body = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024),
    )
    .await
    .expect("the stream ends once stopped");
    assert!(body.is_ok());
    let status = json_call(&app, "GET", "/api/v1/system/status", None).await;
    assert_eq!(status["streams"]["remux_active"], 0);
    assert_eq!(
        json_call(&app, "GET", "/api/v1/system/now-playing", None).await["sessions"],
        json!([])
    );
    let (gone, _) = call(
        &app,
        "POST",
        &format!("/api/v1/system/now-playing/{}/stop", s["id"]),
        None,
    )
    .await;
    assert_eq!(gone, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn status_logs_and_limits() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let app = app(&env, false).await;

    let status = json_call(&app, "GET", "/api/v1/system/status", None).await;
    assert!(status["ffmpeg_version"].is_string(), "{status}");
    assert!(status["cpu_count"].as_u64().unwrap() >= 1);
    assert_eq!(
        (
            status["streams"]["transcodes_max"].as_u64(),
            status["streams"]["remux_max"].as_u64()
        ),
        (Some(1), Some(2))
    );
    // Library folders are on a filesystem that's listed.
    assert!(
        status["disks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["label"].as_str().unwrap().starts_with("Library"))
    );

    // Limits are settings, validated.
    let settings = json_call(&app, "GET", "/api/v1/system/settings", None).await;
    assert_eq!(
        (
            settings["max_transcodes"].as_u64(),
            settings["max_remux"].as_u64()
        ),
        (Some(1), Some(2))
    );
    let s = json_call(
        &app,
        "PATCH",
        "/api/v1/system/settings",
        Some(json!({ "max_transcodes": 0 })),
    )
    .await;
    assert_eq!(s["max_transcodes"], 0);
    for bad in [json!({ "max_transcodes": 17 }), json!({ "max_remux": 0 })] {
        let (st, _) = call(&app, "PATCH", "/api/v1/system/settings", Some(bad.clone())).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}");
    }
    // Saved settings win over the startup defaults; unsaved ones keep them.
    let limits = svala_server::stream::Limits::new(4, 4);
    limits.load_settings(&env.pool).await.unwrap();
    assert_eq!((limits.transcode.max(), limits.remux.max()), (0, 4));

    // Logs: newest first, filterable to errors.
    for (level, message) in [
        (tracing::Level::ERROR, "disk on fire"),
        (tracing::Level::WARN, "slightly warm"),
    ] {
        svala_server::logs::record(svala_server::logs::LogEntry {
            time_ms: 1_700_000_000_000,
            level,
            target: "svala_server::test".into(),
            message: message.into(),
        });
    }
    let logs = json_call(&app, "GET", "/api/v1/system/logs", None).await;
    assert_eq!(logs["entries"][0]["message"], "slightly warm");
    assert_eq!(logs["entries"][0]["level"], "warn");
    let errors = json_call(&app, "GET", "/api/v1/system/logs?level=error", None).await;
    assert!(
        errors["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["level"] == "error")
    );
    let status = json_call(&app, "GET", "/api/v1/system/status", None).await;
    assert!(
        status["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("error"))
    );

    // Admin only.
    let kid = json_call(
        &app,
        "POST",
        "/api/v1/users",
        Some(json!({ "name": "Kid", "role": "member" })),
    )
    .await;
    let (_, body) = call(
        &app.as_token(None),
        "POST",
        "/api/v1/auth/sessions",
        Some(json!({ "user_id": kid["id"] })),
    )
    .await;
    let kid = app.as_token(serde_json::from_slice::<Value>(&body).unwrap()["token"].as_str());
    for (method, uri) in [
        ("GET", "/api/v1/system/now-playing"),
        ("POST", "/api/v1/system/now-playing/1/stop"),
        ("GET", "/api/v1/system/status"),
        ("GET", "/api/v1/system/logs"),
    ] {
        let (st, _) = call(&kid, method, uri, None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {uri}");
    }
}
