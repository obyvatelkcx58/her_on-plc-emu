use crate::{
    Direct, Error,
    machine::{Instructions, Trigger},
    value::{Type, Value},
};

/// Says, while a machine is built, what the names a program does not declare are.
pub trait Resolver {
    /// What `name`, in upper case, is outside the program: its number, for [`Host`], and its
    /// type, which is elementary or an array of elementary values.
    fn name(&mut self, name: &str) -> Option<(u32, Type)>;

    /// What a direct address is: its number and type. `ty` is the type the program declares
    /// it with (`x AT %MW10 : REAL`), if it does. The error says why the address is no good.
    fn direct(&mut self, address: &Direct, ty: Option<&Type>) -> Result<(u32, Type), String>;
}

/// What a running program reaches outside itself.
pub trait Host {
    /// The value of what [`Resolver`] numbered `id`; `path` leads to an element of an array.
    fn load(&mut self, id: u32, path: &[usize]) -> Value;

    /// Stores `value` there.
    fn store(&mut self, id: u32, path: &[usize], value: Value);

    /// The time, in milliseconds from any fixed moment: timers and `EMU_DT()` go by it.
    fn now_ms(&mut self) -> i64;

    /// The wall clock, in milliseconds since 1970.
    fn unix_ms(&mut self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64)
    }

    /// Takes a line a program logs with `EMU_LOG`.
    fn log(&mut self, text: &str) {
        let _ = text;
    }

    /// The seconds since a client last asked the device anything.
    fn idle(&mut self) -> f64 {
        0.0
    }

    /// Whether the task of program `program`, of a higher priority than the one that runs, is
    /// due between two of that one's statements; the moment it starts if it is. `spent` is
    /// what the machine has run since [`Machine::take_instructions`] was last asked. By
    /// default the rising edge of the task's `SINGLE` variable starts it at once.
    ///
    /// [`Machine::take_instructions`]: crate::machine::Machine::take_instructions
    fn due(&mut self, program: usize, trigger: Trigger, spent: &Instructions) -> Option<i64> {
        let _ = (program, spent);
        (trigger == Trigger::Rose).then(|| self.now_ms())
    }

    /// Takes an `ASSERT` whose condition is false, where it is and what it says; the program
    /// goes on. By default it is logged.
    fn assertion(&mut self, failed: &Error) {
        self.log(&failed.to_string());
    }

    /// Takes the error that stopped program `program`, which had interrupted another: whether
    /// that one goes on. By default it does not, and stops with the error.
    fn faulted(&mut self, program: usize, error: &Error) -> bool {
        let _ = (program, error);
        false
    }
}

/// A host with nothing behind it, and a clock that stands still until `now_ms` is changed.
#[derive(Debug, Default)]
pub struct NoHost {
    /// What the clock shows.
    pub now_ms: i64,
    /// What programs logged.
    pub log: Vec<String>,
}

impl Resolver for NoHost {
    fn name(&mut self, _: &str) -> Option<(u32, Type)> {
        None
    }

    fn direct(&mut self, _: &Direct, _: Option<&Type>) -> Result<(u32, Type), String> {
        Err("there is no device behind this program for a direct address".into())
    }
}

impl Host for NoHost {
    fn load(&mut self, _: u32, _: &[usize]) -> Value {
        Value::default()
    }

    fn store(&mut self, _: u32, _: &[usize], _: Value) {}

    fn now_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn unix_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn log(&mut self, text: &str) {
        self.log.push(text.to_owned());
    }
}
