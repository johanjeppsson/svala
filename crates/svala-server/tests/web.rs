//! The web app is served for every path outside /api; unknown API paths stay JSON problems.

use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use svala_server::{api, db, jobs, stream, subs};
use tower::ServiceExt;

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, String, String) {
    let resp = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_owned())
        .unwrap_or_default();
    let status = resp.status();
    let body =
        String::from_utf8_lossy(&to_bytes(resp.into_body(), 1 << 20).await.unwrap()).into_owned();
    (status, ct, body)
}

#[tokio::test]
async fn app_routes_serve_the_web_app() {
    let tmp = tempfile::tempdir().unwrap();
    let pool = db::open(&tmp.path().join("svala.db")).await.unwrap();
    let app = api::router(api::AppState::new(
        pool.clone(),
        stream::Limits::new(1, 1),
        Arc::new(subs::SubStore::new(tmp.path().join("subs"))),
        jobs::JobRunner::start(pool).await.unwrap(),
    ));
    // Client-side routes get the app (or the "not built" page when web/dist is missing).
    for uri in ["/", "/admin/libraries", "/series/12"] {
        let (status, ct, body) = get(&app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert!(
            ct.starts_with("text/html") && body.contains("<title>Svala</title>"),
            "{uri}: {ct}"
        );
    }
    let (status, _, _) = get(&app, "/assets/missing.js").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for uri in ["/api/nope", "/api/v2/series", "/api/v1/nope"] {
        let (status, ct, body) = get(&app, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert!(
            ct.starts_with("application/problem+json") && body.contains("not_found"),
            "{uri}: {ct}"
        );
    }
}
