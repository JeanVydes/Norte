//! Deserialize correlation/label maps without last-write-wins data loss.
use serde::{
    Deserialize, Deserializer,
    de::{Error as _, MapAccess, Visitor},
};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    fmt,
    marker::PhantomData,
};
struct Strict<K, V>(BTreeMap<K, V>);
impl<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>> Deserialize<'de> for Strict<K, V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Entries<K, V>(PhantomData<(K, V)>);
        impl<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>> Visitor<'de> for Entries<K, V> {
            type Value = Strict<K, V>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object with unique correlation keys")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = BTreeMap::new();
                while let Some(k) = map.next_key()? {
                    let Entry::Vacant(slot) = out.entry(k) else {
                        return Err(A::Error::custom("duplicate correlation key"));
                    };
                    slot.insert(map.next_value()?);
                }
                Ok(Strict(out))
            }
        }
        d.deserialize_map(Entries(PhantomData))
    }
}
/// Read a wire dictionary whose names must identify unique requests, labels, or scores.
/// # Errors
/// Rejects duplicate keys instead of silently discarding an earlier value.
pub fn map<'de, D: Deserializer<'de>, K: Deserialize<'de> + Ord, V: Deserialize<'de>>(
    d: D,
) -> Result<BTreeMap<K, V>, D::Error> {
    Strict::<K, V>::deserialize(d).map(|s| s.0)
}
/// Read an optional dictionary while preserving an omitted/null value.
/// # Errors
/// Rejects duplicate keys and non-object values.
pub fn optional<'de, D: Deserializer<'de>, K: Deserialize<'de> + Ord, V: Deserialize<'de>>(
    d: D,
) -> Result<Option<BTreeMap<K, V>>, D::Error> {
    Option::<Strict<K, V>>::deserialize(d).map(|o| o.map(|s| s.0))
}
