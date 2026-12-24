//! Importer for the **ISOT MIL-STD-1553 Dataset** (University of Victoria).
//!
//! Source: <https://onlineacademiccommunity.uvic.ca/isot/2022/11/27/isot-mil-std-1553-dataset/>
//!
//! Provenance: test-bench capture (Abaco R15-USB-2M) of a *simulated* bus;
//! see `testdata/README.md`. The dataset is message-level, so this importer
//! produces [`ImportedMessage`]s for the normalize → validate → offload path
//! and is **not** a check of word/parity encoding.
//!
//! ## Column schema
//! The ISOT "raw" CSV exposes (header names matched case-insensitively):
//! `msgID, timestamp, error, modeCode, channel, connType, sa, ssa, da, dsa,
//! wc, modeCodeValue, txRsp, txSts, rxRsp, rxSts, dw0..dw31, injected,
//! malicious, gap, msgTime`. `timestamp` is in seconds; `sa/da` are the
//! sending/receiving RT addresses; `wc` is the decoded data-word count.

use super::csv::CsvTable;
use super::{
    ConnType, ImportError, ImportedMessage, RawFields, RecordLabel, build_message, seconds_to_nanos,
};
use milstd1553_core::BusId;

/// Parse the text of an ISOT dataset CSV into imported messages.
pub fn parse_isot_csv(text: &str) -> Result<Vec<ImportedMessage>, ImportError> {
    let table = CsvTable::parse(text);
    let mut out = Vec::with_capacity(table.row_count());
    for idx in 0..table.row_count() {
        let row_no = idx + 1;
        let row = table.row(idx);

        let seconds = row.float(&["timestamp", "time"], "timestamp", row_no)?;
        let timestamp_ns = seconds.map_or(0, seconds_to_nanos);

        let is_mode = row.bool(&["modecode"]).unwrap_or(false);
        let conn_type = row
            .str(&["conntype", "type", "communicationtype"])
            .and_then(ConnType::parse);

        let malicious =
            row.bool(&["malicious"]).unwrap_or(false) || row.bool(&["injected"]).unwrap_or(false);
        let label = if row.str(&["malicious"]).is_some() || row.str(&["injected"]).is_some() {
            if malicious {
                RecordLabel::Malicious
            } else {
                RecordLabel::Benign
            }
        } else {
            RecordLabel::Unknown
        };

        let fields = RawFields {
            timestamp_ns,
            bus: row
                .str(&["channel", "bus", "channelid"])
                .map_or(BusId::Unknown, super::bus_from_channel),
            conn_type,
            is_mode,
            mode_code_value: row.int(
                &["modecodevalue", "modecmd", "mc"],
                "modeCodeValue",
                row_no,
            )?,
            sa: row.int(&["sa", "srcrt", "txrt"], "sa", row_no)?,
            ssa: row.int(&["ssa", "srcsa", "txsa"], "ssa", row_no)?,
            da: row.int(&["da", "dstrt", "rxrt"], "da", row_no)?,
            dsa: row.int(&["dsa", "dstsa", "rxsa"], "dsa", row_no)?,
            word_count: row.int(&["wc", "wordcount"], "wc", row_no)?,
            tx_status: row.int(&["txsts", "txstatus"], "txSts", row_no)?,
            rx_status: row.int(&["rxsts", "rxstatus"], "rxSts", row_no)?,
            data: row.data_words(row_no)?,
            label,
        };

        out.push(build_message(&fields, row_no)?);
    }
    Ok(out)
}
