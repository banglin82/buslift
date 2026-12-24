# Safety & Operational Guidance

MIL-STD-1553 buses are used in aircraft, spacecraft, weapons, and other
safety-critical and mission-critical systems. **Treat every bus as live and
safety-critical unless proven otherwise.** This document states the assumptions
and guardrails `buslift` is built around.

## Passive by default

- The default build is **passive, read-only bus monitoring** (the bus-monitor
  role, §4.4.4). It receives and analyses traffic; it does not transmit.
- The capture trait (`milstd1553_io::BusCapture`) has no transmit method. There
  is no code path from a default build onto the bus.
- Any transmit / bus-controller capability is gated behind the
  **`unstable-hardware`** feature and the explicit `TransmitCapable` trait, and
  is **experimental and lab-only**. Do not enable it outside an isolated test
  bench.

## Lab-only operation for anything non-passive

- Never connect `buslift` to an operational aircraft, spacecraft, weapon, or any
  safety-critical or flight system.
- Non-passive features assume an isolated lab bus with no flight hardware
  attached and no possibility of affecting a real platform.
- The CLI and agent emit a warning whenever a non-passive feature is enabled.

## Timing sensitivity

- 1553 is timing-critical: response windows are 4.0–12.0 µs (§4.3.3.8), the
  no-response time-out is 14.0 µs (§4.3.3.9), and the minimum intermessage gap
  is 4.0 µs (§4.3.3.7).
- Passive monitoring does not perturb bus timing. Any active participation must
  respect these windows exactly; software stacks generally cannot, which is why
  transmit is lab-only and expected to be backed by dedicated hardware.

## Adapter isolation

- Use a bus coupler / monitor tap rated for your bus. A monitor connection must
  present a high impedance and must not load or reflect onto the bus.
- Keep capture hardware electrically isolated from any system under test.
- `buslift` assumes hardware provides validated word boundaries, sync category,
  and timestamps; it does not perform electrical-layer (§4.5) functions.

## Data classification & export control

- 1553 traffic from real platforms is frequently **classified, proprietary, or
  export-controlled (ITAR/EAR)**. Captured data, golden vectors, and logs may
  inherit that classification.
- Do not commit real capture data to this repository. Fixtures here are
  synthetic and derived only from the public standard structure.
- Handle, store, and offload captured data according to your program's data
  classification and export-control obligations.

## Operational safety checklist

- [ ] Confirm the bus is a lab/test bus with no flight or safety hardware.
- [ ] Confirm the tap/coupler is passive and correctly terminated.
- [ ] Confirm `unstable-hardware` is **off** unless you are on an isolated bench.
- [ ] Confirm captured data handling meets classification/export requirements.
- [ ] Confirm timing assumptions for your adapter (hardware timestamps).

## Disclaimer

`buslift` is provided as-is for monitoring and analysis. It is not certified for
use in any safety-critical system and must not be relied upon for flight,
weapons, or life-safety functions.
