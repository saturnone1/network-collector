# Bounded collector replay

Run from the repository root on Linux.

```sh
cargo test --locked --workspace
cargo run --locked -p collector-core --bin collector-replay -- 1 2 10000000 0 < observations.txt
```

Arguments select observation points A and B, maximum one-way delay in nanoseconds, and the maximum sum of the two timestamp uncertainties in nanoseconds. Forward travels from A to B. Reverse travels from B to A. The program emits one line per accepted pair and counts for the closed input interval. Each directional summary gives the count, sum and maximum of the absolute successive delay differences. A dash means no value was available.

## Adapter contract

Write one `collector_core::Observation` per line with Rust's `Display`. Version 1 uses these whitespace-separated fields in order.

```text
version point epoch sequence direction frame_len capture_len ether_type flow packet packet_epoch quality timestamp_ns kind clock clock_epoch uncertainty_ns sample_every drops
```

Integers are decimal. Optional integers use a dash for unknown. Direction is `Forward` or `Reverse`, quality is `Exact` or `Weak`, and kind is `Software`, `Hardware` or `Synthetic`. Frame lengths are bytes. Source sequence identifies an observation at one point and epoch. Packet identity is scoped to a directional flow and packet epoch shared by both observers. Adapters must supply a unique identity before marking a packet exact. Opaque frames can always carry observed and captured lengths, optional EtherType, capture time and weak quality. The record format stores no frame bytes.

Each invocation accepts at most 65,536 observations and 512 bytes per line including the terminator. Supply one complete interval with one stream epoch per point, and start a new interval on source sequence wrap or restart. Replays of identical source records count once. Conflicting uses of a source identity fail the batch. Multiple observations at the same point of one packet identity make that entire group ambiguous. Packet identities must remain unique across the entire submitted interval, even if only one copy appears at each endpoint.

The input must include all records from each source over the chosen interval. A sequence gap, nonzero cumulative source drops, or sampling other than every frame conservatively suppresses all delay results for the batch. Leading and trailing omissions need independent source counters to detect. An unmatched record describes a missing counterpart. Inferring path loss requires additional evidence.

Measurement requires the same timestamp kind, known bounded uncertainty, shared clock domain and clock epoch, nonnegative delay inside the configured window, and consistent observed frame length and EtherType. Signed differences follow sender capture sequence within each directional flow and packet epoch. An unmatched, ambiguous or rejected sender observation breaks the series. Magnitudes summarize only available differences. Clock and packet identity assertions originate at the adapter. Same-host software timestamps measure the interval between capture events. Timestamp resolution alone cannot establish physical accuracy.
