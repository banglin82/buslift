//! Static informational commands: capabilities, fixtures, compliance.

use anyhow::{Context, bail};
use milstd1553_io::AdapterCapabilities;
use milstd1553_sim::fixtures;
use milstd1553_validate::Rule;
use serde_json::json;

use crate::{Bus, FixtureKind};

use super::{bus_id, print_json};
use crate::util::parse_words;

pub fn print_capabilities(json_out: bool) {
    // The CLI exposes only passive adapters; report the replay adapter's caps.
    let caps = AdapterCapabilities::passive("file-replay");
    if json_out {
        print_json(&json!({
            "name": caps.name,
            "passive_only": caps.passive_only,
            "hardware_timestamps": caps.hardware_timestamps,
            "buses": caps.buses.iter().map(|b| format!("{b:?}")).collect::<Vec<_>>(),
        }));
    } else {
        println!("adapter: {}", caps.name);
        println!("  passive_only:        {}", caps.passive_only);
        println!("  hardware_timestamps: {}", caps.hardware_timestamps);
        println!("  buses:               {:?}", caps.buses);
    }
}

pub fn generate_fixtures(
    kind: FixtureKind,
    rt: u8,
    sa: u8,
    mode_code: u8,
    data: &str,
    bus: Bus,
) -> anyhow::Result<()> {
    let data_words = if data.trim().is_empty() {
        Vec::new()
    } else {
        parse_words(data)?
    };
    // Validate the 5-bit fields up front so we never hand an out-of-range value
    // to the fixture builders (§4.3.3.5.1.2/.4): RT address, subaddress, and
    // mode code are each 0..=31.
    if rt > 31 {
        bail!("rt address {rt} out of range (0..=31)");
    }
    if matches!(kind, FixtureKind::BcToRt | FixtureKind::RtToBc) && sa > 31 {
        bail!("subaddress {sa} out of range (0..=31)");
    }
    if matches!(kind, FixtureKind::Mode) && mode_code > 31 {
        bail!("mode code {mode_code} out of range (0..=31)");
    }
    let bus = bus_id(bus);
    let words = match kind {
        FixtureKind::BcToRt => fixtures::bc_to_rt(rt, sa, &data_words, bus),
        FixtureKind::RtToBc => fixtures::rt_to_bc(rt, sa, &data_words, bus),
        FixtureKind::Mode => fixtures::mode_without_data(rt, mode_code, bus),
    };
    for w in &words {
        println!(
            "{}",
            serde_json::to_string(w).context("serializing fixture word")?
        );
    }
    Ok(())
}

pub fn compliance_report(json_out: bool) {
    if json_out {
        let rules: Vec<_> = Rule::ALL
            .iter()
            .map(|r| {
                json!({
                    "rule": format!("{r:?}"),
                    "paragraph": r.paragraph(),
                    "summary": r.summary(),
                })
            })
            .collect();
        print_json(&json!({ "standard": "MIL-STD-1553C", "rules": rules }));
    } else {
        println!(
            "MIL-STD-1553C compliance matrix ({} rules)",
            Rule::ALL.len()
        );
        for r in Rule::ALL {
            println!(
                "  {:<28} [{}]  {}",
                format!("{r:?}"),
                r.paragraph(),
                r.summary()
            );
        }
    }
}
