use std::sync::{Arc, MutexGuard};

use axum::{
    Json, Router,
    http::{Method, StatusCode},
    middleware::from_fn_with_state,
    response::{Html, Redirect},
    routing::get,
};
use serde_json::Value as Json_;

use crate::{
    api::{Api, ask, described, pass_on},
    runtime::Runtime,
    site,
};

pub(super) fn not_found(what: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, format!("there is no {what}"))
}

pub(super) fn bad(why: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, why.to_string())
}

impl Api {
    pub(super) fn runtime(&self) -> MutexGuard<'_, Runtime> {
        self.runtime.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn find(&self, name: &str) -> Result<usize, (StatusCode, String)> {
        let folded = site::fold(name);
        self.devices
            .iter()
            .position(|d| site::fold(&d.name) == folded)
            .ok_or_else(|| not_found(format!("device {name}")))
    }

    /// Refuses what only the part of the site that runs a device can do, or the world when `at`
    /// is `None`.
    pub(super) fn must_run_here(&self, at: Option<usize>) -> Result<(), (StatusCode, String)> {
        if self.runtime().runs_here(at) {
            return Ok(());
        }
        let name = at.map_or("the world", |at| &self.devices[at].name);
        Err((
            StatusCode::CONFLICT,
            format!("{name} runs in another part of the site, which this one cannot ask"),
        ))
    }

    /// What the parts of the site that joined this one answer to `GET path`: those that do.
    pub(super) async fn others(&self, path: &str) -> Vec<Json_> {
        let mut answers = Vec::new();
        let parts = self.link.as_ref().map(|link| link.rests());
        for part in parts.unwrap_or_default() {
            let asked = ask(part, &Method::GET, path, None, &[]).await;
            match asked.and_then(|answer| Ok(serde_json::from_slice(&answer.body)?)) {
                Ok(answer) => answers.push(answer),
                Err(error) => tracing::warn!("the part of the site at {part}: {error:#}"),
            }
        }
        answers
    }
}

/// The routes, over `state`, with their description as OpenAPI at `/api/openapi.json` and as a
/// page at `/doc`, with Swagger UI, and at `/redoc`, with ReDoc. `/api/docs`, where ReDoc was
/// before, leads to it.
pub fn router(state: Arc<Api>) -> Router {
    let (router, doc) = described();
    let doc = serde_json::to_value(&doc).unwrap_or_default();
    router
        .route_layer(from_fn_with_state(state.clone(), pass_on))
        .route("/api/openapi.json", get(move || async move { Json(doc) }))
        .route("/doc", get(|| async { Html(SWAGGER) }))
        .route("/redoc", get(|| async { Html(REDOC) }))
        .route("/api/docs", get(|| async { Redirect::permanent("/redoc") }))
        .with_state(state)
}

/// The page of `/doc`: the description, as Swagger UI shows it, with the requests to try. The
/// browser takes Swagger UI from its CDN; without the internet, `/api/openapi.json` is still
/// there.
const SWAGGER: &str = r##"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>plc-emu REST API</title>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui.css">
</head>
<body>
<div id="swagger-ui"></div>
<script src="https://cdn.jsdelivr.net/npm/swagger-ui-dist@5/swagger-ui-bundle.js"></script>
<script>
SwaggerUIBundle({ url: "api/openapi.json", dom_id: "#swagger-ui" });
</script>
</body>
</html>
"##;

/// The page of `/redoc`: the description, as ReDoc shows it. The browser takes ReDoc from its
/// CDN, as it does Swagger UI.
const REDOC: &str = r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>plc-emu REST API</title>
</head>
<body>
<redoc spec-url="api/openapi.json"></redoc>
<script src="https://cdn.jsdelivr.net/npm/redoc@2/bundles/redoc.standalone.js"></script>
</body>
</html>
"#;
