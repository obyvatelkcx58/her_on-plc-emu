use plc_emu_core::{EventLog, Image, vendor::Hardware};
use plc_emu_st::{Host, Instructions, Machine, Trigger, Value};

use crate::runtime::{
    Asserts, Binding, Cells, Directory, Tasks, descend, gather, scatter, set_tag, tag_value,
};

/// What a program reaches while it runs.
pub(super) struct ScanHost<'a> {
    pub(super) own: Option<(usize, Image<'a>)>,
    pub(super) directory: &'a Directory,
    pub(super) world: Option<&'a mut Machine>,
    pub(super) bindings: &'a [Binding],
    pub(super) now_ms: i64,
    pub(super) unix_ms: i64,
    pub(super) idle: f64,
    pub(super) events: &'a EventLog,
    pub(super) source: &'a str,
    pub(super) interrupts: Option<Interrupts<'a>>,
    pub(super) asserts: &'a mut Asserts,
}

/// What the programs of a scan need to interrupt one another: their tasks, and what the
/// instructions they ran take on the hardware.
pub(super) struct Interrupts<'a> {
    pub(super) tasks: &'a mut Tasks,
    /// The hardware's times, if it gives any: without, a scan takes no time.
    pub(super) hardware: Option<&'a Hardware>,
    /// Whether a program goes on when one that interrupted it faults.
    pub(super) go_on: bool,
    /// The faults of the programs that interrupted others, when those went on.
    pub(super) faults: Vec<String>,
}

impl ScanHost<'_> {
    fn with_image<R>(&mut self, device: usize, f: impl FnOnce(&mut Image<'_>) -> R) -> R {
        match &mut self.own {
            Some((own, image)) if *own == device => f(image),
            _ => f(&mut self.directory.devices[device].image()),
        }
    }
}

impl Host for ScanHost<'_> {
    fn load(&mut self, id: u32, path: &[usize]) -> Value {
        let Some(binding) = self.bindings.get(id as usize) else {
            return Value::default();
        };
        match binding {
            Binding::Tag { device, tag, ty } => {
                self.with_image(*device, |image| tag_value(image, *tag, ty))
            }
            Binding::Tags {
                device,
                first,
                dims,
                ty,
            } => {
                let (at, left) = descend(dims, path);
                self.with_image(*device, |image| {
                    gather(left, at, &mut |at| tag_value(image, first + at, ty))
                })
            }
            Binding::World { at, ty } => self
                .world
                .as_ref()
                .map(|world| world.load_global(*at, ty, path))
                .unwrap_or_default(),
            Binding::Raw {
                device,
                area,
                register,
                words,
                bit,
                data,
                order,
                ty,
                dims,
            } => {
                let cells = Cells {
                    area: *area,
                    register: *register,
                    words: *words,
                    bit: *bit,
                    data: *data,
                    order: *order,
                };
                let (at, left) = descend(dims, path);
                self.with_image(*device, |image| {
                    gather(left, at, &mut |at| cells.load(image, at, ty))
                })
            }
            Binding::Const(value) => value.clone(),
        }
    }

    fn store(&mut self, id: u32, path: &[usize], value: Value) {
        let Some(binding) = self.bindings.get(id as usize) else {
            return;
        };
        match binding {
            Binding::Tag { device, tag, .. } => {
                self.with_image(*device, |image| set_tag(image, *tag, value));
            }
            Binding::Tags {
                device,
                first,
                dims,
                ..
            } => {
                let (at, left) = descend(dims, path);
                self.with_image(*device, |image| {
                    scatter(left, at, value, &mut |at, value| {
                        set_tag(image, first + at, value);
                    });
                });
            }
            Binding::World { at, ty } => {
                if let Some(world) = self.world.as_mut() {
                    world.store_global(*at, ty, path, value);
                }
            }
            Binding::Raw {
                device,
                area,
                register,
                words,
                bit,
                data,
                order,
                dims,
                ..
            } => {
                let cells = Cells {
                    area: *area,
                    register: *register,
                    words: *words,
                    bit: *bit,
                    data: *data,
                    order: *order,
                };
                let (at, left) = descend(dims, path);
                self.with_image(*device, |image| {
                    scatter(left, at, value, &mut |at, value| {
                        cells.store(image, at, &value);
                    });
                });
            }
            Binding::Const(_) => {}
        }
    }

    fn now_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn unix_ms(&mut self) -> i64 {
        self.unix_ms
    }

    fn log(&mut self, text: &str) {
        self.events.push(self.source, "program", text);
    }

    fn assertion(&mut self, failed: &plc_emu_st::Error) {
        let asserts = &mut *self.asserts;
        asserts.count += 1;
        asserts.last = Some(format!("{}: {failed}", self.source));
        let at = format!("{} {}:{}", failed.file, failed.pos.line, failed.pos.col);
        if asserts.seen.insert(format!("{} {at}", self.source)) {
            self.events.push(self.source, "assert", failed.to_string());
        }
    }

    fn idle(&mut self) -> f64 {
        self.idle
    }

    fn due(&mut self, program: usize, trigger: Trigger, spent: &Instructions) -> Option<i64> {
        let Some(interrupts) = self.interrupts.as_mut() else {
            return (trigger == Trigger::Rose).then_some(self.now_ms);
        };
        // How far into the scan the program has come, on the hardware.
        let elapsed = interrupts.hardware.map_or(0.0, |hardware| {
            let busy = hardware.scan_time(spent.bit, spent.word, spent.float);
            (busy - hardware.overhead.0) * 1000.0
        });
        let at = self.now_ms as f64 + elapsed;
        { interrupts.tasks.interrupts(program, trigger, at) }.then_some(at as i64)
    }

    fn faulted(&mut self, _: usize, error: &plc_emu_st::Error) -> bool {
        let Some(interrupts) = self.interrupts.as_mut() else {
            return false;
        };
        if interrupts.go_on {
            interrupts.faults.push(error.to_string());
        }
        interrupts.go_on
    }
}
