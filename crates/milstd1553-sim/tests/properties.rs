//! Property-based tests (feature `proptest`).

#![cfg(feature = "proptest")]

use milstd1553_codec::{decode_command, raw_parity_ok};
use milstd1553_sim::generators::{arb_arbitrary_raw, arb_command_word, command_roundtrips};
use proptest::prelude::*;

proptest! {
    /// Every valid command word round-trips through encode/decode (§4.3.3.5.1).
    #[test]
    fn command_word_roundtrips(cmd in arb_command_word()) {
        prop_assert!(command_roundtrips(&cmd));
    }

    /// The decoder never panics on arbitrary 16-bit input (robustness).
    #[test]
    fn decode_never_panics(raw in arb_arbitrary_raw()) {
        let _ = decode_command(raw.value);
        // Parity check is total over all inputs.
        let _ = raw_parity_ok(&raw);
    }
}
