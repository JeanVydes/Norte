//! What the end of a stream means, per wire.

use crate::StreamTermination;

/// What the end of a stream means once the transport has nothing more.
///
/// A wire that ends with a sentinel or a finish event treats a bare end of
/// input as a truncation: the answer could have been cut anywhere. A wire whose
/// protocol defines end of input as a successful end says so, and only that
/// one may accept it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ending {
    /// A `Finish` event had to arrive, so EOF without one is a decode error.
    #[default]
    FinishRequired,
    /// The protocol defines end of input as a successful end.
    Eof,
}

impl Ending {
    /// The ending a wire declares, from its termination quirk.
    ///
    /// Only [`StreamTermination::Eof`] accepts a bare end of input: the other
    /// policies all promise a closing event or sentinel, and their absence is
    /// exactly what must not pass silently.
    #[must_use]
    pub fn from_termination(termination: Option<StreamTermination>) -> Self {
        match termination {
            Some(StreamTermination::Eof) => Self::Eof,
            _ => Self::FinishRequired,
        }
    }
}
