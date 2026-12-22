//! Programs run: the statements of the code, on the cells of the memory.

mod calls;
mod enums;
mod exec_internal;
mod expressions;
mod models;
mod places;
mod statements;

use enums::*;
pub(super) use exec_internal::*;
pub(super) use expressions::*;
pub(super) use models::*;
use places::*;
