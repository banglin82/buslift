//! Small parsing helpers shared by the commands.

use anyhow::{Context, bail};

/// Parse a 16-bit word from `0x`-prefixed hex or decimal.
pub fn parse_word(s: &str) -> anyhow::Result<u16> {
    let s = s.trim();
    let value = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u16::from_str_radix(hex, 16).with_context(|| format!("invalid hex word `{s}`"))?
    } else {
        s.parse::<u16>()
            .with_context(|| format!("invalid decimal word `{s}`"))?
    };
    Ok(value)
}

/// Parse a 32-bit ARINC 429 word from hex (8 hex digits, optional `0x`/`0X`
/// prefix). The value is the raw 32-bit word with on-wire bit 1 as the LSB
/// (§2.1.4), matching [`arinc_429::Arinc429Word::from_u32`].
#[cfg(feature = "arinc429")]
pub fn parse_arinc429_word(s: &str) -> anyhow::Result<u32> {
    let s = s.trim();
    let hex = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u32::from_str_radix(hex, 16).with_context(|| format!("invalid 32-bit hex word `{s}`"))
}

/// Parse a whitespace-separated list of 16-bit words.
pub fn parse_words(s: &str) -> anyhow::Result<Vec<u16>> {
    let words: Vec<u16> = s
        .split_whitespace()
        .map(parse_word)
        .collect::<anyhow::Result<_>>()?;
    if words.is_empty() {
        bail!("no words provided");
    }
    Ok(words)
}
