//! End-to-end tests for setup, sign-in, profile locks, admin elevation and library access.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use svala_server::db;

fn code(body: &[u8]) -> String {
    serde_json::from_slice::<Value>(body).unwrap()["code"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

async fn library_id(app: &App, name: &str) -> i64 {
    let libs = json_call(app, "GET", "/api/v1/libraries", None).await;
    libs["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["name"] == name)
        .unwrap()["id"]
        .as_i64()
        .unwrap()
}

async fn sign_in(app: &App, user_id: i64, secret: Value) -> (StatusCode, Value) {
    let anon = app.as_token(None);
    let (status, body) = call(
        &anon,
        "POST",
        "/api/v1/auth/sessions",
        Some(json!({ "user_id": user_id, "secret": secret })),
    )
    .await;
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn setup_runs_once_and_everything_else_needs_a_session() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    // Before setup: info says so, and the API is closed.
    let store = std::sync::Arc::new(svala_server::subs::SubStore::new(env.root.join("c")));
    let fresh = App {
        router: svala_server::api::router(svala_server::api::AppState::new(
            env.pool.clone(),
            svala_server::stream::Limits::new(1, 1),
            store,
            svala_server::jobs::JobRunner::start(env.pool.clone())
                .await
                .unwrap(),
        )),
        token: None,
    };
    assert_eq!(
        json_call(&fresh, "GET", "/api/v1/system/info", None).await["setup_required"],
        true
    );
    let (status, body) = call(&fresh, "GET", "/api/v1/series", None).await;
    assert_eq!(
        (status, code(&body).as_str()),
        (StatusCode::UNAUTHORIZED, "unauthorized")
    );

    // Setup creates the admin (helper), after which setup is refused.
    let admin = app(&env, false).await;
    assert_eq!(
        json_call(&admin, "GET", "/api/v1/system/info", None).await["setup_required"],
        false
    );
    let (status, body) = call(
        &admin.as_token(None),
        "POST",
        "/api/v1/setup",
        Some(json!({ "name": "Intruder", "password": "password123" })),
    )
    .await;
    assert_eq!(
        (status, code(&body).as_str()),
        (StatusCode::CONFLICT, "conflict")
    );

    // A bogus token is rejected; the real one works.
    let (status, _) = call(&admin.as_token(Some("nope")), "GET", "/api/v1/series", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        json_call(&admin, "GET", "/api/v1/series", None).await["total"],
        1
    );
}

#[tokio::test]
async fn kids_profile_only_sees_its_libraries() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let admin = app(&env, false).await;
    let movies = library_id(&admin, "Movies").await;
    let kid = json_call(
        &admin,
        "POST",
        "/api/v1/users",
        Some(json!({ "name": "Kid", "role": "member", "library_access": { "all": false, "library_ids": [movies] } })),
    )
    .await;
    assert_eq!(kid["lock"], "none");

    // No lock: sign in with no secret.
    let (status, session) = sign_in(&admin, kid["id"].as_i64().unwrap(), Value::Null).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(session["elevated_until"].is_null());
    let kid_app = admin.as_token(session["token"].as_str());

    // Only the Movies library is visible.
    let libs = json_call(&kid_app, "GET", "/api/v1/libraries", None).await;
    assert_eq!(libs["total"], 1);
    assert_eq!(
        json_call(&kid_app, "GET", "/api/v1/series", None).await["total"],
        0
    );
    assert_eq!(
        json_call(&kid_app, "GET", "/api/v1/movies", None).await["total"],
        1
    );

    // Episodes from the TV library are invisible everywhere (404, not 403).
    let all = db::all_items(&env.pool).await.unwrap();
    let episode = all.iter().find(|i| i.kind == "episode").unwrap().id;
    for uri in [
        format!("/api/v1/items/{episode}"),
        format!("/api/v1/items/{episode}/file"),
        format!("/api/v1/items/{episode}/subtitles/embedded-2"),
    ] {
        let (status, body) = call(&kid_app, "GET", &uri, None).await;
        assert_eq!(
            (status, code(&body).as_str()),
            (StatusCode::NOT_FOUND, "not_found"),
            "{uri}"
        );
    }
    let (status, _) = call(
        &kid_app,
        "POST",
        &format!("/api/v1/items/{episode}/playback-plan"),
        Some(json!({ "capabilities": chrome_caps() })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Members can't manage the server.
    let (status, body) = call(&kid_app, "GET", "/api/v1/system/settings", None).await;
    assert_eq!(
        (status, code(&body).as_str()),
        (StatusCode::FORBIDDEN, "forbidden")
    );
    let (status, _) = call(&kid_app, "GET", "/api/v1/users", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn pattern_and_pin_locks_with_lockout() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let admin = app(&env, false).await;
    let pattern = json!(["up", "up", "down", "down", "left", "right"]);
    let grownup = json_call(
        &admin,
        "POST",
        "/api/v1/users",
        Some(json!({ "name": "Grown-up", "role": "member", "lock": { "kind": "pattern", "value": pattern } })),
    )
    .await;
    let id = grownup["id"].as_i64().unwrap();
    assert_eq!(grownup["lock"], "pattern");

    // The picker shows the lock kind but nothing secret.
    let profiles = json_call(&admin.as_token(None), "GET", "/api/v1/auth/profiles", None).await;
    let p = profiles["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap();
    assert_eq!(p["lock"], "pattern");
    assert!(p.get("lock_hash").is_none());

    // Missing or wrong secrets are rejected; a PIN doesn't open a pattern lock.
    assert_eq!(
        sign_in(&admin, id, Value::Null).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        sign_in(&admin, id, json!({ "kind": "pin", "value": "1234" }))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, body) = sign_in(
        &admin,
        id,
        json!({ "kind": "pattern", "value": ["up", "up", "up", "up"] }),
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("invalid_credentials"))
    );
    // Malformed secrets are 400, not wrong guesses.
    let (status, _) = sign_in(&admin, id, json!({ "kind": "pattern", "value": ["up"] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Correct pattern works.
    let (status, session) =
        sign_in(&admin, id, json!({ "kind": "pattern", "value": pattern })).await;
    assert_eq!(status, StatusCode::CREATED);
    let me = json_call(
        &admin.as_token(session["token"].as_str()),
        "GET",
        "/api/v1/me",
        None,
    )
    .await;
    assert_eq!(me["user"]["name"], "Grown-up");

    // Switch to a PIN; then 5 wrong attempts lock the profile, even for the right PIN.
    let updated = json_call(
        &admin,
        "PUT",
        &format!("/api/v1/users/{id}/lock"),
        Some(json!({ "kind": "pin", "value": "2468" })),
    )
    .await;
    assert_eq!(updated["lock"], "pin");
    // Changing the lock signed out the profile's other sessions.
    let (status, _) = call(
        &admin.as_token(session["token"].as_str()),
        "GET",
        "/api/v1/me",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    for _ in 0..5 {
        assert_eq!(
            sign_in(&admin, id, json!({ "kind": "pin", "value": "0000" }))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, body) = sign_in(&admin, id, json!({ "kind": "pin", "value": "2468" })).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::TOO_MANY_REQUESTS, Some("too_many_attempts"))
    );
}

#[tokio::test]
async fn admin_actions_need_the_password() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let admin = app(&env, false).await;
    let admin_id = json_call(&admin, "GET", "/api/v1/me", None).await["user"]["id"]
        .as_i64()
        .unwrap();

    // Signing in from the picker (no lock, no password) gives a normal, non-elevated session.
    let (status, session) = sign_in(&admin, admin_id, Value::Null).await;
    assert_eq!(status, StatusCode::CREATED);
    let tv = admin.as_token(session["token"].as_str());
    assert!(json_call(&tv, "GET", "/api/v1/me", None).await["elevated_until"].is_null());
    assert_eq!(
        json_call(&tv, "GET", "/api/v1/series", None).await["total"],
        1
    );
    let (status, body) = call(&tv, "GET", "/api/v1/users", None).await;
    assert_eq!(
        (status, code(&body).as_str()),
        (StatusCode::FORBIDDEN, "elevation_required")
    );

    // Wrong password, then the right one.
    let (status, body) = call(
        &tv,
        "POST",
        "/api/v1/auth/sessions/current/elevate",
        Some(json!({ "password": "wrong-password" })),
    )
    .await;
    assert_eq!(
        (status, code(&body).as_str()),
        (StatusCode::UNAUTHORIZED, "invalid_credentials")
    );
    let me = json_call(
        &tv,
        "POST",
        "/api/v1/auth/sessions/current/elevate",
        Some(json!({ "password": ADMIN_PASSWORD })),
    )
    .await;
    assert!(me["elevated_until"].is_string());
    assert_eq!(
        json_call(&tv, "GET", "/api/v1/users", None).await["total"],
        1
    );

    // Signing in with the password elevates directly.
    let (_, session) = sign_in(
        &admin,
        admin_id,
        json!({ "kind": "password", "value": ADMIN_PASSWORD }),
    )
    .await;
    assert!(session["elevated_until"].is_string());

    // Admin invariants.
    let (status, body) = call(&admin, "DELETE", &format!("/api/v1/users/{admin_id}"), None).await;
    assert_eq!(
        (status, code(&body).as_str()),
        (StatusCode::CONFLICT, "conflict")
    );
    let (status, _) = call(
        &admin,
        "POST",
        "/api/v1/users",
        Some(json!({ "name": "Second admin", "role": "admin" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "admins need a password");
    let (status, _) = call(
        &admin,
        "POST",
        "/api/v1/users",
        Some(json!({ "name": "admin", "role": "member" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "names are unique, case-insensitively"
    );

    // Sign out invalidates the token.
    let (status, _) = call(&tv, "DELETE", "/api/v1/auth/sessions/current", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(&tv, "GET", "/api/v1/me", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn browsers_can_use_the_session_cookie() {
    if !ffmpeg_available() {
        return;
    }
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    let env = setup().await;
    let admin = app(&env, false).await;
    let admin_id = json_call(&admin, "GET", "/api/v1/me", None).await["user"]["id"]
        .as_i64()
        .unwrap();
    let req = Request::post("/api/v1/auth/sessions")
        .header("content-type", "application/json")
        .body(Body::from(json!({ "user_id": admin_id }).to_string()))
        .unwrap();
    let resp = admin.router.clone().oneshot(req).await.unwrap();
    let cookie = resp.headers()["set-cookie"].to_str().unwrap().to_owned();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
    let pair = cookie.split(';').next().unwrap().to_owned();

    let req = Request::get("/api/v1/me")
        .header("cookie", format!("other=1; {pair}"))
        .body(Body::empty())
        .unwrap();
    let resp = admin.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

fn unix(rfc3339: &Value) -> i64 {
    time::OffsetDateTime::parse(
        rfc3339.as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap()
    .unix_timestamp()
}

#[tokio::test]
async fn admin_unlock_slides_while_used_and_can_be_remembered() {
    if !ffmpeg_available() {
        return;
    }
    let env = setup().await;
    let admin = app(&env, false).await;
    let admin_id = json_call(&admin, "GET", "/api/v1/me", None).await["user"]["id"]
        .as_i64()
        .unwrap();
    let now = svala_server::accounts::now();

    // A normal unlock is a 15-minute idle timeout, extended by using admin actions.
    let (_, session) = sign_in(&admin, admin_id, Value::Null).await;
    let tv = admin.as_token(session["token"].as_str());
    let me = json_call(
        &tv,
        "POST",
        "/api/v1/auth/sessions/current/elevate",
        Some(json!({ "password": ADMIN_PASSWORD })),
    )
    .await;
    assert_eq!(me["unlock_remembered"], false);
    assert!((unix(&me["elevated_until"]) - (now + 15 * 60)).abs() < 10);
    sqlx::query("UPDATE sessions SET elevated_until = ? WHERE elevated_until IS NOT NULL")
        .bind(now + 120)
        .execute(&env.pool)
        .await
        .unwrap();
    json_call(&tv, "GET", "/api/v1/users", None).await;
    let me = json_call(&tv, "GET", "/api/v1/me", None).await;
    assert!(
        unix(&me["elevated_until"]) > now + 14 * 60,
        "used → extended: {me}"
    );

    // "Remember on this device" keeps it unlocked for 30 days, via elevate or password sign-in.
    let me = json_call(
        &tv,
        "POST",
        "/api/v1/auth/sessions/current/elevate",
        Some(json!({ "password": ADMIN_PASSWORD, "remember_unlock": true })),
    )
    .await;
    assert_eq!(me["unlock_remembered"], true);
    assert!(unix(&me["elevated_until"]) > now + 29 * 24 * 3600);
    json_call(&tv, "GET", "/api/v1/users", None).await;
    assert_eq!(
        json_call(&tv, "GET", "/api/v1/me", None).await["unlock_remembered"],
        true,
        "not shortened by use"
    );

    let anon = admin.as_token(None);
    let body = json!({ "user_id": admin_id, "secret": { "kind": "password", "value": ADMIN_PASSWORD }, "remember_unlock": true });
    let (status, session) = call(&anon, "POST", "/api/v1/auth/sessions", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED);
    let session: Value = serde_json::from_slice(&session).unwrap();
    assert!(unix(&session["elevated_until"]) > now + 29 * 24 * 3600);

    // Remembering needs the password: not available for profile-lock sign-ins.
    let (status, _) = call(
        &anon,
        "POST",
        "/api/v1/auth/sessions",
        Some(json!({ "user_id": admin_id, "remember_unlock": true })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
