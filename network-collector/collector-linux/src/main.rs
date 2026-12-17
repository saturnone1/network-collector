#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        io::{self, Write},
        time::{Duration, Instant},
    };
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [interface, point, epoch, clock, role, count, millis] = args.as_slice() else {
        return Err("usage: collector-linux IFACE POINT EPOCH CLOCK egress-forward|ingress-forward MAX_RECORDS MAX_MS".into());
    };
    let forward = match role.as_str() {
        "egress-forward" => true,
        "ingress-forward" => false,
        _ => return Err("invalid direction mapping".into()),
    };
    let count: usize = count.parse()?;
    let millis: u64 = millis.parse()?;
    if !(1..=65536).contains(&count) || !(1..=60000).contains(&millis) {
        return Err("limits: 1..65536 records, 1..60000 ms".into());
    }
    let mut capture = collector_linux::Capture::open(
        interface,
        point.parse()?,
        epoch.parse()?,
        clock.parse()?,
        forward,
    )?;
    let end = Instant::now() + Duration::from_millis(millis);
    let mut records = Vec::with_capacity(count);
    while records.len() < count {
        let Some(frame) = capture.next_until(end)? else {
            break;
        };
        records.push((frame.observation, frame.vlan_tci));
    }
    let drops = capture.drops()?;
    drop(capture);
    eprintln!("interface={interface} timestamp=kernel-software-realtime uncertainty=unknown drops={drops}");
    let mut output = io::BufWriter::new(io::stdout().lock());
    for (record, vlan) in records {
        if let Some(tag) = vlan {
            eprintln!("sequence={} stripped_vlan_tci={tag}", record.sequence);
        }
        writeln!(output, "{record}")?;
    }
    output.flush()?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("collector-linux requires Linux");
    std::process::exit(2);
}
