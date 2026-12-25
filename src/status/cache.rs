//! Results of content comparisons, kept by the caller between status calls.

use std::collections::HashMap;

use super::{State, stat::Stat};
use crate::{ObjectId, work_rules::Conversion};

/// Spares a touched but unchanged file from being hashed again.
///
/// A file is known by its size and times. On Windows an edit that keeps the
/// size and puts the old time back is missed, so take a new cache when the user
/// asks for a refresh, and before a commit.
#[derive(Debug, Default)]
pub struct StatusCache {
    pub(super) known: HashMap<Vec<u8>, Remembered>,
}

/// A result holds only while the file, the index entry and the rules match.
#[derive(Clone, Debug)]
pub(super) struct Remembered {
    pub stat: Stat,
    pub id: ObjectId,
    pub conversion: Conversion,
    pub state: State,
}

impl StatusCache {
    pub(super) fn recall(
        &self,
        path: &[u8],
        stat: Stat,
        id: ObjectId,
        conversion: &Conversion,
    ) -> Option<State> {
        let known = self.known.get(path)?;
        (known.stat == stat && known.id == id && known.conversion == *conversion)
            .then(|| known.state.clone())
    }
}
