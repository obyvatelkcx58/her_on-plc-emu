//! Simulated time on the example site: a run goes the same way every time, however its time is
//! cut into steps.

use std::path::Path;

use plc_emu::{runtime::Runtime, site::Site};
use plc_emu_core::Scalar;
use plc_emu_st::Value;

/// Starts the station at 150 m3/h after a second, lets a minute pass in steps of `step_ms`, and
/// says what every device holds then.
fn a_minute(site: &Site, step_ms: f64) -> Vec<String> {
    let mut runtime = Runtime::simulated(site).expect("the example builds");
    runtime.advance(1000.0);
    runtime
        .poke(None, "DEMAND", Value::Real(150.0))
        .expect("the world's demand");
    let station = &runtime.stations[runtime.station("station").expect("the station")].device;
    for (name, value) in [("flowSet", 150.0), ("runCmd", 1.0)] {
        let tag = station.tag(name).expect("a value of the station");
        station
            .image()
            .set_scalar(tag, &Scalar::Number(value))
            .expect("a number");
    }
    let mut left = 60_000.0;
    while left > 0.0 {
        runtime.advance(step_ms.min(left));
        left -= step_ms;
    }
    assert!((runtime.sim_ms() - 61_000.0).abs() < 1e-6);
    runtime
        .stations
        .iter()
        .flat_map(|station| {
            let scans = format!("{}: {} scans", station.config.name, station.scans);
            let values =
                station.device.snapshot().into_iter().map(|value| {
                    format!("{}.{} = {}", station.config.name, value.name, value.value)
                });
            std::iter::once(scans).chain(values).collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn a_run_goes_the_same_way_however_its_time_is_cut() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/pumping/site.toml");
    let site = Site::load(&path).expect("the example site");
    let whole = a_minute(&site, 60_000.0);
    assert!(
        whole.contains(&"station.state = 2".to_owned())
            && whole.contains(&"station.pumpsRunning = 1".to_owned()),
        "the station runs: {whole:#?}"
    );
    assert_eq!(whole, a_minute(&site, 50.0));
    assert_eq!(whole, a_minute(&site, 7.3));
}
