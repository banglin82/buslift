# buslift test data

This directory holds **small fixtures** for the dataset importers in
`milstd1553-sim` (`crate::import`) and the end-to-end replay tests
(`crates/milstd1553-sim/tests/replay.rs`).

## Message-level fixtures vs. encoding compliance

The public MIL-STD-1553 datasets below are **simulator or recorder output that
is already reconstructed at the message level**. Importing them exercises the
`import → normalize → decode → validate → offload` pipeline with realistic
traffic, but it is **not** evidence that the low-level word/parity/electrical
encoding (§4.3.3.4–§4.3.3.5) is correct. That lower-level compliance is owned
by the standards-derived **golden vectors** in `milstd1553-sim::golden`
(see `crates/milstd1553-sim/tests/golden.rs`), which are hand-derived from
MIL-STD-1553C and assert exact 16-bit encodings, odd parity, and wire order.

The IRIG 106 Chapter 10 sample is the exception: it carries the on-the-wire
16-bit words, so the importer decodes them through `milstd1553-codec` and the
test compares the result against the golden vectors (a true word-level
round-trip).

## We do not redistribute the original datasets

To keep the repo light and avoid licensing/redistribution questions, the files
here are **small, hand-authored synthetic samples that conform to each
dataset's published schema** — they are not copies of the original data.
Download the originals from the sources below for real evaluation work.

