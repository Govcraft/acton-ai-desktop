//! The name of something the person asks for.

use std::fmt;

use mti::prelude::*;

/// Names something the person asks for about a task, so that whoever asked for it knows what
/// came of it.
///
/// Example: `taskorder_01h455vb4pex5vsknk084sn02q`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OrderId(MagicTypeId);

impl OrderId {
    /// The TypeID prefix for orders.
    pub const PREFIX: &'static str = "taskorder";

    /// A fresh, time-sortable identifier.
    #[must_use]
    pub fn new() -> Self {
        Self(Self::PREFIX.create_type_id::<V7>())
    }
}

impl Default for OrderId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for OrderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
