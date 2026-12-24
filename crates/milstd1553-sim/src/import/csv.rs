//! Minimal, dependency-free CSV reader for the dataset importers.
//!
//! The public 1553 datasets are plain numeric/boolean CSV with no quoted
//! fields or embedded commas, so a full RFC-4180 parser is unnecessary. This
//! reader splits on commas, trims whitespace, skips blank and `#`-comment
//! lines, and indexes columns by (case-insensitive) header name with alias
//! support. Quoted fields and escapes are intentionally **not** supported;
//! that limitation is documented in `testdata/README.md`.

use super::ImportError;

/// A parsed CSV table: a header plus data rows, addressable by column name.
#[derive(Debug)]
pub(crate) struct CsvTable {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl CsvTable {
    /// Parse CSV text into a table. The first non-blank, non-comment line is
    /// the header.
    pub(crate) fn parse(text: &str) -> Self {
        let mut lines = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'));

        let headers = lines.next().map_or_else(Vec::new, |h| {
            split_fields(h.trim_start_matches('\u{feff}'))
                .into_iter()
                .map(|f| f.to_ascii_lowercase())
                .collect()
        });
        let rows = lines.map(split_fields).collect();
        Self { headers, rows }
    }

    /// Number of data rows (excluding the header).
    pub(crate) fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Column index for the first matching alias (case-insensitive).
    fn index_of(&self, aliases: &[&str]) -> Option<usize> {
        self.headers
            .iter()
            .position(|h| aliases.iter().any(|a| h == &a.to_ascii_lowercase()))
    }

    /// A typed accessor over a single data row.
    pub(crate) fn row(&self, idx: usize) -> Row<'_> {
        Row {
            table: self,
            cells: &self.rows[idx],
        }
    }
}

/// A borrowed view of one data row with alias-based, type-aware getters.
#[derive(Debug)]
pub(crate) struct Row<'a> {
    table: &'a CsvTable,
    cells: &'a [String],
}

impl Row<'_> {
    fn raw(&self, aliases: &[&str]) -> Option<&str> {
        let cell = self
            .table
            .index_of(aliases)
            .and_then(|i| self.cells.get(i))
            .map(String::as_str)?;
        let t = cell.trim();
        if t.is_empty() || is_na(t) {
            None
        } else {
            Some(t)
        }
    }

    /// A present, non-empty, non-NA string value.
    pub(crate) fn str(&self, aliases: &[&str]) -> Option<&str> {
        self.raw(aliases)
    }

    /// Parse an integer column (decimal, or hex with a `0x` prefix).
    pub(crate) fn int<T: TryFrom<u64>>(
        &self,
        aliases: &[&str],
        column: &'static str,
        row: usize,
    ) -> Result<Option<T>, ImportError> {
        let Some(t) = self.raw(aliases) else {
            return Ok(None);
        };
        let parsed = parse_u64(t).ok_or_else(|| ImportError::BadField {
            row,
            column,
            value: t.to_string(),
        })?;
        let val = T::try_from(parsed).map_err(|_| ImportError::BadField {
            row,
            column,
            value: t.to_string(),
        })?;
        Ok(Some(val))
    }

    /// Parse a floating-point column (e.g. a timestamp in seconds).
    pub(crate) fn float(
        &self,
        aliases: &[&str],
        column: &'static str,
        row: usize,
    ) -> Result<Option<f64>, ImportError> {
        let Some(t) = self.raw(aliases) else {
            return Ok(None);
        };
        let val = t.parse::<f64>().map_err(|_| ImportError::BadField {
            row,
            column,
            value: t.to_string(),
        })?;
        Ok(Some(val))
    }

    /// Parse a boolean column (`true`/`false`/`1`/`0`, case-insensitive).
    pub(crate) fn bool(&self, aliases: &[&str]) -> Option<bool> {
        match self.raw(aliases)?.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "t" => Some(true),
            "false" | "0" | "no" | "f" => Some(false),
            _ => None,
        }
    }

    /// Collect consecutive `dw0,dw1,…` data-word columns into `u16` values,
    /// stopping at the first absent/NA entry.
    pub(crate) fn data_words(&self, row: usize) -> Result<Vec<u16>, ImportError> {
        let mut out = Vec::new();
        for i in 0..=31u8 {
            let dwi = format!("dw{i}");
            let Some(t) = self.raw(&[dwi.as_str()]) else {
                break;
            };
            let parsed = parse_u64(t).ok_or_else(|| ImportError::BadField {
                row,
                column: "dwN",
                value: t.to_string(),
            })?;
            let val = u16::try_from(parsed).map_err(|_| ImportError::BadField {
                row,
                column: "dwN",
                value: t.to_string(),
            })?;
            out.push(val);
        }
        Ok(out)
    }
}

fn split_fields(line: &str) -> Vec<String> {
    line.split(',').map(|f| f.trim().to_string()).collect()
}

fn is_na(s: &str) -> bool {
    matches!(
        s.to_ascii_uppercase().as_str(),
        "NA" | "N/A" | "NAN" | "NULL"
    )
}

fn parse_u64(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        s.parse::<u64>().ok()
    }
}
