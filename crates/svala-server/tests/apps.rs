//! The server hands out the Android apps, so they can update themselves.

mod common;

use common::*;

/// What Gradle writes next to an APK.
fn gradle_metadata(code: i64, name: &str) -> String {
    format!(
        r#"{{"version":3,"artifactType":{{"type":"APK","kind":"Directory"}},"applicationId":"app.svala.tv","variantName":"release","elements":[{{"type":"SINGLE","filters":[],"attributes":[],"versionCode":{code},"versionName":"{name}","outputFile":"tv-release.apk"}}],"elementType":"File"}}"#
    )
}

#[tokio::test]
async fn apps_are_listed_and_downloadable_without_signing_in() {
    let env = setup().await;
    let app = app(&env, false).await;
    let anon = app.as_token(None);

    // Nothing published yet.
    let list = json_call(&anon, "GET", "/api/v1/apps", None).await;
    assert_eq!(list["items"], serde_json::json!([]));
    let (status, _) = call(&anon, "GET", "/api/v1/apps/tv/apk", None).await;
    assert_eq!(status, 404);

    let dir = env.root.join("apps");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tv.apk"), b"PK fake apk").unwrap();
    std::fs::write(dir.join("tv.json"), gradle_metadata(42, "0.1.42")).unwrap();
    // An APK without its metadata isn't offered: its version is unknown.
    std::fs::write(dir.join("phone.apk"), b"PK").unwrap();

    let list = json_call(&anon, "GET", "/api/v1/apps", None).await;
    assert_eq!(
        list["items"],
        serde_json::json!([{
            "platform": "tv",
            "version_code": 42,
            "version_name": "0.1.42",
            "size_bytes": 11,
            "download_url": "/api/v1/apps/tv/apk",
        }])
    );
    let (status, body) = call(&anon, "GET", "/api/v1/apps/tv/apk", None).await;
    assert_eq!(status, 200);
    assert_eq!(body, b"PK fake apk");
    for missing in ["phone", "web", "..%2Fsvala.db"] {
        let (status, _) = call(&anon, "GET", &format!("/api/v1/apps/{missing}/apk"), None).await;
        assert_eq!(status, 404, "{missing}");
    }
}

#[tokio::test]
async fn the_status_page_shows_the_backups() {
    let env = setup().await;
    let app = app(&env, false).await;
    let s = json_call(&app, "GET", "/api/v1/system/status", None).await;
    assert_eq!(s["backups"]["count"], 0);
    assert!(s["backups"]["last_at"].is_null());

    svala_server::backup::backup_now(&env.pool, &env.root.join("backups"))
        .await
        .unwrap();
    let s = json_call(&app, "GET", "/api/v1/system/status", None).await;
    assert_eq!(s["backups"]["count"], 1);
    assert!(s["backups"]["last_at"].is_string());
    assert!(s["backups"]["last_bytes"].as_u64().unwrap() > 0);
}
