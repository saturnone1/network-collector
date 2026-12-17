//! Payload-free observation records shared by capture and replay.
pub mod analysis;
use std::io::{self, BufRead, Read};

/// Read one closed interval. Bound the allocation before consuming a line.
pub fn read_batch(mut input: impl BufRead) -> io::Result<Vec<Observation>> {
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidData, message);
    let mut batch = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        let n = input
            .by_ref()
            .take((MAX_LINE_BYTES + 1) as u64)
            .read_line(&mut line)?;
        if n == 0 {
            return Ok(batch);
        }
        if n > MAX_LINE_BYTES || batch.len() == MAX_RECORDS {
            return Err(invalid("batch limit exceeded"));
        }
        batch.push(line.parse().map_err(invalid)?);
    }
}
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Direction {
    Forward,
    Reverse,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchQuality {
    Exact,
    Weak,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimestampKind {
    Software,
    Hardware,
    Synthetic,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timestamp {
    pub ns: u64,
    pub kind: TimestampKind,
    pub clock: u64,
    pub epoch: u64,
    pub uncertainty_ns: Option<u64>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Observation {
    pub version: u8,
    pub point: u64,
    pub epoch: u64,
    pub sequence: u64,
    pub direction: Direction,
    pub frame_len: u32,
    pub capture_len: u32,
    pub ether_type: Option<u16>,
    pub flow: u64,
    pub packet: u64,
    pub packet_epoch: u64,
    pub quality: MatchQuality,
    pub timestamp: Timestamp,
    pub sample_every: u32,
    pub drops: u64,
}

pub const MAX_RECORDS: usize = 65536;
pub const MAX_LINE_BYTES: usize = 512;

impl Observation {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 {
            return Err("unsupported record version");
        }
        if self.capture_len > self.frame_len || self.sample_every == 0 {
            return Err("invalid length or sampling interval");
        }
        Ok(())
    }
}

fn optional<T: fmt::Display>(value: Option<T>) -> String {
    value.map(|v| v.to_string()).unwrap_or_else(|| "-".into())
}
impl fmt::Display for Observation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let t = self.timestamp;
        write!(
            f,
            "{} {} {} {} {:?} {} {} {} {} {} {} {:?} {} {:?} {} {} {} {} {}",
            self.version,
            self.point,
            self.epoch,
            self.sequence,
            self.direction,
            self.frame_len,
            self.capture_len,
            optional(self.ether_type),
            self.flow,
            self.packet,
            self.packet_epoch,
            self.quality,
            t.ns,
            t.kind,
            t.clock,
            t.epoch,
            optional(t.uncertainty_ns),
            self.sample_every,
            self.drops
        )
    }
}
impl FromStr for Observation {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() > MAX_LINE_BYTES {
            return Err("oversized record");
        }
        let mut fields = s.split_ascii_whitespace();
        let mut next = || fields.next().ok_or("missing field");
        macro_rules! num {
            () => {
                next()?.parse().map_err(|_| "invalid number")?
            };
        }
        macro_rules! opt {
            () => {
                match next()? {
                    "-" => None,
                    x => Some(x.parse().map_err(|_| "invalid optional number")?),
                }
            };
        }
        let obs = Self {
            version: num!(),
            point: num!(),
            epoch: num!(),
            sequence: num!(),
            direction: match next()? {
                "Forward" => Direction::Forward,
                "Reverse" => Direction::Reverse,
                _ => return Err("invalid direction"),
            },
            frame_len: num!(),
            capture_len: num!(),
            ether_type: opt!(),
            flow: num!(),
            packet: num!(),
            packet_epoch: num!(),
            quality: match next()? {
                "Exact" => MatchQuality::Exact,
                "Weak" => MatchQuality::Weak,
                _ => return Err("invalid quality"),
            },
            timestamp: Timestamp {
                ns: num!(),
                kind: match next()? {
                    "Software" => TimestampKind::Software,
                    "Hardware" => TimestampKind::Hardware,
                    "Synthetic" => TimestampKind::Synthetic,
                    _ => return Err("invalid timestamp kind"),
                },
                clock: num!(),
                epoch: num!(),
                uncertainty_ns: opt!(),
            },
            sample_every: num!(),
            drops: num!(),
        };
        if fields.next().is_some() {
            return Err("trailing fields");
        }
        obs.validate()?;
        Ok(obs)
    }
}
