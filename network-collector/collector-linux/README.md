# Linux capture and isolated veth measurement

From the Rust workspace, build with `cargo build --offline -p collector-linux --bins --examples`. The collector requires CAP_NET_RAW in the target network namespace. It opens one AF_PACKET socket with protocol zero, then binds ETH_P_ALL to the named interface. It requests a 64 KiB receive buffer (Linux accounts twice the requested size), retains up to 128 frame bytes for parsing, and exports only metadata. The CLI caps the batch at 65,536 observations and 60 seconds. It closes capture before writing the buffered batch. PACKET_STATISTICS gives socket drops; a final read also goes to stderr. Interface, NIC and upstream drops are outside this counter.

`collector-linux IFACE POINT EPOCH CLOCK egress-forward|ingress-forward MAX_RECORDS MAX_MS` writes the core text format on stdout. Assign a new source epoch per capture and a clock ID per actual realtime domain. Configure the direction mapping for the interface's position relative to A and B. SCM_TIMESTAMPNS supplies software CLOCK_REALTIME ns; missing ancillary time is an error. Hardware time acquisition and clock-step detection are outside this implementation. Ordinary records carry weak identity and unknown uncertainty. The fixture alone supplies verified identities and bounded same-host observation intervals.

EtherType describes the observed Ethernet header, including opaque types and an inline VLAN outer type. AF_PACKET AUXDATA stripped VLAN TCI is emitted on stderr with its sequence; the common replay record has no auxiliary VLAN field. Host-observed length and snapshot length can differ from wire length because of offloads and omitted Ethernet FCS. This run exercised an opaque EtherType and IPv4/UDP. It did not measure VLAN reinsertion or physical-wire framing.

## Recorded run

Cpp2Rust-Pilot, WSL2 kernel 6.18.58.1-microsoft-standard-WSL2 x86_64, cargo 1.100.0, libc 0.2.191. Disposable `unshare -n` succeeded as the distro's existing root user. No persistent netns handle was created. iproute2 6.1.0-1ubuntu6.4, libbpf1, libmnl0 and ethtool were downloaded and extracted under temporary paths for this run. No system installation was required. With the extracted utilities and libraries on PATH and LD_LIBRARY_PATH, these commands reproduce the run from the repository root. Set LAB to a fresh scratch directory, and use absolute paths for the binaries.

```sh
export CARGO_TARGET_DIR="$LAB/target"
cargo build --offline -p collector-linux --examples --bins
cargo build --offline -p collector-core --bin collector-replay
unshare -n sh -ec '
  ip link add nc-a address 02:00:00:00:00:01 type veth peer name nc-b address 02:00:00:00:00:02
  ip link set nc-a addrgenmode none
  ip link set nc-b addrgenmode none
  ip link set nc-a up
  ip link set nc-b up
  "$CARGO_TARGET_DIR/debug/collector-linux" nc-a 1 20 1 egress-forward 32 750 >"$LAB/weak.obs" &
  pid=$!
  sleep 0.1
  "$CARGO_TARGET_DIR/debug/examples/live" >"$LAB/live.obs" 2>"$LAB/brackets.txt"
  wait "$pid"
'
"$CARGO_TARGET_DIR/debug/collector-replay" 1 2 10000000 1000000 <"$LAB/live.obs" >"$LAB/replay.txt"
cargo test --offline --workspace
```

Each process exits with the namespace. The generator requires a distinct namespace from PID 1 and exactly lo, nc-a and nc-b. Generated frames use the fixed peer MACs and carry distinct fixture IDs. Sleep intervals cycle through 2, 5, 1 and 4 ms before send. These intervals control emission pacing. They are separate from the inter-point delay. An earlier run with IPv6 link-local address generation enabled captured additional traffic inside the namespace; filtering to fixtures produced six missing source sequence numbers, and replay correctly rejected the batch. Disabling address generation only on the disposable pair allowed retaining every sequence.

In a separate fresh namespace on the same kernel, `ethtool -T nc-a` reported software transmit, receive and system clock, no PHC or hardware modes. `ethtool -k nc-a` reported GSO and RX/TX VLAN offload on and GRO off. `ip -details link show nc-a` reported veth, MTU 1500, promiscuity 0. No offloads were changed.

The retained run sent 24 frames of 180 bytes (4,320 bytes total), each captured to 128 bytes at both points. There were eight UDP frames and four private EtherType 0x88b5 frames per direction. The ordinary collector concurrently exported 24 weak records (2,006 bytes) from nc-a with zero drops. The common analyzer matched all 24 fixture pairs with zero gaps, drops, ambiguous records or rejections. Per-flow, sender-ordered signed delay differences had ten samples in each direction. Forward sum of absolute variations was 7,909 ns, maximum 1,874 ns. Reverse sum was 2,986 ns, maximum 1,213 ns.

Independent userspace CLOCK_REALTIME readings immediately before send and after both reads enclosed all 48 kernel timestamps. The per-frame full bracket was 16,080–45,186 ns. That full width is the conservative event uncertainty used in replay. It exceeds the observed jitter. This measures software timestamp variation in a shared WSL clock domain. Physical timestamp error, PHC/PTP alignment and fabric jitter remain unmeasured. The core's independent deterministic reordering fixture checks 2, 5, 4 ms delays against +3 and −1 ms differences (sum absolute 4 ms, maximum 3 ms).

| Retained artifact | Lines | Bytes | SHA-256 |
|---|---:|---:|---|
| evidence/live.obs | 48 | 6698 | 8e50f945f4644aa5f11d535665b4931f69b9291f4bdba99e68973d0edc306a90 |
| evidence/brackets.txt | 48 | 4876 | a91b061801168b909a6405641b23b0c2767150d9b09df340212b5c833d9a1fcb |
| evidence/replay.txt | 27 | 2638 | 41d66812e1283c3b0b3aea803965415add33e340223e08ec22f6c6e2cb09140c |

The measured Linux debug binaries had SHA-256 b403bfadad43360bf4c2941ea0dd0c9872be417216e7272ae1606b8dc94d65cf (fixture) and 5587698848b07258103e3710fabc0cc3c165c3772d9df83b5fe29818423763ea (collector). Linux semantics are documented in [packet(7)](https://man7.org/linux/man-pages/man7/packet.7.html) and [kernel timestamping](https://docs.kernel.org/networking/timestamping.html).

