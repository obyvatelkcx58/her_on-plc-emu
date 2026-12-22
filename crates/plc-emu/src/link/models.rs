use std::net::SocketAddr;

use plc_emu_core::Event;
use serde::{Deserialize, Serialize};

use crate::{
    link::{Atom, News},
    retain::Kept,
};

/// What a part says when it joins.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Hello {
    pub(super) version: String,
    pub(super) site: Layout,
    /// The devices it runs, by their numbers.
    pub(super) runs: Vec<usize>,
    /// Where its REST API is.
    pub(super) http: Option<SocketAddr>,
}

/// What a part that joined says in its turn.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Word {
    pub(super) news: News,
    pub(super) events: Vec<Event>,
    /// What its devices keep, if that has changed.
    pub(super) kept: Option<Kept>,
}

/// What two parts must agree on to understand each other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Layout {
    /// Every device: its name, and the registers of its values.
    pub(super) devices: Vec<(String, Vec<Atom>)>,
    /// The world's variables: the name and the kind of each.
    pub(super) world: Vec<String>,
}
