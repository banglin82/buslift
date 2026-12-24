//! Importer for the **Mendeley/BGU "RT Spoofing" MIL-STD-1553 dataset**
//! (Ben-Gurion University; Yahalom et al.).
//!
//! Source: <https://doi.org/10.17632/jvgdrmjvs3.3> — License: CC BY 4.0.
//!
//! Provenance: *simulated* bus traffic with injected RT-spoofing attacks (not
//! a real Chapter 10 recording); see `testdata/README.md`. Message-level, so
//! this importer feeds the normalize → validate → offload path and is **not**
//! a check of word/parity encoding.
//!
//! ## Column schema (non-sequential form)
//! Header names matched case-insensitively:
//! `time, error, mode, channel, commType, tr, rt, sa, wc, status,
//! dw0..dwN, label`. `time` is in milliseconds; `tr` is the T/R bit
//! (`transmit`/`receive` or `1`/`0`); `rt`/`sa` are the addressed RT and
//! subaddress; `status` is the responding RT's 16-bit status word; `label`
//! is the attack ground truth (`0` benign / `1` attack).

use super::csv::CsvTable;
use super::{ConnType, ImportError, ImportedMessage, RawFields, RecordLabel, build_message};
use milstd1553_core::BusId;

/// Parse the text of a BGU/Mendeley RT-spoofing CSV into imported messages.
pub fn parse_bgu_csv(text: &str) -> Result<Vec<ImportedMessage>, ImportError> {
    let table = CsvTable::parse(text);
    let mut out = Vec::with_capacity(table.row_count());
    for idx in 0..table.row_count() {
        let row_no = idx + 1;
        let row = table.row(idx);

        let millis = row.float(&["time", "timestamp", "timems"], "time", row_no)?;
        let timestamp_ns = millis.map_or(0, |ms| super::seconds_to_nanos(ms / 1000.0));

        let is_mode = row.bool(&["mode", "modecode"]).unwrap_or(false);

        // T/R bit: transmit => RT-to-BC, receive => BC-to-RT, unless an
        // explicit communication type overrides it.
        let transmit = row.str(&["tr", "trbit"]).is_some_and(|t| {
            matches!(
                t.to_ascii_lowercase().as_str(),
                "transmit" | "tx" | "t" | "1"
            )
        });
        let conn_type = row
            .str(&["commtype", "conntype", "type"])
            .and_then(ConnType::parse)
            .or(if transmit {
                Some(ConnType::RtToBc)
            } else {
                Some(ConnType::BcToRt)
            });

        let rt_addr: Option<u8> = row.int(&["rt", "rtaddress", "rtaddr"], "rt", row_no)?;
        let (sa, da) = if transmit {
            (rt_addr, None)
        } else {
            (None, rt_addr)
        };
        let sub: Option<u8> = row.int(&["sa", "subaddress", "sub"], "sa", row_no)?;
        let (ssa, dsa) = if transmit { (sub, None) } else { (None, sub) };

        let status: Option<u16> = row.int(&["status", "statusword", "sts"], "status", row_no)?;

        let label = match row.int::<u8>(&["label", "attack", "malicious"], "label", row_no)? {
            Some(0) => RecordLabel::Benign,
            Some(_) => RecordLabel::Malicious,
            None => RecordLabel::Unknown,
        };

        let fields = RawFields {
            timestamp_ns,
            bus: row
                .str(&["channel", "bus", "channelid"])
                .map_or(BusId::Unknown, super::bus_from_channel),
            conn_type,
            is_mode,
            mode_code_value: row.int(&["modecodevalue", "mc"], "modeCode", row_no)?,
            sa,
            ssa,
            da,
            dsa,
            word_count: row.int(&["wc", "wordcount"], "wc", row_no)?,
            tx_status: status,
            rx_status: status,
            data: row.data_words(row_no)?,
            label,
        };

        out.push(build_message(&fields, row_no)?);
    }
    Ok(out)
}
