//! `buslift` — admin and debugging CLI for the MIL-STD-1553C toolkit.
//!
//! Every subcommand is passive: it decodes, validates, replays, or generates
//! traffic. Nothing here transmits onto a bus. Each command supports a
//! `--json` flag for machine-readable output in addition to a human-readable
//! default.

mod commands;
mod icd;
mod util;

use clap::{Parser, Subcommand};

/// buslift: MIL-STD-1553C capture/decode/validate/offload CLI.
#[derive(Debug, Parser)]
#[command(name = "buslift", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// The word category to interpret a raw 16-bit value as.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum WordKind {
    /// Command word (§4.3.3.5.1).
    Command,
    /// Status word (§4.3.3.5.3).
    Status,
    /// Data word (§4.3.3.5.2).
    Data,
}

/// Bus channel selector.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum Bus {
    /// Channel A.
    A,
    /// Channel B.
    B,
}

/// Fixture transfer format for `generate-fixtures`.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum FixtureKind {
    /// BC-to-RT (receive) transfer.
    BcToRt,
    /// RT-to-BC (transmit) transfer.
    RtToBc,
    /// Mode command without data.
    Mode,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Decode a single raw 16-bit word.
    DecodeWord {
        /// The 16-bit word, e.g. `0x1842` or `6210`.
        word: String,
        /// How to interpret the word.
        #[arg(long, value_enum)]
        r#as: WordKind,
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Validate a single raw 16-bit word against the standard.
    ValidateWord {
        /// The 16-bit word value.
        word: String,
        /// How to interpret the word.
        #[arg(long, value_enum)]
        r#as: WordKind,
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Reconstruct and decode a message from a sequence of words.
    DecodeMessage {
        /// Space-separated raw words, e.g. `"0x1842 0x1111 0x2800"`.
        words: String,
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Reconstruct a message and report only its validation outcome.
    ValidateMessage {
        /// Space-separated raw words.
        words: String,
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Replay a JSONL capture file through the bus monitor.
    ReplayFile {
        /// Path to a JSONL file of timestamped words.
        path: String,
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Capture from a replay file and offload normalized events.
    Capture {
        /// Path to a JSONL replay file (the only passive source available).
        #[arg(long)]
        replay: String,
        /// Capture source name recorded in events.
        #[arg(long, default_value = "buslift-cli")]
        source: String,
    },
    /// Build a sample event and push it through an offload sink.
    OffloadTest {
        /// Emit the offloaded event as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print the capabilities of an adapter.
    PrintCapabilities {
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Generate a deterministic fixture as JSONL timestamped words.
    GenerateFixtures {
        /// Transfer format to generate.
        #[arg(long, value_enum)]
        kind: FixtureKind,
        /// RT address (0..=31).
        #[arg(long, default_value_t = 3)]
        rt: u8,
        /// Subaddress (0..=31); ignored for mode commands.
        #[arg(long, default_value_t = 1)]
        sa: u8,
        /// Mode code (0..=31) for `--kind mode`.
        #[arg(long, default_value_t = 2)]
        mode_code: u8,
        /// Space-separated data words for data transfers.
        #[arg(long, default_value = "0x1111 0x2222")]
        data: String,
        /// Bus channel.
        #[arg(long, value_enum, default_value_t = Bus::A)]
        bus: Bus,
    },
    /// Summarize an IRIG-106 Chapter 10 (`.ch10`) recording: packet and
    /// channel counts, TMATS/time presence, sequence gaps, and time span.
    Ch10Info {
        /// Path to a `.ch10` recording.
        path: String,
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Replay the 1553 messages of a `.ch10` recording through the bus monitor.
    ReplayCh10 {
        /// Path to a `.ch10` recording.
        path: String,
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Decode a single raw 32-bit ARINC 429 word (label, SDI, SSM, sign, data
    /// field, parity).
    #[cfg(feature = "arinc429")]
    DecodeArinc429Word {
        /// The 32-bit word as 8 hex digits, e.g. `0x250000A8` (optional `0x`).
        word: String,
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Decode the ARINC 429 (`0x38`) words of a `.ch10` recording into
    /// engineering values using one or more databustools "simple" ICD CSV
    /// files. Prints a per-label summary, or a time series with `--csv`.
    #[cfg(feature = "arinc429")]
    DecodeArinc429 {
        /// Path to a `.ch10` recording.
        path: String,
        /// ICD CSV file (databustools "simple" format). Repeatable; first
        /// definition wins on duplicate labels.
        #[arg(long = "icd", required = true)]
        icd: Vec<String>,
        /// Emit a per-word time series as CSV (`t_s,label,param,value,unit`).
        #[arg(long, conflicts_with = "json")]
        csv: bool,
        /// Emit a JSON per-label summary instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
    /// Print the standard traceability / compliance matrix.
    ComplianceReport {
        /// Emit JSON instead of human-readable text.
        #[arg(long)]
        json: bool,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::DecodeWord { word, r#as, json } => commands::decode_word(&word, r#as, json),
        Command::ValidateWord { word, r#as, json } => commands::validate_word(&word, r#as, json),
        Command::DecodeMessage { words, json } => commands::decode_message(&words, json),
        Command::ValidateMessage { words, json } => commands::validate_message(&words, json),
        Command::ReplayFile { path, json } => commands::replay_file(&path, json),
        Command::Capture { replay, source } => commands::capture(&replay, &source),
        Command::OffloadTest { json } => commands::offload_test(json),
        Command::PrintCapabilities { json } => commands::print_capabilities(json),
        Command::GenerateFixtures {
            kind,
            rt,
            sa,
            mode_code,
            data,
            bus,
        } => commands::generate_fixtures(kind, rt, sa, mode_code, &data, bus),
        Command::Ch10Info { path, json } => commands::ch10_info(&path, json),
        Command::ReplayCh10 { path, json } => commands::replay_ch10(&path, json),
        #[cfg(feature = "arinc429")]
        Command::DecodeArinc429Word { word, json } => commands::decode_arinc429_word(&word, json),
        #[cfg(feature = "arinc429")]
        Command::DecodeArinc429 {
            path,
            icd,
            csv,
            json,
        } => commands::decode_arinc429(&path, &icd, csv, json),
        Command::ComplianceReport { json } => commands::compliance_report(json),
    }
}
