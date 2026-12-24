//! Fuzz target for ARINC 429 value decoding (BNR/BCD/discrete/engineering).
//!
//! Asserts the no-panic library contract for the interpreter layer: building
//! `Arinc429Word`s from arbitrary input and running them through the BNR, BCD
//! and discrete decoders—both raw and against representative `ParameterDef`s—
//! must never panic, overflow, or hang, and must never produce a non-finite
//! engineering value (§2.4.5, §2.4.6). Also builds a `ParameterDef` from the
//! input, so arbitrary bit spans and resolutions are exercised. Mirrors the
//! structure of `fuzz_arinc429_word.rs`.

#![no_main]

use arinc_429::Arinc429Word;
use arinc_429::engineering::ParameterDef;
use arinc_429::ssm::WordKind;
use arinc_429::{bcd, bnr, discrete};
use libfuzzer_sys::fuzz_target;

/// A definition derived from the input, if the input describes a valid one.
/// Bit numbers range slightly past 32 to reach the rejection paths too.
fn fuzzed_def(data: &[u8]) -> Option<ParameterDef> {
    let (&[kind, msb, lsb, flags], rest) = data.split_first_chunk()?;
    let kind = match kind % 3 {
        0 => WordKind::Bnr,
        1 => WordKind::Bcd,
        _ => WordKind::Discrete,
    };
    let resolution = rest
        .first_chunk()
        .map(|&bytes| f64::from_le_bytes(bytes))
        .filter(|r| r.is_finite() && *r > 0.0)
        .unwrap_or(1.0);
    let def = ParameterDef::new(kind, msb % 34, lsb % 34, resolution, flags & 1 != 0, None).ok()?;
    Some(if flags & 2 != 0 {
        def.with_accuracy_bit()
    } else {
        def
    })
}

fn decode_with(word: Arinc429Word, def: &ParameterDef) {
    match def.kind {
        WordKind::Bnr => {
            if let Ok(ev) = bnr::decode(word, def) {
                assert!(ev.value.is_finite(), "BNR value must be finite");
            }
            let _ = bnr::decode_value(word, def);
        }
        WordKind::Bcd => {
            if let Ok(ev) = bcd::decode(word, def) {
                assert!(ev.value.is_finite(), "BCD value must be finite");
            }
        }
        WordKind::Discrete => {
            let _ = discrete::extract(word, def.lsb, def.msb);
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }

    // Representative parameter definitions covering each numeric kind.
    let bnr_def = ParameterDef::bnr_from_max(28, 11, 180.0, Some("deg"))
        .expect("static BNR def is valid");
    let bnr_acc = ParameterDef::bnr_with_resolution(28, 12, 1.0, Some("ft"))
        .expect("static BNR def is valid")
        .with_accuracy_bit();
    let bcd_def = ParameterDef::new(WordKind::Bcd, 29, 11, 0.01, true, Some("nmi"))
        .expect("static BCD def is valid");
    let fuzzed = fuzzed_def(data);

    for window in data.windows(4) {
        let bytes = [window[0], window[1], window[2], window[3]];
        let word = Arinc429Word::from_le_bytes(bytes);
        if let Some(def) = &fuzzed {
            decode_with(word, def);
        }

        // BNR: raw decode is infallible; parameterized decode is fallible but
        // must never panic and never yields a non-finite value.
        let raw = bnr::decode_raw(word);
        let _ = raw.signed_field;
        if let Ok(ev) = bnr::decode(word, &bnr_def) {
            assert!(ev.value.is_finite(), "BNR value must be finite");
        }
        if let Ok(v) = bnr::decode_value(word, &bnr_acc) {
            let _ = v.accuracy;
        }

        // BCD: digit decode may legitimately error (blank/invalid digit) but
        // must never panic; any Ok value must be finite.
        if let Ok(b) = bcd::decode_raw(word) {
            assert!(b.value <= 99_999, "5 BCD digits fit in 99_999");
        }
        if let Ok(ev) = bcd::decode(word, &bcd_def) {
            assert!(ev.value.is_finite(), "BCD value must be finite");
        }

        // Discrete: whole-field decode is infallible; a sampling of spans must
        // never panic.
        let _ = discrete::decode_raw(word);
        for lsb in 11u8..=29 {
            for &msb in &[lsb, 29.min(lsb + 3)] {
                let _ = discrete::extract(word, lsb, msb);
            }
        }
    }
});
