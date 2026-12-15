//! Durations as the configuration writes them: `"0.08us"`, `"500ms"`, `"2s"`, `"15m"`, `"1h"`,
//! `"1d"`, or a plain number of seconds.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

/// A duration in seconds.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Seconds(pub f64);

impl Seconds {
    /// The duration as the standard library holds it.
    pub fn duration(self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(self.0.max(0.0))
    }
}

/// The seconds in a duration such as `60ns`, `0.08us`, `500ms`, `1s`, `15m`, `2h` or `1d`.
pub fn parse_duration(text: &str) -> Result<f64, String> {
    let text = text.trim();
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .ok_or_else(|| format!("duration {text:?} has no unit (ns, us, ms, s, m, h or d)"))?;
    let (number, unit) = text.split_at(split);
    let number: f64 = number
        .parse()
        .map_err(|_| format!("duration {text:?} is not a number followed by ns, us, ms, s, m, h or d"))?;
    let seconds = match unit.trim() {
        "ns" => number / 1e9,
        "us" | "\u{b5}s" => number / 1e6,
        "ms" => number / 1000.0,
        "s" => number,
        "m" | "min" => number * 60.0,
        "h" => number * 3600.0,
        "d" => number * 86_400.0,
        _ => {
            return Err(format!(
                "duration {text:?}: the unit is not ns, us, ms, s, m, h or d"
            ));
        }
    };
    Ok(seconds)
}

impl<'de> Deserialize<'de> for Seconds {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Number(f64),
            Text(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Number(n) if n.is_finite() && n >= 0.0 => Ok(Seconds(n)),
            Raw::Number(n) => Err(D::Error::custom(format!("{n} is not a duration"))),
            Raw::Text(text) => parse_duration(&text).map(Seconds).map_err(D::Error::custom),
        }
    }
}

impl Serialize for Seconds {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("500ms"), Ok(0.5));
        assert_eq!(parse_duration("0.5us"), Ok(0.5e-6));
        assert_eq!(parse_duration("60ns"), Ok(60e-9));
        assert_eq!(parse_duration("2s"), Ok(2.0));
        assert_eq!(parse_duration("15m"), Ok(900.0));
        assert_eq!(parse_duration("1.5h"), Ok(5400.0));
        assert!(parse_duration("12").is_err());
        assert!(parse_duration("3 weeks").is_err());
    }

    #[test]
    fn from_toml() {
        #[derive(Deserialize)]
        struct T {
            a: Seconds,
            b: Seconds,
            c: Seconds,
        }
        let t: T = toml::from_str("a = \"250ms\"\nb = 3\nc = 0.5").unwrap();
        assert_eq!((t.a.0, t.b.0, t.c.0), (0.25, 3.0, 0.5));
    }
}
