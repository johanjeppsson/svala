//! The web app: built by Vite into `web/dist` and embedded in the binary, so a release is still one
//! file. Unknown non-API paths get `index.html`, which routes on the client.

use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};

#[derive(rust_embed::RustEmbed)]
#[folder = "../../web/dist"]
#[allow_missing = true]
struct Assets;

const NOT_BUILT: &str = "<!DOCTYPE html><meta charset=utf-8><title>Svala</title>\
<p>The web app hasn't been built. Run <code>npm ci &amp;&amp; npm run build</code> in <code>web/</code>, \
then rebuild the server.</p>";

fn asset(path: &str) -> Option<Response> {
    let file = Assets::get(path)?;
    let mut resp = file.data.into_owned().into_response();
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(file.metadata.mimetype())
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    // Vite puts content hashes in file names under assets/, so those never change.
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    Some(resp)
}

/// Serves the web app for every path outside `/api`.
pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path == "api" || path.starts_with("api/") {
        return crate::api::error::unknown_route().await;
    }
    if let Some(resp) = asset(path) {
        return resp;
    }
    // A missing file with an extension is a real 404; anything else is an app route.
    if path
        .rsplit('/')
        .next()
        .is_some_and(|last| last.contains('.'))
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    asset("index.html").unwrap_or_else(|| Html(NOT_BUILT).into_response())
}
