use std::time::Duration;

use super::*;

fn serial(text: &str) -> Serial {
    toml::from_str(text).unwrap()
}

#[test]
fn what_is_left_out_is_as_the_specification_has_it() {
    let line = serial("port = \"/dev/ttyUSB0\"");
    assert_eq!(line.to_string(), "/dev/ttyUSB0 19200 8E1");
    let line = serial("port = \"COM3\"\nbaud = 9600\nparity = \"none\"");
    assert_eq!(line.to_string(), "COM3 9600 8N2");
    let line = serial("port = \"COM3\"\nparity = \"odd\"\nstop_bits = 2");
    assert_eq!(line.to_string(), "COM3 19200 8O2");

    assert!(line.check().is_ok());
    assert!(serial("port = \"a\"\nstop_bits = 3").check().is_err());
    assert!(serial("port = \"a\"\nbaud = 0").check().is_err());
    assert!(toml::from_str::<Serial>("port = \"a\"\nbits = 7").is_err());
}

#[test]
fn a_character_has_eleven_bits_and_a_silence_three_and_a_half_characters() {
    let line = serial("port = \"a\"\nbaud = 1000");
    assert_eq!(line.character(), Duration::from_millis(11));
    assert_eq!(line.silence(), Duration::from_micros(38_500));
    let line = serial("port = \"a\"\nbaud = 1000\nparity = \"none\"\nstop_bits = 1");
    assert_eq!(line.character(), Duration::from_millis(10));
    let fast = serial("port = \"a\"\nbaud = 115200");
    assert_eq!(fast.silence(), Duration::from_micros(1750));
}
