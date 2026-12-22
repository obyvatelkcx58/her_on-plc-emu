use plc_emu_core::{Area, ByteOrder, DataType, TagId};
use plc_emu_st::{Type, Value};

/// What a name a program does not declare stands for.
#[derive(Debug, Clone)]
pub(super) enum Binding {
    /// A value of a device's map.
    Tag { device: usize, tag: TagId, ty: Type },
    /// An array of values of a device's map: the tags from `first` on, of dimensions `dims`,
    /// each of type `ty`.
    Tags {
        device: usize,
        first: TagId,
        dims: Vec<usize>,
        ty: Type,
    },
    /// A global variable of the world.
    World { at: usize, ty: Type },
    /// Raw memory of a device, at a direct address: a value of type `ty`, or an array of them
    /// of dimensions `dims`, one after another.
    Raw {
        device: usize,
        area: Area,
        register: u16,
        words: u16,
        bit: Option<u8>,
        data: DataType,
        order: ByteOrder,
        ty: Type,
        dims: Vec<usize>,
    },
    /// A value that does not change.
    Const(Value),
}
