//! Retry policy with exponential backoff.
//!
//! Networked sinks fail transiently; this policy retries [`SinkError::Transient`]
//! failures with exponentially increasing backoff and gives up on permanent
//! errors immediately. The backoff schedule is computed deterministically so
//! it can be unit-tested without sleeping.

use crate::sink::SinkError;

/// Exponential-backoff retry policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Maximum number of retries after the initial attempt.
    pub max_retries: u32,
    /// Base backoff delay in milliseconds.
    pub base_delay_ms: u64,
    /// Cap on any single backoff delay in milliseconds.
    pub max_delay_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 5,
            base_delay_ms: 50,
            max_delay_ms: 5_000,
        }
    }
}

impl RetryPolicy {
    /// The backoff delay before retry attempt `attempt` (1-based), capped at
    /// `max_delay_ms`. `base * 2^(attempt-1)`.
    #[must_use]
    pub fn backoff_ms(&self, attempt: u32) -> u64 {
        if attempt == 0 {
            return 0;
        }
        let shift = attempt - 1;
        // Saturating exponential to avoid overflow at large attempt counts.
        let factor = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
        let delay = self.base_delay_ms.saturating_mul(factor);
        if delay > self.max_delay_ms {
            self.max_delay_ms
        } else {
            delay
        }
    }

    /// Run `op`, retrying transient failures per this policy. `sleep` is
    /// invoked with each backoff duration (in ms) so callers control how
    /// waiting happens (real sleep, async sleep, or a no-op in tests).
    ///
    /// # Errors
    /// Returns the last [`SinkError`] if all attempts fail or a permanent
    /// error is encountered.
    pub fn run<F, S>(&self, mut op: F, mut sleep: S) -> Result<(), SinkError>
    where
        F: FnMut() -> Result<(), SinkError>,
        S: FnMut(u64),
    {
        let mut attempt = 0u32;
        loop {
            match op() {
                Ok(()) => return Ok(()),
                Err(e) if e.is_transient() && attempt < self.max_retries => {
                    attempt += 1;
                    sleep(self.backoff_ms(attempt));
                }
                Err(e) => return Err(e),
            }
        }
    }
}
