//! Analyze one finite observation interval for two explicitly selected points.
use crate::{Direction, MatchQuality, Observation, MAX_RECORDS};
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub struct Report {
    pub records: usize,
    pub replayed: usize,
    pub missing_sequences: u128,
    pub capture_gap: bool,
    pub unmatched_records: usize,
    pub ambiguous_records: usize,
    pub rejected_pairs: usize,
    pub samples: Vec<Sample>,
}
#[derive(Debug)]
pub struct Sample {
    pub flow: u64,
    pub direction: Direction,
    pub packet_epoch: u64,
    pub packet: u64,
    pub delay_ns: u64,
    pub difference_ns: Option<i128>,
}
impl Report {
    pub fn magnitude_summary(&self, direction: Direction) -> (usize, u128, u128) {
        self.samples
            .iter()
            .filter(|s| s.direction == direction)
            .filter_map(|s| s.difference_ns)
            .map(i128::unsigned_abs)
            .fold((0, 0, 0), |(count, sum, max), v| {
                (count + 1, sum + v, max.max(v))
            })
    }
}

pub fn analyze(
    records: &[Observation],
    a: u64,
    b: u64,
    max_delay_ns: u64,
    max_uncertainty_ns: u64,
) -> Result<Report, &'static str> {
    if a == b || records.len() > MAX_RECORDS {
        return Err("distinct points and bounded input required");
    }
    let mut report = Report {
        records: records.len(),
        ..Report::default()
    };
    let mut stream = BTreeMap::new();
    let mut epochs = BTreeMap::new();
    for r in records {
        r.validate()?;
        if r.point != a && r.point != b {
            return Err("unexpected point");
        }
        if epochs
            .insert(r.point, r.epoch)
            .is_some_and(|old| old != r.epoch)
        {
            return Err("split input at source epoch boundary");
        }
        if let Some(prior) = stream.insert((r.point, r.sequence), r) {
            if prior != r {
                return Err("conflicting source record identity");
            }
            report.replayed += 1;
        }
    }
    let mut packets = BTreeMap::new();
    let mut previous: BTreeMap<u64, u64> = BTreeMap::new();
    for r in stream.values().copied() {
        if let Some(prev) = previous.insert(r.point, r.sequence) {
            report.missing_sequences += u128::from(r.sequence - prev - 1)
        }
        report.capture_gap |= r.drops != 0 || r.sample_every != 1;
        packets
            .entry((r.flow, r.direction, r.packet_epoch, r.packet))
            .or_insert_with(Vec::new)
            .push(r);
    }
    report.capture_gap |= report.missing_sequences > 0;
    let mut ordered = Vec::new();
    for ((flow, direction, packet_epoch, packet), group) in packets {
        let sender = if direction == Direction::Forward {
            a
        } else {
            b
        };
        let tx = group
            .iter()
            .filter(|r| r.point == sender)
            .copied()
            .collect::<Vec<_>>();
        let rx = group
            .iter()
            .filter(|r| r.point != sender)
            .copied()
            .collect::<Vec<_>>();
        let mut sample = None;
        match (tx.as_slice(), rx.as_slice()) {
            ([s], [r]) => {
                let (t, u) = (s.timestamp, r.timestamp);
                let good_clock = t.clock == u.clock
                    && t.epoch == u.epoch
                    && t.kind == u.kind
                    && t.uncertainty_ns
                        .zip(u.uncertainty_ns)
                        .and_then(|(x, y)| x.checked_add(y))
                        .is_some_and(|e| e <= max_uncertainty_ns);
                let delay = u.ns.checked_sub(t.ns).filter(|d| *d <= max_delay_ns);
                if let Some(delay_ns) = delay.filter(|_| {
                    good_clock
                        && !report.capture_gap
                        && s.quality == MatchQuality::Exact
                        && r.quality == MatchQuality::Exact
                        && s.frame_len == r.frame_len
                        && s.ether_type == r.ether_type
                }) {
                    sample = Some(Sample {
                        flow,
                        direction,
                        packet_epoch,
                        packet,
                        delay_ns,
                        difference_ns: None,
                    });
                } else {
                    report.rejected_pairs += 1
                }
            }
            ([], [_]) | ([_], []) => report.unmatched_records += 1,
            _ => report.ambiguous_records += group.len(),
        }
        // A missing/ambiguous receiver breaks successive variation at that sender event.
        for s in tx {
            ordered.push((
                flow,
                direction,
                s.sequence,
                s.timestamp,
                packet_epoch,
                sample.take(),
            ))
        }
    }
    ordered.sort_by_key(|r| (r.0, r.1, r.2));
    let mut previous = None;
    for (flow, direction, _, t, packet_epoch, sample) in ordered {
        let key = (flow, direction, t.clock, t.epoch, t.kind, packet_epoch);
        if let Some(mut s) = sample {
            if let Some((_, delay)) = previous.filter(|(old, _)| *old == key) {
                s.difference_ns = Some(i128::from(s.delay_ns) - i128::from(delay));
            }
            previous = Some((key, s.delay_ns));
            report.samples.push(s);
        } else {
            previous = None
        }
    }
    Ok(report)
}
