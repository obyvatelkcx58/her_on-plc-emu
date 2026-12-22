use std::collections::BTreeMap;

use plc_emu_core::Scalar;
use serde::{Deserialize, Serialize};

use crate::retain::Stored;

/// What a device keeps, or the world.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Holder {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) points: BTreeMap<String, Scalar>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) variables: BTreeMap<String, Stored>,
}

impl Holder {
    pub(super) fn is_empty(&self) -> bool {
        self.points.is_empty() && self.variables.is_empty()
    }
}

/// What a site keeps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Kept {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) devices: BTreeMap<String, Holder>,
    #[serde(skip_serializing_if = "Holder::is_empty")]
    pub(super) world: Holder,
}
