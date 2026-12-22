use crate::il_writer::Item;

/// The parameters of a call: whether it names them, and the text of each, up to its value when
/// that has to be worked out, with the instructions that do it.
pub(super) type Params = (bool, Vec<(String, Vec<Item>)>);

/// What a visit comes to, or why the body stays Structured Text.
pub(super) type Done<T = ()> = Result<T, String>;
