use super::{Appearance, AppearanceSet, Database, OtherHasher, Posit, Role, Thing};
use crate::error::DatabaseError;
use crate::literal::{LiteralFamily, LiteralValue};
use roaring::RoaringTreemap;
use rpds::{HashTrieMapSync, VectorSync};
use seahash::SeaHasher;
use std::hash::Hasher;
use std::sync::{Arc, MutexGuard, OnceLock};
use unicode_normalization::UnicodeNormalization;

type Index<K, V> = HashTrieMapSync<K, V, OtherHasher>;

mod id_index;
use id_index::IdIndex;

// Keep each Thing's roles alongside the sets reached through that role.
// Most Things have just one appearance, so keep the first one inline.
#[derive(Clone)]
pub(crate) struct ThingAppearances {
    first: Arc<Appearance>,
    sets: AppearanceSets,
    others: Option<Arc<Index<Arc<Appearance>, AppearanceSets>>>,
}

impl ThingAppearances {
    fn new(appearance: &Arc<Appearance>, set: &Arc<AppearanceSet>) -> Self {
        Self {
            first: Arc::clone(appearance),
            sets: AppearanceSets::new(set),
            others: None,
        }
    }

    // Return true for a new (Thing, Role) pair, independent of set novelty.
    fn insert(
        &mut self,
        appearance: &Arc<Appearance>,
        set: &Arc<AppearanceSet>,
        new_set: bool,
    ) -> bool {
        if self.first == *appearance {
            self.sets.insert(set, new_set);
            return false;
        }
        let index = Arc::make_mut(self.others.get_or_insert_with(Default::default));
        if let Some(sets) = index.get_mut(appearance) {
            sets.insert(set, new_set);
            false
        } else {
            index.insert_mut(Arc::clone(appearance), AppearanceSets::new(set));
            true
        }
    }

    fn get(&self, appearance: &Appearance) -> Option<(&Arc<Appearance>, &AppearanceSets)> {
        if self.first.as_ref() == appearance {
            Some((&self.first, &self.sets))
        } else {
            self.others.as_ref()?.get_key_value(appearance)
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Arc<Appearance>> {
        std::iter::once(&self.first).chain(self.others.iter().flat_map(|m| m.keys()))
    }
}

// A second ID is common enough that allocating a whole bitmap for it
// costs more than keeping a short sorted list. Keep the singleton inline.
#[derive(Clone)]
pub(crate) enum SetPosting {
    One(Thing),
    Few(Vec<Thing>),
    Many(Box<RoaringTreemap>),
}

impl SetPosting {
    // Limit out-of-order insertion to a short shift. Larger postings use
    // bitmap operations for unions and membership.
    const LIST_LIMIT: usize = 32;

    pub(crate) fn iter(&self) -> impl Iterator<Item = Thing> + '_ {
        let (small, many) = match self {
            Self::One(id) => (std::slice::from_ref(id), None),
            Self::Few(ids) => (ids.as_slice(), None),
            Self::Many(ids) => (&[][..], Some(ids.iter())),
        };
        small.iter().copied().chain(many.into_iter().flatten())
    }

    fn insert(&mut self, identity: Thing) {
        match self {
            Self::One(first) => {
                if *first != identity {
                    *self = Self::Few(vec![(*first).min(identity), (*first).max(identity)]);
                }
            }
            Self::Few(ids) => {
                let Err(slot) = ids.binary_search(&identity) else {
                    return;
                };
                if ids.len() < Self::LIST_LIMIT {
                    ids.insert(slot, identity);
                } else {
                    *self = Self::Many(Box::new(ids.iter().copied().chain([identity]).collect()));
                }
            }
            Self::Many(posting) => {
                posting.insert(identity);
            }
        }
    }

    pub(crate) fn len(&self) -> u64 {
        match self {
            Self::One(_) => 1,
            Self::Few(ids) => ids.len() as u64,
            Self::Many(posting) => posting.len(),
        }
    }

    pub(crate) fn contains(&self, id: Thing) -> bool {
        match self {
            Self::One(first) => *first == id,
            Self::Few(ids) => ids.binary_search(&id).is_ok(),
            Self::Many(ids) => ids.contains(id),
        }
    }

    pub(crate) fn union_into(&self, bitmap: &mut RoaringTreemap) {
        match self {
            Self::One(identity) => {
                bitmap.insert(*identity);
            }
            Self::Few(ids) => bitmap.extend(ids.iter().copied()),
            Self::Many(posting) => *bitmap |= posting.as_ref(),
        }
    }
}

// All sets in a group have the same roles. One representative also serves as
// the single inline set for appearances that occur in just one proposition.
#[derive(Clone)]
struct RoleGroup {
    first: Arc<AppearanceSet>,
    others: Option<Arc<VectorSync<Arc<AppearanceSet>>>>,
    posit_count: u64,
}

impl RoleGroup {
    fn new(set: &Arc<AppearanceSet>) -> Self {
        Self {
            first: Arc::clone(set),
            others: None,
            posit_count: 1,
        }
    }

