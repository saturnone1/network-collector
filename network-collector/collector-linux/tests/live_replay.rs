#![cfg(target_os = "linux")]
use collector_core::{analysis::analyze, Direction, Observation};

#[test]
fn isolated_veth_recording() {
    let records: Vec<Observation> = include_str!("../evidence/live.obs")
        .lines()
        .map(|line| line.parse().unwrap())
        .collect();
    let report = analyze(&records, 1, 2, 10_000_000, 1_000_000).unwrap();
    assert_eq!(report.samples.len(), 24);
    assert!(!report.capture_gap);
    assert_eq!(
        report.magnitude_summary(Direction::Forward),
        (10, 7909, 1874)
    );
    assert_eq!(
        report.magnitude_summary(Direction::Reverse),
        (10, 2986, 1213)
    );
}
