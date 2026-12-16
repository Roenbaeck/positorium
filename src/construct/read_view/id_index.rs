use super::{Index, Thing};

// Copy one small page per changed identity range, even with old readers.
// A presence bitmap ranks the populated slots in the packed vector. Gaps
// and very large imported identities therefore allocate no empty slots.
#[derive(Clone)]
struct IdPage<V> {
    present: u64,
    values: Vec<V>,
}

impl<V> IdPage<V> {
    fn slot(&self, bit: u64) -> usize {
        (self.present & (bit - 1)).count_ones() as usize
    }
}

#[derive(Clone)]
pub(super) struct IdIndex<V> {
    pages: Index<Thing, IdPage<V>>,
    len: usize,
}

impl<V> Default for IdIndex<V> {
    fn default() -> Self {
        Self {
            pages: Index::default(),
            len: 0,
        }
    }
}

impl<V: Clone> IdIndex<V> {
    fn address(id: Thing) -> (Thing, u64) {
        const WIDTH: Thing = u64::BITS as Thing;
        (id / WIDTH, 1 << (id % WIDTH))
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn get(&self, id: Thing) -> Option<&V> {
        let (key, bit) = Self::address(id);
        let page = self.pages.get(&key)?;
        (page.present & bit != 0).then(|| &page.values[page.slot(bit)])
    }

    pub(super) fn get_mut(&mut self, id: Thing) -> Option<&mut V> {
        let (key, bit) = Self::address(id);
        let page = self.pages.get_mut(&key)?;
        let slot = page.slot(bit);
        (page.present & bit != 0).then(|| &mut page.values[slot])
    }

    pub(super) fn insert(&mut self, id: Thing, value: V) {
        let (key, bit) = Self::address(id);
        if let Some(page) = self.pages.get_mut(&key) {
            let slot = page.slot(bit);
            if page.present & bit != 0 {
                page.values[slot] = value;
                return;
            }
            page.values.insert(slot, value);
            page.present |= bit;
        } else {
            self.pages.insert_mut(
                key,
                IdPage {
                    present: bit,
                    values: vec![value],
                },
            );
        }
        self.len += 1;
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &V> {
        self.pages.values().flat_map(|page| &page.values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn sparse_and_out_of_order_edits_preserve_pinned_pages() {
        let mut index = IdIndex::default();
        let mut expected = BTreeMap::new();
        for id in [63, 128, 0, 65, Thing::MAX, 1 << 48, 64, Thing::MAX - 63] {
            index.insert(id, id);
            expected.insert(id, id);
        }
        assert_eq!(index.pages.size(), 5);
        assert_eq!(index.get(62), None);
        assert_eq!(index.get_mut(127), None);
        let pinned = index.clone();
        let original = expected.clone();
        for id in (1..=129).rev() {
            index.insert(id, id + 1000);
            expected.insert(id, id + 1000);
        }
        *index.get_mut(Thing::MAX).unwrap() = 7;
        expected.insert(Thing::MAX, 7);
        for (snapshot, entries) in [(&pinned, original), (&index, expected)] {
            assert_eq!(snapshot.len(), entries.len());
            for id in (0..=130).chain([1 << 48, Thing::MAX - 63, Thing::MAX - 1, Thing::MAX]) {
                assert_eq!(snapshot.get(id), entries.get(&id));
            }
            let mut values: Vec<_> = snapshot.values().copied().collect();
            let mut wanted: Vec<_> = entries.into_values().collect();
            values.sort_unstable();
            wanted.sort_unstable();
            assert_eq!(values, wanted);
        }
    }
}
