//! Structured validation findings with MIL-STD-1553C traceability.
//!
//! Validators never return free-form strings (per the project requirements):
//! every finding carries a machine-readable [`Rule`] that names the standard
//! paragraph it enforces, plus a [`Severity`].

/// Severity of a validation finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Severity {
    /// A hard violation that makes the word/message non-conformant.
    Error,
    /// A non-fatal deviation worth surfacing (e.g. optional bit misuse).
    Warning,
}

/// A specific validation rule, each mapped to a standard paragraph.
///
/// `Rule::paragraph` returns the MIL-STD-1553C clause the rule enforces,
/// giving every finding direct traceability back to the standard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum Rule {
    /// Word parity must be odd (§4.4.1.1d, §4.3.3.5.1.6).
    OddParity,
    /// Command/status words must carry the command/status sync (§4.4.1.1a).
    SyncCategory,
    /// Instrumentation bit must be logic zero in a status word (§4.3.3.5.3.4).
    InstrumentationBitZero,
    /// Reserved status bits 12..=14 must be logic zero (§4.3.3.5.3.6).
    ReservedStatusBitsZero,
    /// A reserved/undefined mode code was used (§4.3.3.5.1.7.10/.17).
    ReservedModeCode,
    /// Mode code T/R bit disagrees with TABLE I (§4.3.3.5.1.7).
    ModeCodeDirection,
    /// Broadcast applied to a mode code that disallows it (TABLE I).
    BroadcastNotAllowedForMode,
    /// A broadcast RT-to-BC transmit transfer is illegal (§4.3.3.6.7).
    IllegalBroadcastTransmit,
    /// Data word count does not match the command word (§4.3.3.6, §4.4.3.6).
    WordCountMismatch,
    /// Message format expectations for the declared type (§4.3.3.6).
    MessageFormat,
    /// Broadcast transfers suppress the status word (§4.3.3.6.7.1).
    BroadcastStatusSuppressed,
    /// RT response time outside 4.0..=12.0 µs (§4.3.3.8).
    ResponseTimeWindow,
    /// Intermessage gap below the 4.0 µs minimum (§4.3.3.7).
    IntermessageGap,
    /// No response within the 14.0 µs no-response time-out (§4.3.3.9).
    ResponseTimeout,
    /// Status word RT address differs from the commanded RT (§4.3.3.5.3.2).
    StatusAddressMismatch,
}

impl Rule {
    /// Every rule, for building compliance/traceability reports.
    pub const ALL: &'static [Rule] = &[
        Rule::OddParity,
        Rule::SyncCategory,
        Rule::InstrumentationBitZero,
        Rule::ReservedStatusBitsZero,
        Rule::ReservedModeCode,
        Rule::ModeCodeDirection,
        Rule::BroadcastNotAllowedForMode,
        Rule::IllegalBroadcastTransmit,
        Rule::WordCountMismatch,
        Rule::MessageFormat,
        Rule::BroadcastStatusSuppressed,
        Rule::ResponseTimeWindow,
        Rule::IntermessageGap,
        Rule::ResponseTimeout,
        Rule::StatusAddressMismatch,
    ];

    /// The MIL-STD-1553C paragraph this rule traces to.
    #[must_use]
    pub const fn paragraph(self) -> &'static str {
        match self {
            Self::OddParity => "4.4.1.1d / 4.3.3.5.1.6",
            Self::SyncCategory => "4.4.1.1a",
            Self::InstrumentationBitZero => "4.3.3.5.3.4",
            Self::ReservedStatusBitsZero => "4.3.3.5.3.6",
            Self::ReservedModeCode => "4.3.3.5.1.7.10/.17",
            Self::ModeCodeDirection => "4.3.3.5.1.7",
            Self::BroadcastNotAllowedForMode => "TABLE I",
            Self::IllegalBroadcastTransmit => "4.3.3.6.7",
            Self::WordCountMismatch => "4.3.3.6 / 4.4.3.6",
            Self::MessageFormat => "4.3.3.6",
            Self::BroadcastStatusSuppressed => "4.3.3.6.7.1",
            Self::ResponseTimeWindow => "4.3.3.8",
            Self::IntermessageGap => "4.3.3.7",
            Self::ResponseTimeout => "4.3.3.9",
            Self::StatusAddressMismatch => "4.3.3.5.3.2",
        }
    }

    /// A short summary of the requirement, in the maintainers' words.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::OddParity => "word parity must be odd over the 16 information bits",
            Self::SyncCategory => "command/status words must carry the command/status sync",
            Self::InstrumentationBitZero => "status instrumentation bit must be logic zero",
            Self::ReservedStatusBitsZero => "status reserved bits 12-14 must be logic zero",
            Self::ReservedModeCode => "mode code is reserved and must not be used",
            Self::ModeCodeDirection => "mode code T/R bit must match TABLE I",
            Self::BroadcastNotAllowedForMode => "this mode code does not permit broadcast",
            Self::IllegalBroadcastTransmit => "broadcast may not request an RT to transmit",
            Self::WordCountMismatch => "data word count must match the command word",
            Self::MessageFormat => "message structure must match the declared transfer format",
            Self::BroadcastStatusSuppressed => "broadcast transfers must suppress the status word",
            Self::ResponseTimeWindow => "RT response time must be within 4.0-12.0 us",
            Self::IntermessageGap => "intermessage gap must be at least 4.0 us",
            Self::ResponseTimeout => "no response within the 14.0 us time-out",
            Self::StatusAddressMismatch => {
                "status word RT address must match the commanding RT address"
            }
        }
    }
}

/// A single validation finding.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Finding {
    /// The rule that was checked.
    pub rule: Rule,
    /// Severity of the finding.
    pub severity: Severity,
    /// Optional numeric detail (e.g. observed vs expected count, ns elapsed).
    pub detail: Option<i64>,
}

impl Finding {
    /// Construct an error-severity finding for `rule`.
    #[must_use]
    pub const fn error(rule: Rule) -> Self {
        Self {
            rule,
            severity: Severity::Error,
            detail: None,
        }
    }

    /// Construct a warning-severity finding for `rule`.
    #[must_use]
    pub const fn warning(rule: Rule) -> Self {
        Self {
            rule,
            severity: Severity::Warning,
            detail: None,
        }
    }

    /// Attach a numeric detail value.
    #[must_use]
    pub const fn with_detail(mut self, detail: i64) -> Self {
        self.detail = Some(detail);
        self
    }
}

/// The outcome of validating a word or message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ValidationReport {
    /// All error-severity findings.
    pub errors: Vec<Finding>,
    /// All warning-severity findings.
    pub warnings: Vec<Finding>,
}

impl ValidationReport {
    /// An empty (passing) report.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a finding, routing it by severity.
    pub fn push(&mut self, finding: Finding) {
        match finding.severity {
            Severity::Error => self.errors.push(finding),
            Severity::Warning => self.warnings.push(finding),
        }
    }

    /// `true` when there are no error-severity findings. Warnings do not
    /// affect validity.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// Merge another report into this one.
    pub fn merge(&mut self, other: ValidationReport) {
        self.errors.extend(other.errors);
        self.warnings.extend(other.warnings);
    }
}