**Exception:** `ch10/nasa/` ships a real, freely redistributable recording — a
public-domain NASA flight (tail #687) converted to an IRIG 106 Chapter 10
ARINC 429 sample by Data Bus Tools. See [`ch10/nasa/README.md`](ch10/nasa/README.md)
for provenance, license, and `decode-arinc429` usage.

---

## ISOT MIL-STD-1553 Dataset (`isot/sample.csv`)

- **Source URL:** <https://onlineacademiccommunity.uvic.ca/isot/2022/11/27/isot-mil-std-1553-dataset/>
  (University of Victoria, ISOT Lab)
- **License:** ISOT Lab research-use terms; citation required. Not
  redistributed here — obtain directly from UVic and cite the associated
  publication.
- **Provenance:** **test-bench captured** — generated on a 1553 test bench
  (Abaco R15-USB-2M class hardware) driving a *simulated* bus; not a recording
  from an operational platform.
- **Valid for:** intrusion-detection / anomaly-detection evaluation and
  message-level reconstruction tests. The `injected`/`malicious` columns are
  preserved as a `RecordLabel`.
- **Limitations:** simulated traffic, not real avionics; no guarantee of
  electrical/parity fidelity; the schema is broad (`dw0..dw31`, optional
  response/status columns) and the synthetic sample uses only a subset.

### Sample column schema
`timestamp` (seconds), `modeCode` (bool), `channel`, `connType`
(`BC2RT`/`RT2BC`/`RT2RT`/`MODE`), `sa`/`ssa` (sending RT/subaddress),
`da`/`dsa` (receiving RT/subaddress), `wc` (data-word count),
`modeCodeValue`, `txSts`/`rxSts` (16-bit status words, hex), `dw0..dwN`
(data words), `malicious`. Absent fields are `NA`.

---

## Mendeley / BGU "RT Spoofing" Dataset (`bgu/sample.csv`)

- **Source URL / DOI:** <https://doi.org/10.17632/jvgdrmjvs3.3>
  (Ben-Gurion University; Yahalom et al.)
- **License:** **CC BY 4.0** (Creative Commons Attribution 4.0). Originals are
  redistributable with attribution; we still ship only a synthetic sample to
  keep the repo small.
- **Provenance:** **simulated** — bus traffic produced by a 1553 simulator with
  injected RT-spoofing attacks; not a Chapter 10 recording.
- **Valid for:** IDS evaluation and message-level reconstruction. The `label`
  column (`0` benign / `1` attack) is preserved as a `RecordLabel`.
- **Limitations:** simulated traffic; the published set has both
  "non-sequential" and "sequential" forms — the importer targets the
  non-sequential (one message per row) form modeled by the sample.

### Sample column schema
`time` (ms), `mode` (bool), `channel`, `commType`, `tr`
(`transmit`/`receive`), `rt` (addressed RT), `sa` (subaddress), `wc`,
`status` (16-bit status word, hex), `dw0..dwN`, `label`.

---

## IRIG 106 Chapter 10 MIL-STD-1553 packet (`ch10/sample.c10`)

- **Source / format:** <http://irig106.org/wiki/ch10_handbook:mil-std-1553_data>
  (RCC IRIG 106, Chapter 10; packet data type `0x19`, Format 1)
- **License:** IRIG 106 is a Range Commanders Council standard describing the
  *recording format*; it is not itself a dataset. This file is **self-generated**
  by buslift and is not subject to third-party dataset terms.
- **Provenance:** **self-generated**, structurally valid Format-1 packet — NOT
  an actual recorded Chapter 10 capture from a flight/range recorder. It is
  produced from the standards-derived golden wire vectors.
- **Valid for:** word-level decode/round-trip testing of the Chapter 10
  importer (intra-packet header parsing, wire-order reconstruction) plus the
  full replay pipeline.
- **Limitations:** not real recorded data; the header checksum field is left
  zero; only the message-data portion (CSDW → per-message intra-packet header →
  1553 words) is modeled, with secondary headers and time packets omitted.

### Regenerating
```
cargo run -p milstd1553-sim --example gen_ch10_sample
```

---

## IRIG 106 Chapter 10 recording (`ch10/sample.ch10`)

- **Source / format:** RCC IRIG 106, Chapter 10 (recording format) and
  Chapter 11 (packet format). Built with the `irig106` crate's `Ch10Writer`
  (`PacketWriter` under the hood), so it exercises the full framing: 24-byte
  primary headers with computed header checksums (§11.2.1.1), optional secondary
  headers carrying IEEE-1588 absolute time (§11.2.1.2), 16-bit data checksums in
  the trailer (§11.2.1.1j), and 1553 Format-1 bodies (§11.2.4.2).
- **License:** IRIG 106 is a Range Commanders Council standard describing the
  *recording format*; it is not itself a dataset. This file is **self-generated**
  by buslift and is not subject to third-party dataset terms.
- **Provenance:** **self-generated**, structurally valid multi-packet recording
  — NOT an actual recorded Chapter 10 capture from a flight/range recorder. The
  1553 wire words come from the standards-derived golden vectors.
- **Contents:** a TMATS setup record first (§10.6.2), then a time packet
  (§11.2.1.2), then four 1553 Format-1 data packets across two recorder channels
  (`0x0210` bus A, `0x0220` bus B): a BC-to-RT transfer (§4.3.3.6.1), an RT-to-RT
  transfer (§4.3.3.6.3), an RT-to-BC transfer (§4.3.3.6.2), and a message flagged
  in error via the block-status Message Error bit (§11.2.4.2c2, Figure 11-20).
- **Valid for:** end-to-end testing of the `irig106` reader (`Ch10File` scan,
  sequence continuity, absolute-time correlation), the `Ch10ReplayAdapter`, and
  the `buslift ch10-info` / `replay-ch10` commands. This is the authoritative
  Chapter 10 fixture; the legacy single-packet `sample.c10` above is retained
  only for the older `milstd1553-sim` importer tests.
- **Limitations:** not real recorded data; intra-message word timing is not
  modeled (the recording carries one intra-packet time stamp per message, not
  per word), so replayed response-time validation is advisory.

### Regenerating
```
cargo run -p milstd1553-sim --example gen_ch10_recording
```

---

## IRIG 106 Chapter 10 ARINC 429 recording (`ch10/arinc429_sample.ch10`)

- **Source / format:** RCC IRIG 106, Chapter 10 (recording format) and
  Chapter 11 ARINC 429 Format 0 (packet data type `0x38`, §11.2.8). Built with
  the `irig106` crate's `Ch10Writer` + `PacketWriter`, exercising the full
  framing plus the ARINC 429 body layout: a channel-specific data word message
  count (§11.2.8.1) and per-message 4-byte intra-packet headers (gap time, bus
  speed, parity/format error, bus number) followed by the raw 32-bit ARINC 429
  word (§11.2.8.2, Table 11-32).
- **License:** IRIG 106 is a Range Commanders Council standard describing the
  *recording format*; it is not itself a dataset. This file is **self-generated**
  by buslift and is not subject to third-party dataset terms.
- **Provenance:** **self-generated**, structurally valid recording — NOT an
  actual recorded Chapter 10 capture. ARINC 429 words carry known conventional
  labels (octal) with correct odd parity; the rest of each word is zero.
- **Contents:** a TMATS setup record (§10.6.2), a time packet (§11.2.1.2), then
  two ARINC 429 packets — channel `0x0310` (high-speed bus 0, three messages,
  labels `0o203`/`0o204`) and channel `0x0320` (low-speed bus 1, two messages,
  labels `0o310`/`0o107`, one flagging a format error).
- **Valid for:** end-to-end testing of the `irig106` ARINC 429 (`0x38`) body
  parser and the `buslift ch10-info` ARINC 429 statistics (packet/word counts,
  unique labels per channel).
- **Limitations:** not real recorded data; word payloads are zero apart from the
  label and parity bits, so it validates framing/labels, not engineering values.

### Regenerating
```
cargo run -p irig106 --example gen_arinc429_sample
```

---

## CSV parser limitations

The importers use a minimal comma-split reader (no quoted-field or escape
support), which is sufficient for these numeric/boolean datasets. Blank lines
and `#` comment lines are ignored; `NA`/`N/A`/`NULL` mean "field absent".
Integer columns accept decimal or `0x`-prefixed hex.
