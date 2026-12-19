//! Hash maps and sets with a fixed hasher, used everywhere in place of the
//! std ones. std's `RandomState` seeds every process differently, so anything
//! that walked a map (section order, bank items, ties in a sort) could come
//! out in a different order on the next run. With a fixed hasher the same
//! input converts to the same bytes every time.

pub type HashMap<K, V> = std::collections::HashMap<K, V, rustc_hash::FxBuildHasher>;
pub type HashSet<K> = std::collections::HashSet<K, rustc_hash::FxBuildHasher>;
