//! Word and message decode/validate commands.

use anyhow::{Context, bail};
use milstd1553_bm::{BmEvent, BusMonitor};
use milstd1553_codec::{decode_command, decode_data, decode_status, odd_parity_bit};
use milstd1553_core::{BusId, RawWord, SyncType, Timestamp, TimestampedWord, TransmitReceive};
use milstd1553_offload::NormalizedEvent;
use milstd1553_validate::{validate_command_word, validate_status_word};
use serde_json::json;

#[cfg(feature = "arinc429")]
use arinc_429::{Arinc429Word, Label};

use crate::WordKind;
#[cfg(feature = "arinc429")]
use crate::util::parse_arinc429_word;
use crate::util::{parse_word, parse_words};

use super::{print_json, print_report_human, report_to_json};

pub fn decode_word(word: &str, kind: WordKind, json_out: bool) -> anyhow::Result<()> {
    let value = parse_word(word)?;
    match kind {
        WordKind::Command => {
            let cmd = decode_command(value).context("not a valid command word")?;
            if json_out {
                print_json(&json!({
                    "kind": "command",
                    "raw": format!("0x{value:04X}"),
                    "fields": cmd,
                    "is_mode_command": cmd.is_mode_command(),
                    "is_broadcast": cmd.is_broadcast(),
                    "word_count": cmd.word_count().map(milstd1553_core::WordCount::get),
                    "mode_code": cmd.mode_code().map(milstd1553_core::ModeCode::value),
                    "parity_bit": odd_parity_bit(value),
                }));
            } else {
                println!("command word 0x{value:04X}");
                println!("  rt_address: {}", cmd.rt_address.value());
                println!("  direction:  {:?}", cmd.tr);
                println!("  subaddress: {}", cmd.subaddress.value());
                match cmd.word_count() {
                    Some(wc) => println!("  word_count: {}", wc.get()),
                    None => println!(
                        "  mode_code:  {}",
                        cmd.mode_code().map_or(-1, |m| i32::from(m.value()))
                    ),
                }
                println!("  broadcast:  {}", cmd.is_broadcast());
                println!("  parity_bit: {}", u8::from(odd_parity_bit(value)));
            }
        }
        WordKind::Status => {
            let status = decode_status(value).context("not a valid status word")?;
            if json_out {
                print_json(&json!({
                    "kind": "status",
                    "raw": format!("0x{value:04X}"),
                    "fields": status,
                    "parity_bit": odd_parity_bit(value),
                }));
            } else {
                println!("status word 0x{value:04X}");
                println!("  rt_address:     {}", status.rt_address.value());
                println!("  message_error:  {}", status.message_error);
                println!("  service_request:{}", status.service_request);
                println!("  busy:           {}", status.busy);
                println!("  terminal_flag:  {}", status.terminal_flag);
                println!("  parity_bit:     {}", u8::from(odd_parity_bit(value)));
            }
        }
        WordKind::Data => {
            let data = decode_data(value);
            if json_out {
                print_json(&json!({
                    "kind": "data",
                    "raw": format!("0x{value:04X}"),
                    "value": data.value(),
                    "parity_bit": odd_parity_bit(value),
                }));
            } else {
                println!("data word 0x{value:04X}");
                println!("  value:      {} (0x{value:04X})", data.value());
                println!("  parity_bit: {}", u8::from(odd_parity_bit(value)));
            }
        }
    }
    Ok(())
}

/// Decode a single raw 32-bit ARINC 429 word (§2.1.4): label (octal), SDI, SSM,
/// sign bit, 19-bit data field, and the transmitted parity bit plus whether the
/// word has valid odd parity (§2.4.6).
#[cfg(feature = "arinc429")]
pub fn decode_arinc429_word(word: &str, json_out: bool) -> anyhow::Result<()> {
    let value = parse_arinc429_word(word)?;
    let w = Arinc429Word::from_u32(value);
    let label = Label::from(w.label());
    if json_out {
        print_json(&json!({
            "kind": "arinc429",
            "raw": format!("0x{value:08X}"),
            "label_octal": label.to_string(),
            "label": w.label(),
            "sdi": w.sdi(),
            "ssm_bits": w.ssm_bits(),
            "sign_bit": w.sign_bit(),
            "data_field": w.data_field(),
            "parity_bit": w.parity_bit(),
            "parity_valid": w.check_parity(),
        }));
    } else {
        println!("arinc429 word 0x{value:08X}");
        println!("  label (octal): {label}");
        println!("  sdi:           {}", w.sdi());
        println!("  ssm_bits:      {:#04b}", w.ssm_bits());
        println!("  sign_bit:      {}", w.sign_bit());
        println!(
            "  data_field:    {} (0x{:05X})",
            w.data_field(),
            w.data_field()
        );
        println!("  parity_bit:    {}", u8::from(w.parity_bit()));
        println!("  parity_valid:  {}", w.check_parity());
    }
    Ok(())
}