    fn insert(&mut self, set: &Arc<AppearanceSet>, new_set: bool) {
        self.posit_count += 1;
        // The set posting already established uniqueness. We only need
        // to enumerate the sets in this role group, never look them up.
        if new_set {
            Arc::make_mut(self.others.get_or_insert_with(Default::default))
                .push_back_mut(Arc::clone(set));
        }
    }

    fn sets(&self) -> impl Iterator<Item = &Arc<AppearanceSet>> {
        std::iter::once(&self.first).chain(self.others.iter().flat_map(|sets| sets.iter()))
    }
}

fn role_ids(set: &AppearanceSet) -> impl Iterator<Item = Thing> + '_ {
    set.appearances().iter().map(|a| a.role.role())
}

#[derive(Clone)]
struct AppearanceSets {
    primary: RoleGroup,
    // Pay for a shape index only when this (Thing, Role) appears in multiple
    // role combinations, e.g. both {session, epoch} and {session, item}.
    others: Option<Arc<Index<Vec<Thing>, RoleGroup>>>,
}

impl AppearanceSets {
    fn new(set: &Arc<AppearanceSet>) -> Self {
        Self {
            primary: RoleGroup::new(set),
            others: None,
        }
    }

    fn insert(&mut self, set: &Arc<AppearanceSet>, new_set: bool) {
        if (!new_set && self.others.is_none()) || role_ids(&self.primary.first).eq(role_ids(set)) {
            self.primary.insert(set, new_set);
            return;
        }
        let roles: Vec<_> = role_ids(set).collect();
        let groups = Arc::make_mut(self.others.get_or_insert_with(Default::default));
        if let Some(group) = groups.get_mut(&roles) {
            group.insert(set, new_set);
        } else {
            groups.insert_mut(roles, RoleGroup::new(set));
        }
    }

    fn groups(&self) -> impl Iterator<Item = &RoleGroup> {
        std::iter::once(&self.primary).chain(self.others.iter().flat_map(|groups| groups.values()))
    }
}

#[derive(Clone, Default)]
struct RolePosting {
    ids: RoaringTreemap,
    families: u8,
}

/// The catalog and indexes for one Traqula script. Edits to a writer's copy share
/// unchanged index paths and stored values with any readers of older views.
#[derive(Clone, Default)]
pub(crate) struct ReadView {
    roles: Index<String, Arc<Role>>,
    posits: IdIndex<Arc<Posit<LiteralValue>>>,
    thing_appearances: IdIndex<ThingAppearances>,
    appearance_count: usize,
    set_posits: Index<Arc<AppearanceSet>, SetPosting>,
    role_posits: Index<Thing, RolePosting>,
    // Narrow effect queries must still diagnose malformed and dangling
    // assertions at the requested assertion cut, even outside the target set.
    unchecked_assertions: RoaringTreemap,
    value_posits: Index<u64, SetPosting>,
    value_families: u8,
    highest_posit: Option<Thing>,
    manifest_hash: OnceLock<SeaHasher>,
}

impl ReadView {
    pub(super) fn insert_role(&mut self, role: Arc<Role>) {
        self.roles.insert_mut(role.name().to_owned(), role);
    }

