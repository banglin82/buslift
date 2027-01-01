//! Command handlers. All operations are passive (decode/validate/replay).

mod arinc429;
mod capture;
mod decode;
mod info;

pub use capture::{capture, offload_test, replay_ch10, replay_file};
pub use decode::{decode_message, decode_word, validate_message, validate_word};
pub use info::{compliance_report, generate_fixtures, print_capabilities};

#[cfg(all(feature = "arinc429", feature = "arrow"))]
pub(crate) use arinc429::Arinc429Sample;
#[cfg(all(feature = "arinc429", feature = "arrow"))]
pub use arinc429::ColumnarFormat;
pub use arinc429::ch10_info;
#[cfg(feature = "arinc429")]
pub use arinc429::decode_arinc429;
#[cfg(feature = "arinc429")]
pub use decode::decode_arinc429_word;

use milstd1553_core::BusId;
use milstd1553_validate::ValidationReport;
use serde_json::json;

use crate::Bus;

fn bus_id(bus: Bus) -> BusId {
    match bus {
        Bus::A => BusId::A,
        Bus::B => BusId::B,
    }
}

fn print_json(value: &serde_json::Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).unwrap_or_default()
    );
}

fn report_to_json(report: &ValidationReport) -> serde_json::Value {
    let view = milstd1553_offload::ValidationView::from_report(report);
    json!(view)
}

fn print_report_human(report: &ValidationReport) {
    if report.is_valid() && report.warnings.is_empty() {
        println!("  valid: yes (no findings)");
        return;
    }
    println!("  valid: {}", report.is_valid());
    for f in &report.errors {
        println!(
            "  ERROR   {:?}  [{}] {}",
            f.rule,
            f.rule.paragraph(),
            f.rule.summary()
        );
    }
    for f in &report.warnings {
        println!(
            "  WARNING {:?}  [{}] {}",
            f.rule,
            f.rule.paragraph(),
            f.rule.summary()
        );
    }
}

/// Optional aircraft / flight identifiers stamped on every offloaded event.
#[derive(Debug, Clone, Copy, Default)]
pub struct EventTags<'a> {
    pub aircraft: Option<&'a str>,
    pub flight: Option<&'a str>,
}
