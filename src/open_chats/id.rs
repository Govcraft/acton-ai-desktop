//! The names of an engine and of one opening of a chat.

use std::fmt;

use mti::prelude::*;

/// Names a chat for as long as it is open in an engine.
///
/// A chat that is saved nowhere has no other name, and a saved one that is
/// opened a second time has another of these.
///
/// Example: `opened_01h455vb4pex5vsknk084sn02q`
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OpenId(MagicTypeId);

impl OpenId {
    /// The TypeID prefix for chats that are open.
    pub const PREFIX: &'static str = "opened";

    /// A fresh, time-sortable identifier.
    pub(super) fn new() -> Self {
        Self(Self::PREFIX.create_type_id::<V7>())
    }
}

/// Names an engine for as long as it runs, so that a list of chats can say
/// which of several each one is open in.
///
/// Example: `engine_01h455vb4pex5vsknk084sn02q`
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EngineId(MagicTypeId);

impl EngineId {
    /// The TypeID prefix for engines.
    pub const PREFIX: &'static str = "engine";

    /// A fresh, time-sortable identifier.
    pub(crate) fn new() -> Self {
        Self(Self::PREFIX.create_type_id::<V7>())
    }
}

impl fmt::Display for EngineId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Display for OpenId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
