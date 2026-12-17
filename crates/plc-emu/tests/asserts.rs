//! `ASSERT` in a scenario: the steps in which an `ASSERT` of a program fails, fail.

use plc_emu::scenario::{self, Time};

const SITE: &str = r#"
    [site]
    name = "asserts"
    http = "127.0.0.1:0"

    [[devices]]
    name = "plc"
    listen = "127.0.0.1:0"
    maps = ["map.toml"]
    programs = ["main.st"]
    initial = { limit = 1000 }
"#;

const MAP: &str = r#"
    [points]
    limit = { address = 40001, type = "uint16", access = "read-write" }
"#;

const MAIN: &str = "PROGRAM Main
    VAR n : INT; END_VAR
    n := n + 1;
    ASSERT(n <= limit);
    END_PROGRAM";

const SCENARIO: &str = r#"
    [scenario]
    name = "asserts"
    site = "site.toml"
    device = "plc"

    [[step]]
    name = "the limit holds"
    wait = "1s"
    expect = ["limit == 1000"]

    [[step]]
    name = "a lower limit"
    write = { limit = 5 }
    wait = "1s"
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_step_in_which_an_assert_fails_fails() {
    let folder = std::env::temp_dir().join(format!("plc-emu-asserts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("a folder");
    for (file, text) in [
        ("site.toml", SITE),
        ("map.toml", MAP),
        ("main.st", MAIN),
        ("test.toml", SCENARIO),
    ] {
        std::fs::write(folder.join(file), text).expect("a file");
    }
    let outcome = scenario::run_in(&folder.join("test.toml"), Some(Time::Simulated))
        .await
        .expect("the scenario runs");
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(outcome.passed, 1, "{:?}", outcome.steps);
    let failures = &outcome.steps[1].failures;
    assert!(
        failures.len() == 1
            && failures[0].contains("times an ASSERT failed, the last: plc: ")
            && failures[0].contains("main.st:4:5: ASSERT n <= limit failed: "),
        "{failures:?}"
    );
}
