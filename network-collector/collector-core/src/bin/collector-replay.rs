use collector_core::{analysis::analyze, read_batch, Direction};
use std::{env, io, process::ExitCode};

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let mut number = || -> Result<u64, Box<dyn std::error::Error>> {
        Ok(args
            .next()
            .ok_or("expected POINT_A POINT_B MAX_DELAY_NS MAX_UNCERTAINTY_NS")?
            .parse()?)
    };
    let (a, b, window, uncertainty) = (number()?, number()?, number()?, number()?);
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    let records = read_batch(io::stdin().lock())?;
    let r = analyze(&records, a, b, window, uncertainty)?;
    for s in &r.samples {
        println!(
            "flow={} direction={:?} packet_epoch={} packet={} delay_ns={} difference_ns={}",
            s.flow,
            s.direction,
            s.packet_epoch,
            s.packet,
            s.delay_ns,
            s.difference_ns
                .map(|d| d.to_string())
                .unwrap_or_else(|| "-".into())
        );
    }
    println!("records={} replayed={} matches={} unmatched_records={} ambiguous_records={} rejected_pairs={} missing_sequences={} capture_gap={}",r.records,r.replayed,r.samples.len(),r.unmatched_records,r.ambiguous_records,r.rejected_pairs,r.missing_sequences,r.capture_gap);
    for direction in [Direction::Forward, Direction::Reverse] {
        let (count, sum, max) = r.magnitude_summary(direction);
        println!(
            "direction={direction:?} differences={count} sum_abs_ns={sum} max_abs_ns={}",
            if count == 0 {
                "-".into()
            } else {
                max.to_string()
            }
        );
    }
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
