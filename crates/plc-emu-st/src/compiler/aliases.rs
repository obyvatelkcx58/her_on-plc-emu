use crate::code::Place;

/// What a task says: its interval in milliseconds, its priority, and its `SINGLE` variable.
pub(super) type TaskOf = (Option<i64>, Option<i64>, Option<Place>);
