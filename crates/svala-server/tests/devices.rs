//! End-to-end tests for signed-in devices: listing, renaming and signing out, for yourself and
//! (as an admin) for others.

mod common;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use common::*;
use serde_json::{Value, json};
use tower::ServiceExt;

const FIREFOX: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";

/// Signs in as `user_id` from a browser with the given User-Agent; returns that browser's client.
async fn sign_in(app: &App, user_id: &Value, device: Option<&str>, ua: &str) -> App {
    let req = Request::post("/api/v1/auth/sessions")
        .header("content-type", "application/json")
        .header("user-agent", ua)
        .body(Body::from(
            json!({ "user_id": user_id, "device_name": device }).to_string(),
        ))
        .unwrap();
    let resp = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), 1 << 20).await.unwrap()).unwrap();
    app.as_token(body["token"].as_str())
}

#[tokio::test]
async fn people_manage_their_own_devices_and_admins_anyones() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let admin = app(&env, false).await;
    let kid = json_call(
        &admin,
        "POST",
        "/api/v1/users",
        Some(json!({ "name": "Kid", "role": "member" })),
    )
    .await;
    let tv = sign_in(
        &admin,
        &kid["id"],
        Some("  Living room TV  "),
        "Mozilla/5.0 (Linux; Android 12; BRAVIA 4K) Chrome/120.0 Safari/537.36",
    )
    .await;
    let laptop = sign_in(&admin, &kid["id"], None, FIREFOX).await;

    // Own devices: newest first, the current one flagged, names trimmed, clients described.
    let mine = json_call(&laptop, "GET", "/api/v1/me/devices", None).await;
    assert_eq!(mine["total"], 2);
    let (laptop_dev, tv_dev) = (&mine["items"][0], &mine["items"][1]);
    assert_eq!(
        (
            laptop_dev["current"].as_bool(),
            laptop_dev["client"].as_str()
        ),
        (Some(true), Some("Firefox on Linux"))
    );
    assert!(laptop_dev["device_name"].is_null());
    assert_eq!(
        (tv_dev["device_name"].as_str(), tv_dev["client"].as_str()),
        (Some("Living room TV"), Some("Chrome on Android TV"))
    );
    assert_eq!(
        (
            tv_dev["current"].as_bool(),
            tv_dev["admin_unlocked"].as_bool()
        ),
        (Some(false), Some(false))
    );

    // Rename; too long is refused; blank clears.
    let renamed = json_call(
        &laptop,
        "PATCH",
        &format!("/api/v1/me/devices/{}", laptop_dev["id"]),
        Some(json!({ "device_name": "Laptop" })),
    )
    .await;
    assert_eq!(renamed["device_name"], "Laptop");
    let (st, _) = call(
        &laptop,
        "PATCH",
        &format!("/api/v1/me/devices/{}", laptop_dev["id"]),
        Some(json!({ "device_name": "x".repeat(61) })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let cleared = json_call(
        &laptop,
        "PATCH",
        &format!("/api/v1/me/devices/{}", laptop_dev["id"]),
        Some(json!({ "device_name": " " })),
    )
    .await;
    assert!(cleared["device_name"].is_null());

    // Someone else's device is invisible to you.
    let admin_dev =
        json_call(&admin, "GET", "/api/v1/me/devices", None).await["items"][0]["id"].clone();
    for (method, body) in [
        ("PATCH", Some(json!({ "device_name": "mine now" }))),
        ("DELETE", None),
    ] {
        let (st, _) = call(
            &laptop,
            method,
            &format!("/api/v1/me/devices/{admin_dev}"),
            body,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{method}");
    }

    // Signing out the TV from the laptop ends the TV's session.
    let (st, _) = call(
        &laptop,
        "DELETE",
        &format!("/api/v1/me/devices/{}", tv_dev["id"]),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _) = call(&tv, "GET", "/api/v1/me", None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Admins see and sign out anyone's devices; members can't.
    let kids = json_call(
        &admin,
        "GET",
        &format!("/api/v1/users/{}/devices", kid["id"]),
        None,
    )
    .await;
    assert_eq!(
        (
            kids["total"].as_i64(),
            kids["items"][0]["current"].as_bool()
        ),
        (Some(1), Some(false))
    );
    let (st, _) = call(
        &laptop,
        "GET",
        &format!("/api/v1/users/{}/devices", kid["id"]),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let tv2 = sign_in(&admin, &kid["id"], Some("TV"), FIREFOX).await;
    let tv2_id = json_call(&tv2, "GET", "/api/v1/me/devices", None).await["items"][0]["id"].clone();
    let (st, _) = call(
        &admin,
        "DELETE",
        &format!("/api/v1/users/{}/devices/{tv2_id}", kid["id"]),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(
        call(&tv2, "GET", "/api/v1/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (st, _) = call(
        &admin,
        "DELETE",
        &format!("/api/v1/users/{}/devices/{admin_dev}", kid["id"]),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "a device of a different user");

    // Sign out everywhere; the admin doing it stays signed in even when it's their own profile.
    let (st, _) = call(
        &admin,
        "DELETE",
        &format!("/api/v1/users/{}/devices", kid["id"]),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(
        call(&laptop, "GET", "/api/v1/me", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let me = json_call(&admin, "GET", "/api/v1/me", None).await;
    let (st, _) = call(
        &admin,
        "DELETE",
        &format!("/api/v1/users/{}/devices", me["user"]["id"]),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(
        call(&admin, "GET", "/api/v1/me", None).await.0,
        StatusCode::OK
    );
    let (st, _) = call(&admin, "GET", "/api/v1/users/999/devices", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}
