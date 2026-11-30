//! Hybrid logical clock.
//!
//! Every write is stamped with an `Hlc`. Comparing two stamps decides which
//! write wins during sync (last-writer-wins per record). The `node` field breaks
//! ties between devices that wrote in the same millisecond with the same counter.
//!
//! The string form is fixed-width so that lexicographic order equals `Ord`
//! order. The server relies on that to compare stamps inside SQLite.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Hlc {
    pub ms: u64,
    pub counter: u32,
    pub node: u64,
}

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:013}-{:06}-{:016x}", self.ms, self.counter, self.node)
    }
}

#[derive(Debug, thiserror::Error)]
#[error("invalid HLC string: {0:?}")]
pub struct ParseHlcError(String);

impl FromStr for Hlc {
    type Err = ParseHlcError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseHlcError(s.to_owned());
        let mut parts = s.split('-');
        let (Some(ms), Some(counter), Some(node), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(err());
        };
        if ms.len() != 13 || counter.len() != 6 || node.len() != 16 {
            return Err(err());
        }
        Ok(Hlc {
            ms: ms.parse().map_err(|_| err())?,
            counter: counter.parse().map_err(|_| err())?,
            node: u64::from_str_radix(node, 16).map_err(|_| err())?,
        })
    }
}

impl Serialize for Hlc {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Hlc {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Per-device clock. Keep one instance per device and persist `last`.
#[derive(Clone, Debug)]
pub struct Clock {
    last: Hlc,
}

impl Clock {
    pub fn new(node: u64) -> Self {
        Self { last: Hlc { ms: 0, counter: 0, node } }
    }

    pub fn resume(last: Hlc) -> Self {
        Self { last }
    }

    pub fn last(&self) -> Hlc {
        self.last
    }

    /// Stamp a local write.
    pub fn tick(&mut self, wall_ms: u64) -> Hlc {
        if wall_ms > self.last.ms {
            self.last.ms = wall_ms;
            self.last.counter = 0;
        } else {
            self.last.counter += 1;
        }
        self.last
    }

    /// Advance past a stamp received from another device, so that later local
    /// writes always sort after everything this device has seen.
    pub fn observe(&mut self, remote: Hlc, wall_ms: u64) {
        let ms = wall_ms.max(self.last.ms).max(remote.ms);
        self.last.counter = if ms == self.last.ms && ms == remote.ms {
            self.last.counter.max(remote.counter) + 1
        } else if ms == self.last.ms {
            self.last.counter + 1
        } else if ms == remote.ms {
            remote.counter + 1
        } else {
            0
        };
        self.last.ms = ms;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_roundtrip_and_order() {
        let a = Hlc { ms: 5, counter: 2, node: 0xab };
        let b = Hlc { ms: 5, counter: 10, node: 0x01 };
        let c = Hlc { ms: 1_700_000_000_000, counter: 0, node: 0 };
        for h in [a, b, c] {
            assert_eq!(h.to_string().parse::<Hlc>().unwrap(), h);
        }
        assert!(a < b && b < c);
        assert!(a.to_string() < b.to_string() && b.to_string() < c.to_string());
    }

    #[test]
    fn rejects_malformed() {
        for s in ["", "1-2-3", "0000000000005-000002-00000000000000ab-x"] {
            assert!(s.parse::<Hlc>().is_err(), "{s}");
        }
    }

    #[test]
    fn tick_is_monotonic_when_wall_clock_goes_backwards() {
        let mut c = Clock::new(1);
        let a = c.tick(100);
        let b = c.tick(90);
        let d = c.tick(100);
        assert!(a < b && b < d);
    }

    #[test]
    fn observe_moves_past_remote() {
        let mut c = Clock::new(1);
        c.tick(100);
        let remote = Hlc { ms: 500, counter: 3, node: 2 };
        c.observe(remote, 200);
        assert!(c.tick(200) > remote);
    }
}
