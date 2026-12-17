use collector_core::{
    analysis::{analyze, Report},
    *,
};

fn pair(sequence: u64, delay: u64) -> [Observation; 2] {
    let a = Observation {
        version: 1,
        point: 1,
        epoch: 101,
        sequence,
        direction: Direction::Forward,
        frame_len: 128,
        capture_len: 32,
        ether_type: Some(0x88b5),
        flow: 7,
        packet: sequence,
        packet_epoch: 10,
        quality: MatchQuality::Exact,
        timestamp: Timestamp {
            ns: sequence * 1_000_000,
            kind: TimestampKind::Synthetic,
            clock: 1,
            epoch: 3,
            uncertainty_ns: Some(0),
        },
        sample_every: 1,
        drops: 0,
    };
    let mut b = a;
    b.point = 2;
    b.epoch = 789;
    b.timestamp.ns += delay;
    [a, b]
}
fn report(records: &[Observation]) -> Report {
    analyze(records, 1, 2, 10_000_000, 0).unwrap()
}
#[test]
fn signed_variation_in_sender_order_with_receiver_reordering() {
    let mut data = [pair(1, 2_000_000), pair(2, 5_000_000), pair(3, 4_000_000)].concat();
    data[3].sequence = 3;
    data[5].sequence = 2;
    data.reverse();
    let r = report(&data);
    assert_eq!(
        r.samples
            .iter()
            .map(|s| (s.delay_ns, s.difference_ns))
            .collect::<Vec<_>>(),
        [
            (2_000_000, None),
            (5_000_000, Some(3_000_000)),
            (4_000_000, Some(-1_000_000))
        ]
    );
    assert_eq!(
        r.magnitude_summary(Direction::Forward),
        (2, 4_000_000, 3_000_000)
    );
}
#[test]
fn replay_is_idempotent_but_duplicate_packet_is_ambiguous() {
    let mut data = pair(1, 0).to_vec();
    data.push(data[0]);
    let r = report(&data);
    assert_eq!((r.samples[0].delay_ns, r.replayed), (0, 1));
    data[2].sequence = 2;
    let r = report(&data);
    assert_eq!((r.ambiguous_records, r.samples.len()), (3, 0));
    data[2].sequence = 1;
    data[2].flow = 9;
    assert!(analyze(&data, 1, 2, 100, 0).is_err());
}
#[test]
fn epoch_and_wrap_boundaries() {
    let mut data = [pair(1, 1), pair(2, 1)].concat();
    for r in &mut data[..2] {
        r.packet = u64::MAX;
    }
    for r in &mut data[2..] {
        r.packet = 0;
        r.packet_epoch += 1;
    }
    let r = report(&data);
    assert_eq!(r.samples.len(), 2);
    assert_eq!(r.samples[1].difference_ns, None);
    data[2].sequence = 0;
    data[2].epoch += 1;
    assert!(analyze(&data, 1, 2, 10, 0).is_err());
}
#[test]
fn single_observer_missing_receiver_and_capture_gap() {
    let mut data = [pair(1, 1), pair(2, 1), pair(3, 1)].concat();
    let r = report(&[data[0], data[2]]);
    assert_eq!((r.unmatched_records, r.samples.len()), (2, 0));
    data.remove(3);
    let r = report(&data);
    assert_eq!(
        (r.missing_sequences, r.unmatched_records, r.rejected_pairs),
        (1, 1, 2)
    );
    assert!(r.capture_gap);
    data[4].sequence = 2;
    let r = report(&data);
    assert_eq!(r.unmatched_records, 1);
    assert_eq!(r.samples[1].difference_ns, None);
}
#[test]
fn directions_and_flows_are_independent() {
    let mut data = [pair(1, 1), pair(2, 3), pair(3, 5)].concat();
    for r in &mut data[2..4] {
        r.direction = Direction::Reverse;
        r.point = 3 - r.point;
        r.epoch = if r.point == 1 { 101 } else { 789 };
    }
    for r in &mut data[4..] {
        r.flow = 11
    }
    let r = report(&data);
    assert_eq!(r.samples.len(), 3);
    assert!(r.samples.iter().all(|s| s.difference_ns.is_none()));
    assert!(r
        .samples
        .iter()
        .any(|s| s.direction == Direction::Reverse && s.delay_ns == 3));
}
#[test]
fn invalid_clock_identity_quality_sampling_and_window() {
    let base = pair(1, 1);
    for change in 0..12 {
        let mut data = base;
        let r = &mut data[1];
        match change {
            0 => r.timestamp.clock += 1,
            1 => r.timestamp.epoch += 1,
            2 => r.timestamp.uncertainty_ns = None,
            3 => r.timestamp.uncertainty_ns = Some(1),
            4 => r.timestamp.kind = TimestampKind::Hardware,
            5 => r.quality = MatchQuality::Weak,
            6 => r.frame_len += 1,
            7 => r.sample_every = 2,
            8 => r.drops = 1,
            9 => r.timestamp.ns = 0,
            10 => r.timestamp.ns += 10_000_000,
            _ => r.ether_type = None,
        }
        let out = report(&data);
        assert_eq!(out.rejected_pairs, 1, "case {change}");
    }
    let mut data = base;
    data[1].flow += 1;
    assert_eq!(report(&data).unmatched_records, 2);
}
#[test]
fn opaque_truncated_record_roundtrip_and_limits() {
    let mut o = pair(1, 1)[0];
    o.ether_type = None;
    o.quality = MatchQuality::Weak;
    let line = format!("{o}\n");
    let batch = read_batch(line.as_bytes()).unwrap();
    assert_eq!(batch, [o]);
    assert!(read_batch("x".repeat(MAX_LINE_BYTES + 1).as_bytes()).is_err());
    assert!(read_batch(line.repeat(MAX_RECORDS + 1).as_bytes()).is_err());
    assert!(analyze(&vec![o; MAX_RECORDS + 1], 1, 2, 10, 0).is_err());
    o.capture_len = 129;
    assert!(read_batch(o.to_string().as_bytes()).is_err());
    o.version = 0;
    assert!(o.validate().is_err());
}
