//! The name of a change the person asks for.

use std::fmt;

use mti::prelude::*;

/// Names a change to the projects, so that whoever asked for it knows what
/// came of it.
///
/// Example: `projectchange_01h455vb4pex5vsknk084sn02q`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChangeId(MagicTypeId);

impl ChangeId {
    /// The TypeID prefix for changes to the projects.
    pub const PREFIX: &'static str = "projectchange";

    /// A fresh, time-sortable identifier.
    #[must_use]
    pub fn new() -> Self {
        Self(Self::PREFIX.create_type_id::<V7>())
    }
}

impl Default for ChangeId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ChangeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
