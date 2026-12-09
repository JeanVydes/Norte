//! The revival bookkeeping of [`HttpMedia`](super::HttpMedia): which fresh
//! references are remembered, and which file is being revived right now.
//!
//! Both maps are keyed by [`RevivalKey`], so the identity of a revival is
//! written once: the provider, the remote id and the scope the reference
//! belongs to. Two adapters can speak the same provider API and still see
//! different files, so the scope is part of it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use norte_core::ProviderFileRef;
use norte_core::sync::lock_or_recover;

/// How many revived references the cache keeps before the oldest is dropped.
///
/// The cache exists so repeated reconstruction of the same media is
/// byte-stable, not to remember every file a long process ever saw: a bound
/// keeps a long-lived host from growing without end.
const RESTORED_CAPACITY: usize = 256;

/// What identifies one revival.
pub(super) type RevivalKey = (String, String, Option<String>);

/// The key of `reference`.
pub(super) fn revival_key(reference: &ProviderFileRef) -> RevivalKey {
    (
        reference.provider.as_str().to_owned(),
        reference.id.clone(),
        reference.scope.clone(),
    )
}

/// One entry of the revival cache: the fresh reference and when it expires.
#[derive(Clone, Debug)]
pub(super) struct Restored {
    pub(super) reference: ProviderFileRef,
    pub(super) expires_at: Option<DateTime<Utc>>,
}

impl Restored {
    fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|expires_at| expires_at <= now)
    }
}

/// The memo of revived references.
#[derive(Clone, Default)]
pub(super) struct RestoredCache {
    entries: Arc<Mutex<BTreeMap<RevivalKey, Restored>>>,
}

impl RestoredCache {
    /// The remembered entry for `key`, if it has not expired itself.
    ///
    /// The provider's expiration is the only thing that says a reference still
    /// works, so a stale entry is dropped here rather than handed back.
    pub(super) fn get(&self, key: &RevivalKey, now: DateTime<Utc>) -> Option<Restored> {
        let mut entries = lock_or_recover(&self.entries);
        match entries.get(key) {
            Some(entry) if !entry.is_expired(now) => Some(entry.clone()),
            Some(_) => {
                entries.remove(key);
                None
            }
            None => None,
        }
    }

    /// Remembers `entry`, dropping the oldest one when the cache is full.
    pub(super) fn remember(&self, key: RevivalKey, entry: Restored) {
        let mut entries = lock_or_recover(&self.entries);
        if entries.len() >= RESTORED_CAPACITY {
            if let Some(oldest) = entries.keys().next().cloned() {
                entries.remove(&oldest);
            }
        }
        entries.insert(key, entry);
    }
}

/// One gate per file being revived.
///
/// Two resolutions of the same expired file cannot both miss the cache and
/// mint two remote files, while resolutions of different files still run at
/// once. Each gate is an async mutex on purpose: it is held across the upload,
/// which a synchronous one must not be.
#[derive(Clone, Default)]
pub(super) struct Gates {
    gates: Arc<Mutex<BTreeMap<RevivalKey, Arc<tokio::sync::Mutex<()>>>>>,
}

impl Gates {
    /// The gate for `key`, created on first use and shared by everyone waiting
    /// on the same file.
    pub(super) fn acquire(&self, key: &RevivalKey) -> Arc<tokio::sync::Mutex<()>> {
        let mut gates = lock_or_recover(&self.gates);
        Arc::clone(gates.entry(key.clone()).or_default())
    }

    /// Drops the gate for `key` once the last holder is done: an entry with
    /// another waiter is kept, so the next one still finds it instead of
    /// creating a second gate and reviving the same file twice.
    ///
    /// It runs when a holder is dropped, and the map's own handle is the only
    /// reference left at that point.
    pub(super) fn release(&self, key: &RevivalKey) {
        let mut gates = lock_or_recover(&self.gates);
        if gates
            .get(key)
            .is_some_and(|gate| Arc::strong_count(gate) == 1)
        {
            gates.remove(key);
        }
    }
}
