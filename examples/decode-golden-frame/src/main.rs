//! Decode and validate a single known command word (a "golden frame").
//!
//! Run with: `cargo run -p example-decode-golden-frame`

use milstd1553_codec::{decode_command, odd_parity_bit};
use milstd1553_validate::validate_command_word;

fn main() {
    // BC-to-RT command: RT 3, receive, subaddress 2, word count 2 (0x1842).
    let raw: u16 = 0x1842;

    let cmd = match decode_command(raw) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("failed to decode 0x{raw:04X}: {e}");
            std::process::exit(1);
        }
    };

    println!("command word 0x{raw:04X}");
    println!("  rt_address: {}", cmd.rt_address.value());
    println!("  direction:  {:?}", cmd.tr);
    println!("  subaddress: {}", cmd.subaddress.value());
    println!(
        "  word_count: {}",
        cmd.word_count().map_or(0, milstd1553_core::WordCount::get)
    );
    println!("  parity_bit: {}", u8::from(odd_parity_bit(raw)));

    let report = validate_command_word(&cmd);
    println!("  valid:      {}", report.is_valid());
    for f in report.errors.iter().chain(report.warnings.iter()) {
        println!("    finding {:?} [{}]", f.rule, f.rule.paragraph());
    }
}
