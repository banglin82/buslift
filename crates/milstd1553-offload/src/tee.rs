//! Duplicate one event stream into two sinks, e.g. live publish plus local
//! archive.

use crate::record::NormalizedEvent;
use crate::sink::{Sink, SinkError};

/// Forwards every event to two sinks. A failure in one never stops the other
/// from receiving the event.
#[derive(Debug)]
pub struct TeeSink<A, B> {
    first: A,
    second: B,
}

impl<A, B> TeeSink<A, B> {
    /// Fan out to `first` and `second`.
    pub fn new(first: A, second: B) -> Self {
        Self { first, second }
    }

    /// Consume the tee and return both sinks.
    pub fn into_inner(self) -> (A, B) {
        (self.first, self.second)
    }
}

impl<A: Sink, B: Sink> Sink for TeeSink<A, B> {
    fn send(&mut self, event: &NormalizedEvent) -> Result<(), SinkError> {
        let first = self.first.send(event);
        let second = self.second.send(event);
        first.and(second)
    }

    fn flush(&mut self) -> Result<(), SinkError> {
        let first = self.first.flush();
        let second = self.second.flush();
        first.and(second)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sinks::MemorySink;

    #[derive(Default)]
    struct Failing {
        sends: u32,
        flushes: u32,
    }

    impl Sink for Failing {
        fn send(&mut self, _: &NormalizedEvent) -> Result<(), SinkError> {
            self.sends += 1;
            Err(SinkError::Transient("down".into()))
        }

        fn flush(&mut self) -> Result<(), SinkError> {
            self.flushes += 1;
            Err(SinkError::Transient("down".into()))
        }
    }

    #[test]
    fn both_sinks_receive_every_event() {
        let event = crate::testutil::sample_events().remove(0);
        let mut tee = TeeSink::new(MemorySink::new(), MemorySink::new());
        tee.send(&event).unwrap();
        tee.flush().unwrap();
        let (a, b) = tee.into_inner();
        assert_eq!(a.events, std::slice::from_ref(&event));
        assert_eq!(b.events, [event]);
    }

    #[test]
    fn a_failing_sink_does_not_starve_the_other() {
        let event = crate::testutil::sample_events().remove(0);

        let mut tee = TeeSink::new(Failing::default(), MemorySink::new());
        assert!(tee.send(&event).is_err());
        assert!(tee.flush().is_err());
        let (failing, memory) = tee.into_inner();
        assert_eq!((failing.sends, failing.flushes), (1, 1));
        assert_eq!(memory.events, std::slice::from_ref(&event));

        let mut tee = TeeSink::new(MemorySink::new(), Failing::default());
        assert!(tee.send(&event).is_err());
        assert_eq!(tee.into_inner().0.events, [event]);
    }
}
