use super::*;

#[test]
fn iso_durations() {
    assert_eq!(time_literal("T#100ms"), "T#100ms");
    assert_eq!(time_literal("PT0.1S"), "T#100ms");
    assert_eq!(time_literal("PT1M30S"), "T#90000ms");
}

#[test]
fn not_a_project() {
    let error = to_st("<html/>", "page.xml").unwrap_err();
    assert!(error.to_string().contains("not a PLCopen"), "{error}");
    assert!(to_st("<project", "broken.xml").is_err());
}
