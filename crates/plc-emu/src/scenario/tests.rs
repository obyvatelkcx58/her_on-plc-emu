use std::time::Duration;

use plc_emu_core::{Area, Scalar};
use serde_json::json;

use super::*;

#[test]
fn expectations() {
    let n = |value: f64| Got::Value(Scalar::Number(value));
    let wanted = |value: f64| Wanted::Value(Scalar::Number(value));
    let e = expectation("speed <= 2500 ± 1").unwrap();
    assert_eq!(
        (e.target.clone(), e.op, e.value.clone(), e.tolerance),
        (Target::Point("speed".into()), Op::Le, wanted(2500.0), 1.0)
    );
    assert!(e.holds(&n(2501.0)) && !e.holds(&n(2501.5)));
    let e = expectation("var:Main.state == 4").unwrap();
    assert_eq!(e.target, Target::Variable("Main.state".into()));
    let e = expectation("40120 != 0").unwrap();
    assert_eq!(e.target, Target::Register(Area::HoldingRegister, 120));
    assert!(e.holds(&n(3.0)) && !e.holds(&n(0.0)));
    let e = expectation("running = TRUE").unwrap();
    assert_eq!((e.op, e.value), (Op::Eq, wanted(1.0)));
    let e = expectation("world:Tank.inflow == 50 +- 0.01").unwrap();
    assert!(e.holds(&n(49.995)) && !e.holds(&n(49.98)));
    let text = |t: &str| Got::Value(Scalar::Text(t.into()));
    let e = expectation("serial == 'PS-0001'").unwrap();
    assert_eq!(e.value, Wanted::Value(Scalar::Text("PS-0001".into())));
    assert!(e.holds(&text("PS-0001")) && !e.holds(&text("PS-0002")) && !e.holds(&n(0.0)));
    let e = expectation(r#"var:Main.msg != "a +- b""#).unwrap();
    assert!(e.holds(&text("ab")) && !e.holds(&text("a +- b")));
    assert!(expectation("serial < 'B'").is_err());
    assert!(expectation("speed is big").is_err());
    assert!(expectation("== 3").is_err());
}

#[test]
fn refusals() {
    let refused = |refused| Got::Refused(refused, String::new());
    let e = expectation("40120 == illegal-address").unwrap();
    assert_eq!(e.value, Wanted::Refused(Refused::Exception(2)));
    assert!(e.holds(&refused(Refused::Exception(2))));
    assert!(!e.holds(&refused(Refused::Exception(4))));
    assert!(!e.holds(&refused(Refused::NoAnswer)));
    assert!(!e.holds(&Got::Value(Scalar::Number(2.0))));
    let e = expectation("level == no-answer").unwrap();
    assert!(e.holds(&refused(Refused::NoAnswer)));
    let e = expectation("level == 2").unwrap();
    assert!(!e.holds(&refused(Refused::Exception(2))));
    assert!(expectation("level != busy").is_err());
    assert!(expectation("var:Main.state == busy").is_err());
    assert!(expectation("world:Tank.level == no-answer").is_err());

    assert_eq!(
        wanted_refusal("Illegal value").unwrap(),
        Refused::Exception(3)
    );
    assert_eq!(wanted_refusal("06").unwrap(), Refused::Exception(6));
    assert_eq!(wanted_refusal("no-answer").unwrap(), Refused::NoAnswer);
    assert!(wanted_refusal("0").is_err() && wanted_refusal("sometimes").is_err());
    for code in 1..=u8::MAX {
        let refused = Refused::Exception(code);
        assert_eq!(wanted_refusal(&code.to_string()).unwrap(), refused);
        let named = refused.to_string();
        assert!(named.starts_with("exception ") || refusal(&named) == Some(refused));
    }
}

#[test]
fn a_report_says_every_step() {
    let step = |name: &str, failures: &[&str]| StepOutcome {
        name: name.to_owned(),
        failures: failures.iter().map(|f| (*f).to_owned()).collect(),
        took: Duration::from_micros(250_400),
    };
    let runs = [
        Ran {
            path: "tests/limit.toml".into(),
            outcome: Ok(Outcome {
                passed: 1,
                failed: vec!["speed limit: refused: speed <= 80: it is 91".to_owned()],
                name: "speed limit".to_owned(),
                steps: vec![
                    step("held", &[]),
                    step("refused", &["speed <= 80: it is 91"]),
                ],
                notes: vec!["plc has a program fault: 1 / 0".to_owned()],
            }),
            took: Duration::from_millis(500),
        },
        Ran {
            path: "tests/broken.toml".into(),
            outcome: Err("tests/broken.toml: missing field `site`".to_owned()),
            took: Duration::from_millis(1),
        },
    ];
    assert_eq!(
        report(&runs),
        json!({
            "failed": 2,
            "passed": 1,
            "seconds": 0.501,
            "scenarios": [
                {
                    "file": "tests/limit.toml",
                    "name": "speed limit",
                    "notes": ["plc has a program fault: 1 / 0"],
                    "seconds": 0.5,
                    "steps": [
                        { "failures": [], "name": "held", "passed": true, "seconds": 0.25 },
                        {
                            "failures": ["speed <= 80: it is 91"],
                            "name": "refused",
                            "passed": false,
                            "seconds": 0.25,
                        },
                    ],
                },
                {
                    "error": "tests/broken.toml: missing field `site`",
                    "file": "tests/broken.toml",
                    "seconds": 0.001,
                },
            ],
        })
    );
}
