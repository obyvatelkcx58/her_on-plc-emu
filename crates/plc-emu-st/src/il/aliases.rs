use std::collections::BTreeMap;

use crate::{
    Pos,
    il::{Kind, Operand},
};

/// The type of the current result at each label it is still needed at.
pub(super) type Kinds = BTreeMap<usize, Kind>;

/// What is wrong, and where.
pub(super) type Fault = (Pos, String);

pub(super) type Result<T, E = Fault> = std::result::Result<T, E>;

/// `IN := x` of a call: what stands before the value, and the value.
pub(super) type Parameter = (String, Operand);