    pub(super) fn insert_posit(&mut self, posit: Arc<Posit<LiteralValue>>) {
        let identity = posit.posit();
        // Normal commits extend the sorted manifest. Replay can supply older
        // identities out of order, in which case the next audit rebuilds it.
        if self.highest_posit.is_none() {
            self.manifest_hash = OnceLock::from(SeaHasher::new());
        }
        if self.highest_posit.is_some_and(|last| identity <= last) {
            self.manifest_hash.take();
        } else {
            self.highest_posit = Some(identity);
            if let Some(hash) = self.manifest_hash.get_mut() {
                hash.write(&identity.to_le_bytes());
            }
        }
        let fingerprint = posit.value().nominal_fingerprint();
        if let Some(posting) = self.value_posits.get_mut(&fingerprint) {
            posting.insert(identity);
        } else {
            self.value_posits
                .insert_mut(fingerprint, SetPosting::One(identity));
        }
        let family = posit.value().family().nominal_mask();
        self.value_families |= family;
        let set = posit.set_ref();
        if self.assertion_needs_validation(&posit) {
            self.unchecked_assertions.insert(identity);
        }
        let new_set = if let Some(posting) = self.set_posits.get_mut(set) {
            posting.insert(identity);
            false
        } else {
            self.set_posits
                .insert_mut(Arc::clone(set), SetPosting::One(identity));
            true
        };
        for appearance in set.appearances() {
            if let Some(entry) = self.thing_appearances.get_mut(appearance.thing()) {
                self.appearance_count += usize::from(entry.insert(appearance, set, new_set));
            } else {
                self.thing_appearances
                    .insert(appearance.thing(), ThingAppearances::new(appearance, set));
                self.appearance_count += 1;
            }
            let role = appearance.role.role();
            if let Some(posting) = self.role_posits.get_mut(&role) {
                posting.families |= family;
                posting.ids.insert(identity);
            } else {
                self.role_posits.insert_mut(
                    role,
                    RolePosting {
                        ids: std::iter::once(identity).collect(),
                        families: family,
                    },
                );
            }
        }
        self.posits.insert(identity, posit);
    }

    fn assertion_needs_validation(&self, posit: &Posit<LiteralValue>) -> bool {
        posit
            .appearance_set
            .assertion_parties()
            .is_some_and(|(target, _)| {
                posit.value().family() != LiteralFamily::Certainty
                    || self.posits.get(target).is_none()
            })
    }

    #[cfg(feature = "persistence")]
    pub(super) fn finish_replay(&mut self) {
        // A valid assertion can precede its target in a restored store.
        self.unchecked_assertions = std::mem::take(&mut self.unchecked_assertions)
            .into_iter()
            .filter(|id| {
                self.assertion_needs_validation(self.posits.get(*id).expect("stored assertion"))
            })
            .collect();
    }

    pub(crate) fn role(&self, name: &str) -> Option<Arc<Role>> {
        let canonical_name: String = name.nfc().collect();
        self.normalized_role(&canonical_name)
    }

    pub(crate) fn normalized_role(&self, name: &str) -> Option<Arc<Role>> {
        self.roles.get(name).cloned()
    }

    pub(super) fn role_count(&self) -> usize {
        self.roles.size()
    }

    pub(crate) fn posit_ref(&self, identity: Thing) -> Option<&Arc<Posit<LiteralValue>>> {
        self.posits.get(identity)
    }

    pub(crate) fn posit(&self, identity: Thing) -> Option<Arc<Posit<LiteralValue>>> {
        self.posit_ref(identity).cloned()
    }

    pub(crate) fn posit_count(&self) -> usize {
        self.posits.len()
    }