pub fn validate_word(word: &str, kind: WordKind, json_out: bool) -> anyhow::Result<()> {
    let value = parse_word(word)?;
    let report = match kind {
        WordKind::Command => {
            let cmd = decode_command(value).context("not a valid command word")?;
            validate_command_word(&cmd)
        }
        WordKind::Status => {
            let status = decode_status(value).context("not a valid status word")?;
            validate_status_word(&status)
        }
        WordKind::Data => bail!("data words have no field-level validation rules; use decode-word"),
    };
    if json_out {
        print_json(
            &json!({ "raw": format!("0x{value:04X}"), "validation": report_to_json(&report) }),
        );
    } else {
        println!("validate {word} (0x{value:04X})");
        print_report_human(&report);
    }
    Ok(())
}

/// Assign sync categories to a bare word list using the leading command word's
/// transfer format (§4.3.3.6). Covers BC-to-RT, RT-to-BC, and mode commands;
/// for richer captures use `replay-file` with explicit syncs.
fn build_stream(words: &[u16]) -> anyhow::Result<Vec<TimestampedWord>> {
    let cmd = decode_command(words[0]).context("first word is not a valid command word")?;
    let rest = words.len() - 1;
    let mut syncs = vec![SyncType::CommandStatus];
    if cmd.is_mode_command() {
        // Receive mode-with-data is the only mode form where a data word
        // precedes the status word on the wire: command, data, status
        // (§4.3.3.6.6). All other mode forms are command, status[, data]
        // (§4.3.3.6.4/.5).
        let receive_with_data = cmd.tr == TransmitReceive::Receive
            && cmd
                .mode_code()
                .is_some_and(milstd1553_core::ModeCode::requires_data_word);
        for i in 0..rest {
            let sync = if receive_with_data {
                // The trailing word is the status; everything before is data.
                if i + 1 == rest {
                    SyncType::CommandStatus
                } else {
                    SyncType::Data
                }
            } else if i == 0 {
                SyncType::CommandStatus
            } else {
                SyncType::Data
            };
            syncs.push(sync);
        }
    } else if cmd.tr == TransmitReceive::Receive {
        let count = cmd.word_count().map_or(0, |w| w.get() as usize);
        for _ in 0..count.min(rest) {
            syncs.push(SyncType::Data);
        }
        while syncs.len() < words.len() {
            syncs.push(SyncType::CommandStatus);
        }
    } else {
        if rest >= 1 {
            syncs.push(SyncType::CommandStatus);
        }
        while syncs.len() < words.len() {
            syncs.push(SyncType::Data);
        }
    }

    let mut stream = Vec::with_capacity(words.len());
    let mut t = 0u64;
    for (value, sync) in words.iter().zip(syncs) {
        let raw = RawWord::new(sync, *value, odd_parity_bit(*value));
        stream.push(TimestampedWord::new(
            raw,
            Timestamp::from_nanos(t),
            BusId::A,
        ));
        t += 26_000; // one word-time (20 us) + nominal 6 us spacing
    }
    Ok(stream)
}

fn reconstruct(words: &[u16]) -> anyhow::Result<Vec<BmEvent>> {
    let stream = build_stream(words)?;
    let mut bm = BusMonitor::new();
    let mut events = Vec::new();
    for w in stream {
        events.extend(bm.push(w));
    }
    Ok(events)
}

pub fn decode_message(words: &str, json_out: bool) -> anyhow::Result<()> {
    let words = parse_words(words)?;
    let events = reconstruct(&words)?;
    for ev in &events {
        if let BmEvent::MessageObserved {
            message,
            validation,
        } = ev
        {
            let normalized = NormalizedEvent::from_message("buslift-cli", message, validation);
            if json_out {
                print_json(&json!(normalized));
            } else {
                println!("message: {}", normalized.message_type);
                println!("  rt_address: {}", normalized.rt_address);
                println!("  subaddress: {:?}", normalized.subaddress);
                println!("  direction:  {}", normalized.direction);
                println!("  word_count: {:?}", normalized.word_count);
                println!("  raw_words:  {}", normalized.raw_words.join(" "));
                print_report_human(validation);
            }
            return Ok(());
        }
    }
    bail!("no complete message could be reconstructed from the provided words")
}

pub fn validate_message(words: &str, json_out: bool) -> anyhow::Result<()> {
    let words = parse_words(words)?;
    let cmd = decode_command(words[0]).context("first word is not a valid command word")?;
    // Reconstruct to obtain the assembled message, then validate it.
    let events = reconstruct(&words)?;
    let report = events
        .iter()
        .find_map(|e| match e {
            BmEvent::MessageObserved { validation, .. } => Some(validation.clone()),
            _ => None,
        })
        .unwrap_or_else(|| validate_command_word(&cmd));
    if json_out {
        print_json(&report_to_json(&report));
    } else {
        println!("validate message ({} words)", words.len());
        print_report_human(&report);
    }
    Ok(())
}
