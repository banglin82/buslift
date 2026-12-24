//! Computer-Generated Data Packet, Format 1 (TMATS setup record) body
//! (§11.2.7.2, Figure 11-34).
//!
//! Format 1 carries the Telemetry Attributes Transfer Standard (TMATS) setup
//! record describing the recording's hardware, software, and channel
//! configuration. The body is a channel-specific data word followed by the
//! setup record itself, either Chapter 9 ASCII or XML (selected by the CSDW
//! `FRMT` bit). This module decodes the CSDW selectors and, for the ASCII form,
//! exposes the `CODE:VALUE;` attributes and a convenience extractor for the
//! recorder data-source ("R-group") mapping so a file's channels can be named.

use std::collections::BTreeMap;

use crate::bytes::le_u32;
use crate::error::Result;

/// Length of the Format 1 channel-specific data word in bytes (§11.2.7.2a).
pub const CSDW_LEN: usize = 4;

/// One recorder data-source entry recovered from the TMATS "R" group
/// (§11.2.7.2; Chapter 9 attributes `R-x\DSI-n`, `R-x\TK1-n`, `R-x\CDT-n`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChannelDataSource {
    /// Recorder/reproducer index `x` in `R-x\...`.
    pub recorder_index: u32,
    /// Data-source index `n` within the recorder.
    pub source_index: u32,
    /// Data source identifier (`DSI`), e.g. a human-readable channel name.
    pub data_source_id: Option<String>,
    /// Track number (`TK1`), the channel/track this source maps to.
    pub track_number: Option<String>,
    /// Channel data type (`CDT`), e.g. `1553IN`.
    pub channel_data_type: Option<String>,
}

/// A decoded Computer-Generated Data Packet, Format 1 body (§11.2.7.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmatsBody {
    /// `true` if the setup record is XML (CSDW `FRMT` bit 9 = 1); `false` for
    /// Chapter 9 ASCII.
    pub xml: bool,
    /// Setup Record Configuration Change (`SRCC`, CSDW bit 8): the recorder
    /// configuration changed relative to the previous setup record.
    pub config_changed: bool,
    /// RCC 106 version (`RCCVER`, CSDW bits 7-0) the data complies with.
    pub rcc_version: u8,
    /// The raw setup record text following the CSDW (lossily decoded as UTF-8).
    pub setup_record: String,
}

impl TmatsBody {
    /// Parse a Computer-Generated Data Packet, Format 1 body (§11.2.7.2) from
    /// the trailer-stripped packet body bytes (CSDW + setup record).
    ///
    /// Bounds-safe: returns [`crate::Irig106Error::Truncated`] if the body is
    /// shorter than the CSDW. The setup record bytes are decoded with
    /// [`String::from_utf8_lossy`] so arbitrary input never fails or panics.
    pub fn parse(body: &[u8]) -> Result<Self> {
        let csdw = le_u32(body, 0, "TMATS CSDW")?;
        let xml = (csdw >> 9) & 0x1 != 0;
        let config_changed = (csdw >> 8) & 0x1 != 0;
        let rcc_version = u8::try_from(csdw & 0xFF).unwrap_or(0);
        // `body.len() >= 4` is guaranteed by the successful CSDW read above.
        let record_bytes = body.get(CSDW_LEN..).unwrap_or(&[]);
        let setup_record = String::from_utf8_lossy(record_bytes).into_owned();

        Ok(TmatsBody {
            xml,
            config_changed,
            rcc_version,
            setup_record,
        })
    }

    /// Iterate the ASCII setup record's `CODE:VALUE` attributes (§11.2.7.2).
    ///
    /// Attributes are separated by `;`; surrounding whitespace is trimmed.
    /// Returns an empty list for an XML setup record or a record with no
    /// recognizable attributes.
    #[must_use]
    pub fn attributes(&self) -> Vec<(&str, &str)> {
        if self.xml {
            return Vec::new();
        }
        self.setup_record
            .split(';')
            .filter_map(|entry| {
                let entry = entry.trim();
                if entry.is_empty() {
                    return None;
                }
                let (code, value) = entry.split_once(':')?;
                Some((code.trim(), value.trim()))
            })
            .collect()
    }

    /// Extract the recorder data-source map from the TMATS "R" group.
    ///
    /// Recognizes `R-x\DSI-n`, `R-x\TK1-n`, and `R-x\CDT-n` attributes and
    /// groups them by `(x, n)`. Entries are returned sorted by recorder index
    /// then source index. Unparseable or non-`R` attributes are ignored.
    #[must_use]
    pub fn channel_data_sources(&self) -> Vec<ChannelDataSource> {
        let mut sources: BTreeMap<(u32, u32), ChannelDataSource> = BTreeMap::new();
        for (code, value) in self.attributes() {
            let Some((group, attr)) = code.split_once('\\') else {
                continue;
            };
            let Some(recorder) = group.strip_prefix("R-") else {
                continue;
            };
            let Ok(recorder_index) = recorder.parse::<u32>() else {
                continue;
            };
            let Some((mnemonic, index)) = attr.rsplit_once('-') else {
                continue;
            };
            let Ok(source_index) = index.parse::<u32>() else {
                continue;
            };
            let entry = sources
                .entry((recorder_index, source_index))
                .or_insert_with(|| ChannelDataSource {
                    recorder_index,
                    source_index,
                    ..ChannelDataSource::default()
                });
            match mnemonic {
                "DSI" => entry.data_source_id = Some(value.to_owned()),
                "TK1" => entry.track_number = Some(value.to_owned()),
                "CDT" => entry.channel_data_type = Some(value.to_owned()),
                _ => {}
            }
        }
        sources.into_values().collect()
    }
}