    pub(crate) fn posit_ids(&self) -> impl Iterator<Item = Thing> + '_ {
        self.posits.values().map(|p| p.posit())
    }

    pub(crate) fn manifest_digest(&self) -> Option<u64> {
        self.manifest_hash.get().map(Hasher::finish)
    }

    pub(crate) fn cache_manifest_digest(&self, hash: SeaHasher) -> u64 {
        self.manifest_hash.get_or_init(|| hash).finish()
    }

    pub(crate) fn value_families(&self, role: Option<&str>) -> u8 {
        match role {
            None => self.value_families,
            Some(name) => self
                .normalized_role(name)
                .and_then(|r| self.role_posits.get(&r.role()).map(|p| p.families))
                .unwrap_or(0),
        }
    }

    pub(crate) fn value_posting(&self, fingerprint: u64) -> Option<&SetPosting> {
        self.value_posits.get(&fingerprint)
    }

    pub(crate) fn role_posting(&self, role: Thing) -> Option<&RoaringTreemap> {
        self.role_posits.get(&role).map(|p| &p.ids)
    }

    pub(crate) fn unchecked_assertions(&self) -> &RoaringTreemap {
        &self.unchecked_assertions
    }

    pub(crate) fn assertion_candidate_bound(&self) -> u64 {
        let count = |role| self.role_posting(role).map_or(0, RoaringTreemap::len);
        count(super::POSIT_ROLE_ID).min(count(super::ASCERTAINS_ROLE_ID))
    }

    pub(crate) fn appearance_count(&self) -> usize {
        self.appearance_count
    }

    pub(crate) fn appearance_set_count(&self) -> usize {
        self.set_posits.size()
    }

    pub(super) fn canonical_appearance(&self, appearance: &Appearance) -> Option<&Arc<Appearance>> {
        self.appearances(appearance.thing())?
            .get(appearance)
            .map(|(key, _)| key)
    }

    pub(crate) fn canonical_set(&self, set: &AppearanceSet) -> Option<Arc<AppearanceSet>> {
        self.set_posits
            .get_key_value(set)
            .map(|(key, _)| Arc::clone(key))
    }

    pub(crate) fn set_posting(&self, set: &Arc<AppearanceSet>) -> Option<&SetPosting> {
        self.set_posits.get(set)
    }

    pub(crate) fn appearances(&self, thing: Thing) -> Option<&ThingAppearances> {
        self.thing_appearances.get(thing)
    }

    fn matching_groups(
        &self,
        appearance: &Appearance,
        accepts_roles: impl Fn(&AppearanceSet) -> bool,
    ) -> impl Iterator<Item = &RoleGroup> {
        self.appearances(appearance.thing())
            .and_then(|a| a.get(appearance))
            .into_iter()
            .flat_map(|(_, sets)| sets.groups())
            .filter(move |group| accepts_roles(&group.first))
    }

    pub(crate) fn thing_candidate_count(
        &self,
        thing: Thing,
        role: Option<&Arc<Role>>,
        accepts_roles: impl Fn(&AppearanceSet) -> bool,
    ) -> u64 {
        let count = |appearance: &Appearance| {
            self.matching_groups(appearance, &accepts_roles)
                .map(|group| group.posit_count)
                .sum::<u64>()
        };
        if let Some(role) = role {
            return count(&Appearance::new(thing, Arc::clone(role)));
        }
        self.appearances(thing)
            .into_iter()
            .flat_map(ThingAppearances::iter)
            .map(|a| count(a))
            .sum()
    }

    pub(crate) fn matching_appearance_sets(
        &self,
        appearance: &Appearance,
        accepts_roles: impl Fn(&AppearanceSet) -> bool,
    ) -> impl Iterator<Item = &Arc<AppearanceSet>> {
        self.matching_groups(appearance, accepts_roles)
            .flat_map(RoleGroup::sets)
    }
}

/// A reader pins the published view. A writer uses a private copy and publishes
/// its successfully committed commands before releasing the writer lock, even
/// when a later command returns an error.
pub(crate) struct ScriptView<'a> {
    view: Arc<ReadView>,
    writer: Option<(&'a Database, MutexGuard<'a, ()>)>,
}

impl<'a> ScriptView<'a> {
    pub(crate) fn new(database: &'a Database, owner: Option<MutexGuard<'a, ()>>) -> Self {
        Self {
            view: database.read_view(),
            writer: owner.map(|guard| (database, guard)),
        }
    }

    pub(crate) fn read(&self) -> &ReadView {
        &self.view
    }

    pub(crate) fn is_writer(&self) -> bool {
        self.writer.is_some()
    }

    /// Recheck an optimistic miss only when a different view was published.
    pub(crate) fn acquire_writer(
        &mut self,
        database: &'a Database,
        owner: MutexGuard<'a, ()>,
    ) -> bool {
        let current = database.read_view();
        let changed = !Arc::ptr_eq(&self.view, &current);
        self.view = current;
        self.writer = Some((database, owner));
        changed
    }

