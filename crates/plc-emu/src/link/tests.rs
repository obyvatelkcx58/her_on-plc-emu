use std::time::{Duration, Instant};

use plc_emu_core::Rng;
use plc_emu_st::Value;
use tokio::sync::watch;

use super::*;

fn cells(numbers: &[u64]) -> Vec<Cell> {
    numbers.iter().copied().map(Cell::Bits).collect()
}

/// The main part, and one that joined, as [`End`] has them talk, over places of cells.
struct Pair {
    main: Vec<Cell>,
    told_by_main: Vec<Cell>,
    part: Vec<Cell>,
    told_by_part: Vec<Cell>,
}

impl Pair {
    /// One exchange; `meanwhile` is what the part's programs do before the answer is there.
    fn exchange(&mut self, parts_own: bool, meanwhile: impl FnOnce(&mut [Cell])) {
        let news = fresh(&self.part, &mut self.told_by_part);
        meanwhile(&mut self.part);
        take(news, &mut self.main, &mut self.told_by_main, !parts_own);
        let news = fresh(&self.main, &mut self.told_by_main);
        take(news, &mut self.part, &mut self.told_by_part, true);
    }
}

#[test]
fn only_what_changed_goes_over() {
    let mut seen = Vec::new();
    let now = cells(&[1, 2, 3, 4, 5]);
    assert_eq!(fresh(&now, &mut seen), vec![(0, now.clone())]);
    assert!(fresh(&now, &mut seen).is_empty());
    let now = cells(&[1, 20, 30, 4, 50]);
    assert_eq!(
        fresh(&now, &mut seen),
        vec![(1, cells(&[20, 30])), (4, cells(&[50]))]
    );
    assert_eq!(seen, now);
    // What lies past the end of a place is not taken, and nothing fails.
    let mut held = cells(&[0, 0]);
    let taken = take(
        vec![(1, cells(&[7, 8]))],
        &mut held,
        &mut cells(&[0, 0]),
        false,
    );
    assert_eq!((held, taken), (cells(&[0, 7]), vec![1]));
}

#[test]
fn a_value_both_changed_is_the_one_whose_word_counts() {
    for (parts_own, kept) in [(true, 2), (false, 3)] {
        let mut pair = Pair {
            main: cells(&[3]),
            told_by_main: cells(&[1]),
            part: cells(&[2]),
            told_by_part: cells(&[1]),
        };
        pair.exchange(parts_own, |_| {});
        assert_eq!((&pair.main, &pair.part), (&cells(&[kept]), &cells(&[kept])));
    }
}

#[test]
fn both_ends_settle_on_the_same_values() {
    let mut rng = Rng::seeded(7);
    for round in 0..200 {
        let parts_own = round % 2 == 0;
        let mut pair = Pair {
            main: cells(&[0; 8]),
            told_by_main: cells(&[0; 8]),
            part: cells(&[0; 8]),
            told_by_part: cells(&[0; 8]),
        };
        let mut scribble = |held: &mut [Cell]| {
            for _ in 0..rng.next_u64() % 4 {
                let at = (rng.next_u64() % held.len() as u64) as usize;
                held[at] = Cell::Bits(rng.next_u64() % 5);
            }
        };
        for _ in 0..30 {
            scribble(&mut pair.main);
            scribble(&mut pair.part);
            pair.exchange(parts_own, &mut scribble);
        }
        // The programs rest: one exchange brings what is left over, one more its answer.
        pair.exchange(parts_own, |_| {});
        pair.exchange(parts_own, |_| {});
        assert_eq!(pair.main, pair.part, "round {round}");
        assert_eq!(pair.told_by_main, pair.told_by_part, "round {round}");
        assert!(fresh(&pair.main, &mut pair.told_by_main).is_empty());
    }
}

#[tokio::test]
async fn an_end_waits_for_a_scan_and_no_longer_than_it_may() {
    let (scanned, mut scans) = watch::channel(0);
    let begun = Instant::now();
    a_scan(&mut scans, Duration::from_millis(2)).await;
    assert!(begun.elapsed() >= Duration::from_millis(2));
    // One that ended while the other end had its turn counts.
    scanned.send_modify(|count| *count += 1);
    a_scan(&mut scans, PATIENCE).await;
    assert!(begun.elapsed() < PATIENCE);
}

#[test]
fn a_part_is_reached_where_its_address_means_it() {
    for (at, from, found) in [
        ("127.0.0.1:81", "127.0.0.1", Some("127.0.0.1:81")),
        ("127.0.0.1:81", "::ffff:127.0.0.1", Some("127.0.0.1:81")),
        ("127.0.0.1:81", "10.0.0.2", None),
        ("0.0.0.0:81", "10.0.0.2", Some("10.0.0.2:81")),
        ("0.0.0.0:81", "::ffff:10.0.0.2", Some("10.0.0.2:81")),
        ("10.9.0.2:81", "10.0.0.2", Some("10.9.0.2:81")),
    ] {
        let reached = reach(at.parse().unwrap(), from.parse().unwrap());
        assert_eq!(reached, found.map(|at| at.parse().unwrap()), "{at} {from}");
    }
}

#[test]
fn a_value_arrives_as_it_left() {
    let values = [
        Value::Bool(true),
        Value::Int(i64::MIN),
        Value::Real(0.1 + 0.2),
        Value::Real(-0.0),
        Value::Real(f64::INFINITY),
        Value::Time(-5),
        Value::Date(86_400_000),
        Value::Tod(1),
        Value::Dt(1_765_000_000_000),
        Value::Str("T#5s, as text".into()),
    ];
    for value in values {
        let wire = serde_json::to_string(&Cell::of(&value)).unwrap();
        let cell: Cell = serde_json::from_str(&wire).unwrap();
        assert_eq!(cell.value(&value), Some(value.clone()), "{wire}");
    }
    let nan = Cell::of(&Value::Real(f64::NAN));
    assert!(matches!(nan.value(&Value::Real(0.0)), Some(Value::Real(x)) if x.is_nan()));
    assert_eq!(nan.value(&Value::Str(String::new())), None);
}
