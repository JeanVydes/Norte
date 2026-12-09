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

/// How many revived references the cache keeps before one is dropped.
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

    /// Remembers `entry`, dropping one when the cache is full.
    ///
    /// The cache is a `BTreeMap` keyed by the reference, so what it drops is the
    /// first entry in key order, not the least recently used: it is a bound on
    /// memory, not an LRU, and the next revival of a dropped file simply
    /// uploads it again. Two references with the same provider and id differ
    /// only by scope, so the entry kept is deterministic.
    pub(super) fn remember(&self, key: RevivalKey, entry: Restored) {
        let mut entries = lock_or_recover(&self.entries);
        if entries.len() >= RESTORED_CAPACITY {
            if let Some(first) = entries.keys().next().cloned() {
                entries.remove(&first);
            }
        }
        entries.insert(key, entry);
    }
}

/// One outstanding upload per key. Waiters hold only a receiver; cancelling
/// one cannot strand an entry. No lock is held during I/O.
#[derive(Clone, Default)]
pub(super) struct Gates {
    entries: Arc<Mutex<BTreeMap<RevivalKey, tokio::sync::watch::Sender<()>>>>,
}

pub(super) enum Reservation {
    Owner(Owner),
    Wait(tokio::sync::watch::Receiver<()>),
}

impl Gates {
    pub(super) fn reserve(&self, key: &RevivalKey) -> Reservation {
        use std::collections::btree_map::Entry;
        match lock_or_recover(&self.entries).entry(key.clone()) {
            Entry::Occupied(entry) => Reservation::Wait(entry.get().subscribe()),
            Entry::Vacant(entry) => {
                let (sender, _) = tokio::sync::watch::channel(());
                entry.insert(sender);
                Reservation::Owner(Owner {
                    gates: self.clone(),
                    key: key.clone(),
                })
            }
        }
    }

    #[cfg(test)]
    pub(super) fn gates_empty(&self) -> bool {
        lock_or_recover(&self.entries).is_empty()
    }
}

/// The sole authority to remove an entry. Dropping the sender wakes all
/// waiters on success, failure, or cancellation, even before their first poll.
pub(super) struct Owner {
    gates: Gates,
    key: RevivalKey,
}

impl Drop for Owner {
    fn drop(&mut self) {
        lock_or_recover(&self.gates.entries).remove(&self.key);
    }
}
