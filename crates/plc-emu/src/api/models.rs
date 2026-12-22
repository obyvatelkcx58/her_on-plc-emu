use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::Value as Json_;
use utoipa::{IntoParams, ToSchema};

use crate::{launch::Reachable, link::Shared, runtime::Runtime};

/// What the handlers share.
#[derive(Debug)]
pub struct Api {
    /// The machines.
    pub runtime: Arc<Mutex<Runtime>>,
    /// The devices, as the network sees them.
    pub devices: Vec<Reachable>,
    /// The site's name.
    pub site: String,
    /// The other parts of the site, if it runs in parts.
    pub(crate) link: Option<Arc<Shared>>,
}

/// What another REST API answered.
pub(super) struct Answer {
    pub(super) status: StatusCode,
    pub(super) content_type: String,
    pub(super) body: Vec<u8>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct Filter {
    /// Only the variables whose path contains this, in any case.
    pub(super) filter: Option<String>,
}

/// A variable to set.
#[derive(Debug, Deserialize, ToSchema)]
#[schema(example = json!({"path": "Main.mode", "value": 2}))]
pub(super) struct Poke {
    /// Its path, as the list of variables gives it.
    pub(super) path: String,
    /// Its value: a number, `true`, `false`, text, a duration such as `"T#5s"`, or an array.
    #[schema(value_type = serde_json::Value)]
    pub(super) value: Json_,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct Since {
    /// The events after this one, by its `seq`; 0 when left out.
    pub(super) since: Option<u64>,
    /// How many at most; 100 when left out, 10 000 at most.
    pub(super) limit: Option<usize>,
}
