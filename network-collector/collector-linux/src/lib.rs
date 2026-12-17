#![cfg(target_os = "linux")]
use collector_core::{Direction, MatchQuality, Observation, Timestamp, TimestampKind};
use std::{
    ffi::CString,
    io,
    mem::{size_of, size_of_val, zeroed},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr,
    time::Instant,
};

fn checked(n: i32) -> io::Result<i32> {
    if n == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(n)
    }
}

pub struct Capture {
    fd: OwnedFd,
    point: u64,
    epoch: u64,
    clock: u64,
    egress_forward: bool,
    sequence: u64,
    drops: u64,
}

pub struct Frame {
    pub observation: Observation,
    pub outgoing: bool,
    pub vlan_tci: Option<u16>,
    bytes: [u8; 128],
}

impl Frame {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.observation.capture_len as usize]
    }
}

impl Capture {
    pub fn open(
        interface: &str,
        point: u64,
        epoch: u64,
        clock: u64,
        egress_forward: bool,
    ) -> io::Result<Self> {
        let name = CString::new(interface)?;
        let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
        if index == 0 {
            return Err(io::Error::last_os_error());
        }
        // Protocol zero keeps reception disabled until the interface-specific bind.
        unsafe {
            let fd = OwnedFd::from_raw_fd(checked(libc::socket(
                libc::AF_PACKET,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                0,
            ))?);
            for (level, key, value) in [
                (libc::SOL_SOCKET, libc::SO_RCVBUF, 65536i32),
                (libc::SOL_SOCKET, libc::SO_TIMESTAMPNS, 1),
                (libc::SOL_PACKET, libc::PACKET_AUXDATA, 1),
            ] {
                checked(libc::setsockopt(
                    fd.as_raw_fd(),
                    level,
                    key,
                    (&value as *const i32).cast(),
                    size_of_val(&value) as _,
                ))?;
            }
            let mut addr: libc::sockaddr_ll = zeroed();
            addr.sll_family = libc::AF_PACKET as _;
            addr.sll_ifindex = index as _;
            addr.sll_protocol = (libc::ETH_P_ALL as u16).to_be();
            checked(libc::bind(
                fd.as_raw_fd(),
                (&addr as *const libc::sockaddr_ll).cast(),
                size_of_val(&addr) as _,
            ))?;
            Ok(Self {
                fd,
                point,
                epoch,
                clock,
                egress_forward,
                sequence: 0,
                drops: 0,
            })
        }
    }

    pub fn drops(&mut self) -> io::Result<u64> {
        unsafe {
            let mut stats: libc::tpacket_stats = zeroed();
            let mut length = size_of_val(&stats) as _;
            checked(libc::getsockopt(
                self.fd.as_raw_fd(),
                libc::SOL_PACKET,
                libc::PACKET_STATISTICS,
                (&mut stats as *mut libc::tpacket_stats).cast(),
                &mut length,
            ))?;
            self.drops += u64::from(stats.tp_drops);
            Ok(self.drops)
        }
    }

    pub fn next_until(&mut self, deadline: Instant) -> io::Result<Option<Frame>> {
        let fd = self.fd.as_raw_fd();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let mut p = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = checked(unsafe {
                libc::poll(
                    &mut p,
                    1,
                    left.as_millis().saturating_add(1).min(i32::MAX as _) as i32,
                )
            });
            match ready {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
                Ok(0) => continue,
                _ => {}
            }
            match self.receive() {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue
                }
                result => return result.map(Some),
            }
        }
    }

    fn receive(&mut self) -> io::Result<Frame> {
        let mut bytes = [0; 128];
        let mut control = [0usize; 32];
        // recvmsg owns no pointers after returning. All buffers are aligned and live for this call.
        unsafe {
            let mut from: libc::sockaddr_ll = zeroed();
            let mut iov = libc::iovec {
                iov_base: bytes.as_mut_ptr().cast(),
                iov_len: bytes.len(),
            };
            let mut msg: libc::msghdr = zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_name = (&mut from as *mut libc::sockaddr_ll).cast();
            msg.msg_namelen = size_of_val(&from) as _;
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = size_of_val(&control);
            let n = libc::recvmsg(self.fd.as_raw_fd(), &mut msg, libc::MSG_TRUNC);
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            if msg.msg_flags & libc::MSG_CTRUNC != 0 {
                return Err(io::Error::other("truncated ancillary metadata"));
            }
            let mut ns = None;
            let mut vlan_tci = None;
            let mut c = libc::CMSG_FIRSTHDR(&msg);
            while !c.is_null() {
                let hdr = &*c;
                if (hdr.cmsg_level, hdr.cmsg_type) == (libc::SOL_SOCKET, libc::SCM_TIMESTAMPNS)
                    && hdr.cmsg_len >= libc::CMSG_LEN(size_of::<libc::timespec>() as _) as usize
                {
                    let ts: libc::timespec = ptr::read_unaligned(libc::CMSG_DATA(c).cast());
                    if (0..1_000_000_000).contains(&ts.tv_nsec) {
                        ns = u64::try_from(ts.tv_sec)
                            .ok()
                            .and_then(|v| v.checked_mul(1_000_000_000))
                            .and_then(|v| v.checked_add(ts.tv_nsec as u64));
                    }
                }
                if (hdr.cmsg_level, hdr.cmsg_type) == (libc::SOL_PACKET, libc::PACKET_AUXDATA)
                    && hdr.cmsg_len
                        >= libc::CMSG_LEN(size_of::<libc::tpacket_auxdata>() as _) as usize
                {
                    let aux: libc::tpacket_auxdata = ptr::read_unaligned(libc::CMSG_DATA(c).cast());
                    if aux.tp_status & libc::TP_STATUS_VLAN_VALID != 0 {
                        vlan_tci = Some(aux.tp_vlan_tci);
                    }
                }
                c = libc::CMSG_NXTHDR(&msg, c);
            }
            let ns = ns.ok_or_else(|| io::Error::other("missing kernel realtime timestamp"))?;
            let outgoing = from.sll_pkttype == libc::PACKET_OUTGOING;
            let direction = if outgoing == self.egress_forward {
                Direction::Forward
            } else {
                Direction::Reverse
            };
            let ether_type = (from.sll_hatype == libc::ARPHRD_ETHER && n >= 14)
                .then(|| u16::from_be_bytes([bytes[12], bytes[13]]))
                .filter(|field| *field >= 0x0600);
            self.sequence += 1;
            let observation = Observation {
                version: 1,
                point: self.point,
                epoch: self.epoch,
                sequence: self.sequence,
                direction,
                frame_len: n as u32,
                capture_len: (n as usize).min(bytes.len()) as _,
                ether_type,
                flow: 0,
                packet: self.sequence,
                packet_epoch: self.epoch,
                quality: MatchQuality::Weak,
                timestamp: Timestamp {
                    ns,
                    kind: TimestampKind::Software,
                    clock: self.clock,
                    epoch: self.epoch,
                    uncertainty_ns: None,
                },
                sample_every: 1,
                drops: self.drops()?,
            };
            Ok(Frame {
                observation,
                outgoing,
                vlan_tci,
                bytes,
            })
        }
    }
}
