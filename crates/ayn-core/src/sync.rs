//! Sync protocol between devices and the server.
//!
//! Model: the server keeps every record plus a monotonic `seq` that grows each
//! time a record changes on the server. A device:
//!   1. pushes its locally changed records (`PushRequest`);
//!   2. pulls everything with `seq > cursor` (`PullResponse`) and applies each
//!      record with [`should_apply`], then stores the new cursor.
//!
//! Conflicts resolve per record by HLC: the newest write wins. Two devices
//! editing the same note offline will lose one side's edits; that is the
//! accepted trade-off for v1.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Hlc, Record};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushRequest {
    pub records: Vec<Record>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushResponse {
    /// Records the server stored. Records missing here were older than the
    /// server copy; the device will receive the newer copy on its next pull.
    pub accepted: Vec<Uuid>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PullResponse {
    pub records: Vec<Record>,
    pub cursor: u64,
    /// True when more records remain after `cursor`; pull again.
    pub more: bool,
}

/// True when `incoming` should replace the stored copy.
pub fn should_apply(existing: Option<Hlc>, incoming: Hlc) -> bool {
    existing.is_none_or(|e| incoming > e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_wins_equal_does_not() {
        let a = Hlc { ms: 1, counter: 0, node: 1 };
        let b = Hlc { ms: 1, counter: 0, node: 2 };
        assert!(should_apply(None, a));
        assert!(should_apply(Some(a), b));
        assert!(!should_apply(Some(b), a));
        assert!(!should_apply(Some(a), a));
    }
}
