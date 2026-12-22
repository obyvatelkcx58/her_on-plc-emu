use crate::builtins::StdFb;

/// The integer type a counter counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    /// `INT`: `CTU`, `CTU_INT`.
    Int,
    /// `DINT`.
    Dint,
    /// `LINT`.
    Lint,
    /// `UDINT`.
    Udint,
    /// `ULINT`.
    Ulint,
}

impl Count {
    pub(super) const ALL: [(&'static str, Count); 5] = [
        ("INT", Count::Int),
        ("DINT", Count::Dint),
        ("LINT", Count::Lint),
        ("UDINT", Count::Udint),
        ("ULINT", Count::Ulint),
    ];

    /// The least and the most it counts to.
    pub(super) fn range(self) -> (i128, i128) {
        match self {
            Count::Int => (i16::MIN.into(), i16::MAX.into()),
            Count::Dint => (i32::MIN.into(), i32::MAX.into()),
            Count::Lint => (i64::MIN.into(), i64::MAX.into()),
            Count::Udint => (0, u32::MAX.into()),
            Count::Ulint => (0, u64::MAX.into()),
        }
    }
}

/// What is done to a `MUTEX` or a `SEMA`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// `LOCK`.
    Lock,
    /// `TRYLOCK`.
    TryLock,
    /// `UNLOCK`.
    Unlock,
    /// `ACQUIRE`.
    Acquire,
    /// `TRY_ACQUIRE`.
    TryAcquire,
    /// `RELEASE`.
    Release,
}

impl Operation {
    /// What `MUTEX_LOCK`, `SEMA_RELEASE` and their kin do, and to which block.
    pub fn function(name: &str) -> Option<(StdFb, Operation)> {
        let (block, method) = name.split_once('_')?;
        let kind = match block {
            "MUTEX" => StdFb::Mutex,
            "SEMA" => StdFb::Sema,
            _ => return None,
        };
        Some((kind, kind.method(method)?))
    }
}
