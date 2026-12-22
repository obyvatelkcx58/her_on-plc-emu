use anyhow::{Result, anyhow, bail};
use plc_emu_core::{Scalar, map::parse_address};

use crate::scenario::{Got, Op, Refused, Target, Wanted};

/// How a request is turned down, by the name a scenario gives it.
pub(super) fn refusal(name: &str) -> Option<Refused> {
    Some(
        match name.trim().to_lowercase().replace(['_', ' '], "-").as_str() {
            "illegal-function" => Refused::Exception(1),
            "illegal-address" | "illegal-data-address" => Refused::Exception(2),
            "illegal-value" | "illegal-data-value" => Refused::Exception(3),
            "device-failure" | "server-device-failure" => Refused::Exception(4),
            "busy" | "server-device-busy" => Refused::Exception(6),
            "gateway-path-unavailable" => Refused::Exception(10),
            "gateway-target-failed" => Refused::Exception(11),
            "no-answer" => Refused::NoAnswer,
            _ => return None,
        },
    )
}

/// What `refused` asks for: a name, or the number of an exception.
pub(super) fn wanted_refusal(text: &str) -> Result<Refused> {
    let code = || text.trim().parse().ok().filter(|code| *code > 0);
    refusal(text)
        .or_else(|| code().map(Refused::Exception))
        .ok_or_else(|| {
            anyhow!(
                "refused = {text:?}: give illegal-function, illegal-address, illegal-value, device-failure, busy, no-answer or the number of an exception"
            )
        })
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Expect {
    pub(super) text: String,
    pub(super) target: Target,
    pub(super) op: Op,
    pub(super) value: Wanted,
    pub(super) tolerance: f64,
}

fn number(text: &str) -> Option<f64> {
    match text.trim().to_uppercase().as_str() {
        "TRUE" => Some(1.0),
        "FALSE" => Some(0.0),
        other => other.replace('_', "").parse().ok(),
    }
}

pub(super) fn expectation(text: &str) -> Result<Expect> {
    const OPS: [(&str, Op); 7] = [
        ("==", Op::Eq),
        ("!=", Op::Ne),
        ("<=", Op::Le),
        (">=", Op::Ge),
        ("<", Op::Lt),
        (">", Op::Gt),
        ("=", Op::Eq),
    ];
    let (at, symbol, op) = OPS
        .iter()
        .filter_map(|(symbol, op)| text.find(symbol).map(|at| (at, *symbol, *op)))
        .min_by_key(|(at, symbol, _)| (*at, usize::MAX - symbol.len()))
        .ok_or_else(|| anyhow!("{text:?} is not NAME OP VALUE, OP one of == != < <= > >="))?;
    let name = text[..at].trim();
    let rest = &text[at + symbol.len()..];
    let (value, tolerance) = if let Some(quoted) = quoted(rest) {
        if !matches!(op, Op::Eq | Op::Ne) {
            bail!("{text:?}: text compares with == or != only");
        }
        (Wanted::Value(Scalar::Text(quoted.to_owned())), 0.0)
    } else if let Some(refused) = refusal(rest) {
        if op != Op::Eq {
            bail!("{text:?}: how a read is turned down compares with == only");
        }
        (Wanted::Refused(refused), 0.0)
    } else {
        let (value, tolerance) = match rest.split_once('±').or_else(|| rest.split_once("+-")) {
            Some((value, tolerance)) => (
                value,
                number(tolerance)
                    .ok_or_else(|| anyhow!("{text:?}: the tolerance is not a number"))?,
            ),
            None => (rest, 0.0),
        };
        let value = number(value).ok_or_else(|| {
            anyhow!(
                "{text:?}: {} is not a number, TRUE, FALSE, text in quotes, or how a read is turned down (illegal-address, busy, no-answer, ...)",
                value.trim()
            )
        })?;
        (Wanted::Value(Scalar::Number(value)), tolerance)
    };
    let target = if let Some(path) = name.strip_prefix("var:") {
        Target::Variable(path.trim().to_owned())
    } else if let Some(path) = name.strip_prefix("world:") {
        Target::World(path.trim().to_owned())
    } else if let Ok(address) = name.parse::<u32>() {
        let (area, register) = parse_address(address, 0).map_err(|e| anyhow!("{text:?}: {e}"))?;
        Target::Register(area, register)
    } else if name.is_empty() {
        bail!("{text:?} names nothing");
    } else {
        Target::Point(name.to_owned())
    };
    if matches!(value, Wanted::Refused(_))
        && matches!(target, Target::Variable(_) | Target::World(_))
    {
        bail!("{text:?}: a variable is not read through Modbus, and nothing turns that down");
    }
    Ok(Expect {
        text: text.trim().to_owned(),
        target,
        op,
        value,
        tolerance: tolerance.abs(),
    })
}

/// The text between the quotes of `text`, `'...'` or `"..."`.
fn quoted(text: &str) -> Option<&str> {
    let text = text.trim();
    ['\'', '"']
        .into_iter()
        .find_map(|quote| text.strip_prefix(quote)?.strip_suffix(quote))
}

impl Expect {
    pub(super) fn holds(&self, got: &Got) -> bool {
        let (value, actual) = match (&self.value, got) {
            (Wanted::Refused(wanted), Got::Refused(refused, _)) => return wanted == refused,
            (Wanted::Value(Scalar::Number(value)), Got::Value(Scalar::Number(actual))) => {
                (*value, *actual)
            }
            (Wanted::Value(Scalar::Text(value)), Got::Value(Scalar::Text(actual))) => {
                return (value == actual) == (self.op == Op::Eq);
            }
            _ => return false,
        };
        let near = (actual - value).abs() <= self.tolerance;
        match self.op {
            Op::Eq => near,
            Op::Ne => !near,
            Op::Lt => actual < value,
            Op::Le => actual <= value + self.tolerance,
            Op::Gt => actual > value,
            Op::Ge => actual >= value - self.tolerance,
        }
    }
}
