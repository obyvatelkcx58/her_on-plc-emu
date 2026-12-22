use axum::{Json, http::StatusCode};
use serde_json::Value as Json_;

pub(super) type Reply = Result<Json<Json_>, (StatusCode, String)>;