    pub(crate) fn write(&mut self) -> Result<&mut ReadView, DatabaseError> {
        if self.writer.is_none() {
            return Err(DatabaseError::Invariant(
                "mutation attempted in a read-only script".into(),
            ));
        }
        Ok(Arc::make_mut(&mut self.view))
    }
}

impl Drop for ScriptView<'_> {
    fn drop(&mut self) {
        if let Some((database, _)) = &self.writer {
            database.publish_read_view(Arc::clone(&self.view));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatype::Time;

    #[test]
    fn postings_keep_set_semantics_across_both_promotions() {
        let mut posting = SetPosting::One(Thing::MAX);
        let mut expected = std::collections::BTreeSet::from([Thing::MAX]);
        let check = |posting: &SetPosting, expected: &std::collections::BTreeSet<Thing>| {
            assert_eq!(posting.len(), expected.len() as u64);
            assert!(posting.iter().eq(expected.iter().copied()));
            assert!(expected.iter().all(|id| posting.contains(*id)));
            assert!(!posting.contains(7));
            let mut union = RoaringTreemap::from([7, Thing::MAX]);
            posting.union_into(&mut union);
            assert!(union.remove(7));
            assert!(union.iter().eq(expected.iter().copied()));
        };
        posting.insert(Thing::MAX);
        assert!(matches!(posting, SetPosting::One(_)));
        check(&posting, &expected);
        for i in (1..SetPosting::LIST_LIMIT as u64).rev() {
            let id = (i << 32) + i;
            posting.insert(id);
            posting.insert(id);
            expected.insert(id);
            check(&posting, &expected);
        }
        assert!(matches!(posting, SetPosting::Few(_)));
        let pinned = posting.clone();
        for id in [0, 0, 1 << 63, 1] {
            posting.insert(id);
        }
        assert!(matches!(posting, SetPosting::Many(_)));
        check(&pinned, &expected);
        expected.extend([0, 1, 1 << 63]);
        check(&posting, &expected);
    }

    #[test]
    fn committed_sets_reuse_canonical_members_and_preserve_pinned_role_metadata() {
        let db = Database::memory().unwrap();
        db.execute(
            "add role owner, item, partner; \
             add posit [{(+x, owner)}, 1, @BOT], [{(x, item)}, 2, @BOT];",
        )
        .unwrap();
        let pinned = db.read_view();
        let role = pinned.role("item").unwrap();
        let id = pinned
            .role_posting(role.role())
            .unwrap()
            .iter()
            .next()
            .unwrap();
        let item = &pinned.posit_ref(id).unwrap().set_ref().appearances()[0];
        db.execute_with_options(
            "add posit [{($x, item), (+y, partner)}, 80%, @BOT], \
                       [{(y, partner), ($x, item)}, 90%, @BOT];",
            crate::ExecutionOptions::default().bind("x", db.thing_ref(item.thing())),
        )
        .unwrap();
        let view = db.read_view();
        let integer = LiteralFamily::Integer.nominal_mask();
        assert_eq!(pinned.value_families(Some("item")), integer);
        assert_eq!(pinned.role_posting(role.role()).unwrap().len(), 1);
        assert_eq!(pinned.appearance_count(), 2);
        assert_eq!(pinned.appearance_set_count(), 2);
        assert_eq!(
            view.value_families(Some("item")),
            integer | LiteralFamily::Certainty.nominal_mask()
        );
        assert_eq!(view.role_posting(role.role()).unwrap().len(), 3);
        assert_eq!(view.appearance_count(), 3);
        assert_eq!(view.appearance_set_count(), 3);
        let set = view
            .matching_appearance_sets(item, |s| s.appearances().len() == 2)
            .next()
            .unwrap();
        assert!(Arc::ptr_eq(&set.appearances()[0], item));
        let posting = view.set_posting(set).unwrap();
        assert_eq!(posting.len(), 2);
        for id in posting.iter() {
            assert!(Arc::ptr_eq(view.posit_ref(id).unwrap().set_ref(), set));
        }
    }

    #[test]
    fn repeated_sets_count_every_posit_but_enumerate_each_set_once_per_role() {
        let owner = Arc::new(Role::new(10, "owner".into(), false));
        let other = Arc::new(Role::new(11, "other".into(), false));
        let item = Arc::new(Role::new(12, "item".into(), false));
        let primary = Arc::new(Appearance::new(20, Arc::clone(&owner)));
        let secondary = Arc::new(Appearance::new(20, Arc::clone(&other)));
        let mut view = ReadView::default();
        let insert = |view: &mut ReadView, members| {
            let id = 1000 + view.posit_count() as Thing;
            view.insert_posit(Arc::new(Posit::new(
                id,
                AppearanceSet::checked(members).unwrap(),
                LiteralValue::from(id as i64),
                Time::new_beginning_of_time(),
            )));
        };
        insert(&mut view, vec![Arc::clone(&primary)]);
        insert(&mut view, vec![Arc::clone(&secondary)]);
        let pinned = view.clone();
        for id in 100..170 {
            let partner = Arc::new(Appearance::new(id, Arc::clone(&item)));
            for _ in 0..2 {
                insert(
                    &mut view,
                    vec![Arc::clone(&secondary), Arc::clone(&partner)],
                );
            }
        }
        let pairs = |set: &AppearanceSet| set.appearances().len() == 2;
        assert_eq!(view.thing_candidate_count(20, None, |_| true), 142);
        assert_eq!(view.thing_candidate_count(20, Some(&owner), pairs), 0);
        assert_eq!(view.thing_candidate_count(20, Some(&other), pairs), 140);
        assert_eq!(view.matching_appearance_sets(&secondary, pairs).count(), 70);
        assert_eq!(view.matching_appearance_sets(&primary, |_| true).count(), 1);
        assert_eq!(pinned.thing_candidate_count(20, None, |_| true), 2);
        assert_eq!(
            pinned.matching_appearance_sets(&secondary, pairs).count(),
            0
        );
    }

    #[cfg(feature = "persistence")]
    #[test]
    fn replay_keeps_only_malformed_and_still_dangling_assertions_for_validation() {
        let db = Database::memory().unwrap();
        db.execute(
            "add role status; \
             add posit +target [{(+x, status)}, 1, @BOT] and assert by +source with 90% at @BOT; \
             add posit [{(target, posit), (source, ascertains)}, 1, @BOT], \
                       [{(+missing, posit), (source, ascertains)}, 90%, @BOT];",
        )
        .unwrap();
        let original = db.read_view();
        let mut ids: Vec<_> = original.posit_ids().collect();
        ids.sort_unstable();
        let mut replay = ReadView::default();
        for id in ids.into_iter().rev() {
            replay.insert_posit(original.posit(id).unwrap());
        }
        assert_eq!(replay.unchecked_assertions().len(), 3);
        replay.finish_replay();
        assert_eq!(replay.unchecked_assertions().len(), 2);
        assert_eq!(
            replay.unchecked_assertions(),
            original.unchecked_assertions()
        );
    }

    #[test]
    fn out_of_order_replay_invalidates_only_the_new_views_manifest() {
        let db = Database::memory().unwrap();
        db.execute("add role entry; add posit [{(+a,entry)},1,@NOW], [{(a,entry)},2,@NOW], [{(a,entry)},3,@NOW];").unwrap();
        let original = db.read_view();
        let mut ids: Vec<_> = original.posit_ids().collect();
        ids.sort_unstable();
        let hash = |ids: &[Thing]| {
            let mut hash = SeaHasher::new();
            for id in ids {
                hash.write(&id.to_le_bytes());
            }
            hash
        };
        let mut replay = ReadView::default();
        replay.insert_posit(original.posit(ids[1]).unwrap());
        let pinned = replay.clone();
        replay.insert_posit(original.posit(ids[0]).unwrap());
        assert!(replay.manifest_digest().is_none());
        replay.cache_manifest_digest(hash(&ids[..2]));
        replay.insert_posit(original.posit(ids[2]).unwrap());
        assert_eq!(pinned.manifest_digest(), Some(hash(&ids[1..2]).finish()));
        assert_eq!(replay.manifest_digest(), Some(hash(&ids).finish()));
        assert_eq!(replay.manifest_digest(), original.manifest_digest());
    }
}
