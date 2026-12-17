#[cfg(target_os = "linux")]
mod lab {
    use collector_core::{Direction, MatchQuality};
    use collector_linux::{Capture, Frame};
    use std::{
        error::Error,
        fs, io,
        mem::{size_of_val, zeroed},
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::fs::MetadataExt,
        },
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    type Result<T> = std::result::Result<T, Box<dyn Error>>;
    fn now() -> Result<u64> {
        Ok(SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .try_into()?)
    }

    // Ethernet/IPv4/UDP with a valid IPv4 checksum. IPv4 permits zero UDP checksum.
    fn datagram(id: u8, reverse: bool, opaque: bool) -> Vec<u8> {
        let (s, d) = if reverse { (2, 1) } else { (1, 2) };
        let mut f = vec![0; 180];
        f[..6].copy_from_slice(&[2, 0, 0, 0, 0, d]);
        f[6..12].copy_from_slice(&[2, 0, 0, 0, 0, s]);
        f[12..14].copy_from_slice(&(if opaque { 0x88b5u16 } else { 0x0800 }).to_be_bytes());
        if !opaque {
            f[14] = 0x45;
            f[16..18].copy_from_slice(&166u16.to_be_bytes());
            f[22] = 64;
            f[23] = 17;
            f[26..30].copy_from_slice(&[192, 0, 2, s]);
            f[30..34].copy_from_slice(&[192, 0, 2, d]);
            let mut sum: u32 = f[14..34]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|v| u16::from_be_bytes([v[0], v[1]]) as u32)
                .sum();
            while sum > 65535 {
                sum = (sum & 65535) + (sum >> 16);
            }
            f[24..26].copy_from_slice(&(!(sum as u16)).to_be_bytes());
            f[34..36].copy_from_slice(&40001u16.to_be_bytes());
            f[36..38].copy_from_slice(&40002u16.to_be_bytes());
            f[38..40].copy_from_slice(&146u16.to_be_bytes());
        }
        f[42..50].copy_from_slice(b"NCFIX001");
        f[50] = id;
        f
    }

    fn transmit(fd: &OwnedFd, index: u32, f: &[u8]) -> Result<()> {
        unsafe {
            let mut addr: libc::sockaddr_ll = zeroed();
            addr.sll_family = libc::AF_PACKET as _;
            addr.sll_ifindex = index as _;
            addr.sll_protocol = u16::from_ne_bytes([f[12], f[13]]);
            addr.sll_halen = 6;
            addr.sll_addr[..6].copy_from_slice(&f[..6]);
            if libc::sendto(
                fd.as_raw_fd(),
                f.as_ptr().cast(),
                f.len(),
                0,
                (&addr as *const libc::sockaddr_ll).cast(),
                size_of_val(&addr) as _,
            ) != f.len() as isize
            {
                return Err(io::Error::last_os_error().into());
            }
        }
        Ok(())
    }
    fn observe(c: &mut Capture, f: &[u8], end: Instant) -> Result<Frame> {
        while let Some(v) = c.next_until(end)? {
            if v.bytes() == &f[..128] && v.observation.frame_len == 180 {
                return Ok(v);
            }
        }
        Err("fixture capture deadline".into())
    }
    pub fn run() -> Result<()> {
        if fs::metadata("/proc/self/ns/net")?.ino() == fs::metadata("/proc/1/ns/net")?.ino() {
            return Err("requires disposable network namespace".into());
        }
        let names: Vec<_> = fs::read_to_string("/proc/net/dev")?
            .lines()
            .skip(2)
            .filter_map(|v| v.split_once(':').map(|p| p.0.trim().to_owned()))
            .collect();
        if names.len() != 3
            || !["lo", "nc-a", "nc-b"]
                .iter()
                .all(|s| names.iter().any(|n| n == s))
        {
            return Err("requires exactly lo and isolated nc-a/nc-b".into());
        }
        let ia = unsafe { libc::if_nametoindex(c"nc-a".as_ptr()) };
        let ib = unsafe { libc::if_nametoindex(c"nc-b".as_ptr()) };
        let fd = unsafe {
            let raw = libc::socket(libc::AF_PACKET, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 0);
            if raw < 0 {
                return Err(io::Error::last_os_error().into());
            }
            OwnedFd::from_raw_fd(raw)
        };
        let epoch = now()?;
        let mut a = Capture::open("nc-a", 1, epoch, 1, true)?;
        let mut b = Capture::open("nc-b", 2, epoch, 1, false)?;
        let end = Instant::now() + Duration::from_secs(3);
        for id in 0u8..24 {
            let rev = id >= 12;
            let opaque = id % 12 >= 8;
            std::thread::sleep(Duration::from_millis([2, 5, 1, 4][id as usize % 4]));
            let f = datagram(id, rev, opaque);
            let start = now()?;
            transmit(&fd, if rev { ib } else { ia }, &f)?;
            let x = observe(&mut a, &f, end)?;
            let y = observe(&mut b, &f, end)?;
            let finish = now()?;
            for v in [x, y] {
                let mut o = v.observation;
                if o.direction
                    != if rev {
                        Direction::Reverse
                    } else {
                        Direction::Forward
                    }
                    || o.drops != 0
                    || o.ether_type != Some(if opaque { 0x88b5 } else { 0x800 })
                    || !(start..=finish).contains(&o.timestamp.ns)
                {
                    return Err(
                        "fixture direction, metadata, drops or realtime bracket failed".into(),
                    );
                }
                o.quality = MatchQuality::Exact;
                o.flow = if opaque { 2 } else { 1 };
                o.packet = id as u64;
                o.timestamp.uncertainty_ns = Some(finish - start);
                println!("{o}");
                eprintln!(
                    "id={id} point={} before_ns={start} stamp_ns={} after_ns={finish}",
                    o.point, o.timestamp.ns
                );
            }
        }
        if a.drops()? + b.drops()? != 0 {
            return Err("final socket drops".into());
        }
        Ok(())
    }
}
#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    lab::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    std::process::exit(2)
}
