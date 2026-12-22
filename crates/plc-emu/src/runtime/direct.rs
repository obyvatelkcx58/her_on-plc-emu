use anyhow::Result;
use plc_emu_core::{Area, ByteOrder, DataType, Image, codec};
use plc_emu_st::{Type, Value};

use crate::runtime::{number, to_value};

/// Element `at` of the raw memory a program names by a direct address: `words` registers each
/// from `register` on, or a bit each from `bit` of it on, or a coil each.
pub(super) struct Cells {
    pub(super) area: Area,
    pub(super) register: u16,
    pub(super) words: u16,
    pub(super) bit: Option<u8>,
    pub(super) data: DataType,
    pub(super) order: ByteOrder,
}

impl Cells {
    /// The register of element `at`, and its bit there when it is a bit of a word.
    fn place(&self, at: usize) -> (u16, Option<u8>) {
        match self.bit {
            Some(bit) if !self.area.is_bits() => {
                let bit = usize::from(bit) + at;
                (self.register + (bit / 16) as u16, Some((bit % 16) as u8))
            }
            _ => (self.register + (at * usize::from(self.words)) as u16, None),
        }
    }

    pub(super) fn load(&self, image: &Image<'_>, at: usize, ty: &Type) -> Value {
        let (register, bit) = self.place(at);
        let cells = image.words(self.area, register, self.words);
        match (self.area.is_bits(), bit) {
            (true, _) => Value::Bool(cells[0] != 0),
            (false, Some(bit)) => Value::Bool((cells[0] >> bit) & 1 == 1),
            (false, None) => to_value(ty, codec::decode(self.data, self.order, &cells)),
        }
    }

    pub(super) fn store(&self, image: &mut Image<'_>, at: usize, value: &Value) {
        let (register, bit) = self.place(at);
        if self.area.is_bits() {
            image.set_words(self.area, register, &[u16::from(number(value) != 0.0)]);
        } else if let Some(bit) = bit {
            let word = image.words(self.area, register, 1)[0];
            let word = if number(value) != 0.0 {
                word | (1 << bit)
            } else {
                word & !(1 << bit)
            };
            image.set_words(self.area, register, &[word]);
        } else {
            let words = codec::encode(self.data, self.order, number(value));
            image.set_words(self.area, register, &words);
        }
    }
}

/// The type of a direct address: what the program declares, if it fits, or the bit string of
/// its size.
pub(super) fn direct_type(
    words: u16,
    bit: bool,
    declared: Option<&Type>,
) -> Result<(DataType, Type), String> {
    if bit {
        return match declared {
            None | Some(Type::Bool) => Ok((DataType::Bool, Type::Bool)),
            Some(other) => Err(format!("a bit holds a BOOL, not a {}", other.name())),
        };
    }
    let fits = |ty: &Type| -> Option<DataType> {
        Some(match (words, ty) {
            (1, Type::Bool) => DataType::Bool,
            (
                1,
                Type::Int {
                    bits: 8 | 16,
                    signed: true,
                    ..
                },
            ) => DataType::Int16,
            (
                1,
                Type::Int {
                    bits: 8 | 16,
                    signed: false,
                    ..
                },
            ) => DataType::Uint16,
            (
                2,
                Type::Int {
                    bits: 32,
                    signed: true,
                    ..
                },
            )
            | (2, Type::Time) => DataType::Int32,
            (
                2,
                Type::Int {
                    bits: 32,
                    signed: false,
                    ..
                },
            ) => DataType::Uint32,
            (2, Type::Real) => DataType::Float32,
            (
                4,
                Type::Int {
                    bits: 64,
                    signed: true,
                    ..
                },
            )
            | (4, Type::Time | Type::LTime) => DataType::Int64,
            (
                4,
                Type::Int {
                    bits: 64,
                    signed: false,
                    ..
                },
            ) => DataType::Uint64,
            (4, Type::LReal) => DataType::Float64,
            _ => return None,
        })
    };
    let ty = match declared {
        Some(ty) => ty.clone(),
        None => match words {
            1 => Type::UINT,
            2 => Type::UDINT,
            _ => Type::ULINT,
        },
    };
    match fits(&ty) {
        Some(data) => Ok((data, ty)),
        None => Err(format!("a {} does not fit {words} register(s)", ty.name())),
    }
}
