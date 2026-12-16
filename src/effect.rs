//! Source-local information-in-effect selection.
//!
//! This module resolves assertion evidence at independent assertion and target
//! appearance cutoffs. It deliberately does not fuse sources, rank certainty,
//! or select an accepted truth.

use crate::construct::{
    ASCERTAINS_ROLE_ID, Appearance, AppearanceSet, Database, OtherHasher, POSIT_ROLE_ID, Posit,
    ReadView, Role, Thing,
};
use crate::datatype::Time;
use crate::datatype::temporal::{Frontier, Work, retain_maximal_by_key};
use crate::error::DatabaseError;
use crate::literal::LiteralValue;
use roaring::RoaringTreemap;
use std::collections::{HashMap, hash_map::Entry};
use std::sync::Arc;

pub const MAX_EFFECT_ASSERTION_CANDIDATES: u64 = 1_000_000;
pub const MAX_EFFECT_TEMPORAL_COMPARISONS: u64 = 20_000_000;

/// Fail-closed resource limits for one resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectLimits {
    pub assertion_candidates: u64,
    pub temporal_comparisons: u64,
}

impl Default for EffectLimits {
    fn default() -> Self {
        Self {
            assertion_candidates: MAX_EFFECT_ASSERTION_CANDIDATES,
            temporal_comparisons: MAX_EFFECT_TEMPORAL_COMPARISONS,
        }
    }
}

/// The two temporal cuts used to derive an effective assertion slice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EffectCut {
    assertion_time: Time,
    appearance_time: Time,
}

/// Each restriction selects whole appearance sets. No target value, time,
/// individual posit identity or assertion field can exclude a competitor.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum EffectScope {
    All,
    Empty,
    Role(Thing),
    Member(Thing, Arc<Role>),
    Set(Arc<AppearanceSet>),
}

impl EffectCut {
    pub fn new(assertion_time: Time, appearance_time: Time) -> Self {
        Self {
            assertion_time,
            appearance_time,
        }
    }

    pub fn assertion_time(&self) -> &Time {
        &self.assertion_time
    }

    pub fn appearance_time(&self) -> &Time {
        &self.appearance_time
    }
}

/// Work counters for one information-in-effect resolution.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EffectCounters {
    pub assertion_candidates: u64,
    pub temporally_eligible: u64,
    pub retractions: u64,
    /// Ordering comparisons in retraction lookup and temporal reduction,
    /// including interval-start comparisons used to select dominance witnesses.
    pub temporal_comparisons: u64,
    pub effective_assertions: u64,
}

/// One retained assertion together with its dereferenced target posit.
#[derive(Debug, Clone)]
pub struct EffectiveAssertion {
    assertion: Arc<Posit<LiteralValue>>,
    target: Arc<Posit<LiteralValue>>,
    positor: Thing,
    certainty_percent: i8,
}

impl EffectiveAssertion {
    pub fn assertion_identity(&self) -> Thing {
        self.assertion.posit()
    }

    pub fn target_identity(&self) -> Thing {
        self.target.posit()
    }

    pub fn positor(&self) -> Thing {
        self.positor
    }

    pub fn certainty(&self) -> &LiteralValue {
        self.assertion.value()
    }

    pub fn certainty_percent(&self) -> i8 {
        self.certainty_percent
    }

    pub fn assertion_time(&self) -> &Time {
        self.assertion.time()
    }

    pub fn target(&self) -> Arc<Posit<LiteralValue>> {
        Arc::clone(&self.target)
    }

    pub(crate) fn assertion(&self) -> Arc<Posit<LiteralValue>> {
        Arc::clone(&self.assertion)
    }
}

/// A deterministic source-local evidence slice at one pair of cuts.
#[derive(Debug, Clone)]
pub struct EffectiveSlice {
    cut: EffectCut,
    assertions: Vec<EffectiveAssertion>,
    counters: EffectCounters,
}

impl EffectiveSlice {
    pub fn cut(&self) -> &EffectCut {
        &self.cut
    }

    pub fn assertions(&self) -> &[EffectiveAssertion] {
        &self.assertions
    }

    pub fn counters(&self) -> EffectCounters {
        self.counters
    }
}

impl Database {
    /// Resolve information in effect without applying a truth or fusion policy.
    pub fn information_in_effect(&self, cut: EffectCut) -> Result<EffectiveSlice, DatabaseError> {
        self.information_in_effect_with_limits(cut, EffectLimits::default())
    }

    pub fn information_in_effect_with_limits(
        &self,
        cut: EffectCut,
        limits: EffectLimits,
    ) -> Result<EffectiveSlice, DatabaseError> {
        resolve_budgeted(
            &self.read_view(),
            cut,
            &EffectScope::All,
            limits,
            |_| Ok(()),
            |_| Ok(()),
            |_| Ok(()),
        )
    }
}

pub(crate) fn resolve_budgeted(
    view: &ReadView,
    cut: EffectCut,
    scope: &EffectScope,
    limits: EffectLimits,
    mut check: impl FnMut(u64) -> Result<(), DatabaseError>,
    mut reserve: impl FnMut(u64) -> Result<(), DatabaseError>,
    mut read: impl FnMut(Thing) -> Result<(), DatabaseError>,
) -> Result<EffectiveSlice, DatabaseError> {
    check(1)?;
    let (assertion_identities, mut workspace) =
        assertion_candidates(view, scope, &mut check, &mut reserve)?;
    let mut counters = EffectCounters {
        assertion_candidates: assertion_identities.len(),
        ..EffectCounters::default()
    };
    if counters.assertion_candidates > limits.assertion_candidates {
        return Err(DatabaseError::ResourceLimit {
            resource: "effective assertion candidates",
            limit: limits.assertion_candidates,
        });
    }
    let mut eligible = Vec::new();

    for identity in assertion_identities {
        check(1)?;
        read(identity)?;
        let assertion = view.posit(identity).ok_or_else(|| {
            DatabaseError::Invariant(format!(
                "assertion index contains identity {identity} without a literal posit"
            ))
        })?;
        let Some((target_identity, positor)) = assertion.appearance_set().assertion_parties()
        else {
            continue;
        };
        if !assertion
            .time()
            .definitely_at_or_before(cut.assertion_time())
        {
            continue;
        }
        let certainty_percent = assertion
            .value()
            .certainty_percent()
            .map_err(DatabaseError::Invariant)?
            .ok_or_else(|| {
                DatabaseError::Execution(format!(
                    "malformed assertion posit {identity}: exact {{posit, ascertains}} envelopes require a certainty literal"
                ))
            })?;
        read(target_identity)?;
        let target = view.posit(target_identity).ok_or_else(|| {
            DatabaseError::Execution(format!(
                "dangling assertion posit {identity}: target posit {target_identity} does not exist"
            ))
        })?;
        if !target.time().definitely_at_or_before(cut.appearance_time()) {
            continue;
        }
        counters.temporally_eligible += 1;
        if certainty_percent == 0 {
            counters.retractions += 1;
        }
        // Per eligible row: evidence vectors, worst-case group/frontier state,
        // retraction maps, stable-sort scratch, and copied literal group keys.
        workspace = workspace
            .saturating_add(1536)
            .saturating_add((target.value().token().len() as u64).saturating_mul(2));
        reserve(workspace)?;
        eligible.push(EffectiveAssertion {
            assertion,
            target,
            positor,
            certainty_percent,
        });
    }

    let mut work = |work| {
        check(1)?;
        if work == Work::Comparison {
            count_comparison(&mut counters, limits)?;
        }
        Ok(())
    };
    let mut retractions_by_target = HashMap::<(Thing, Thing), Frontier, OtherHasher>::default();
    for candidate in &eligible {
        work(Work::Row)?;
        if candidate.certainty_percent == 0 {
            match retractions_by_target.entry((candidate.positor, candidate.target.posit())) {
                Entry::Vacant(entry) => {
                    entry.insert(Frontier::new(candidate.assertion.time()));
                }
                Entry::Occupied(mut entry) => {
                    entry
                        .get_mut()
                        .observe(candidate.assertion.time(), &mut work)?;
                }
            }
        }
    }

    let mut nonzero = Vec::new();
    for candidate in eligible
        .into_iter()
        .filter(|row| row.certainty_percent != 0)
    {
        work(Work::Row)?;
        if let Some(frontier) =
            retractions_by_target.get(&(candidate.positor, candidate.target.posit()))
            && frontier.dominates(candidate.assertion.time(), &mut work)?
        {
            continue;
        }
        nonzero.push(candidate);
    }
    drop(retractions_by_target);

    let target_maxima = retain_maximal_by_key(
        nonzero,
        |row| (row.positor, row.target.appearance_set()),
        |row| row.target.time(),
        &mut work,
    )?;
    let mut effective = retain_maximal_by_key(
        target_maxima,
        |row| {
            (
                row.positor,
                row.target.appearance_set(),
                row.target.value().clone(),
            )
        },
        |row| row.assertion.time(),
        &mut work,
    )?;
    let rows = effective.len();
    let sort_units = if rows < 2 {
        0
    } else {
        (rows as u64)
            .saturating_mul((usize::BITS - (rows - 1).leading_zeros()) as u64)
            .saturating_mul(7)
    };
    check(sort_units)?;
    effective.sort_by(|left, right| {
        (
            left.positor,
            left.target.appearance_set(),
            left.target.value(),
            left.target.time(),
            left.assertion.time(),
            left.target.posit(),
            left.assertion.posit(),
        )
            .cmp(&(
                right.positor,
                right.target.appearance_set(),
                right.target.value(),
                right.target.time(),
                right.assertion.time(),
                right.target.posit(),
                right.assertion.posit(),
            ))
    });
    check(1)?;
    counters.effective_assertions = effective.len() as u64;
    Ok(EffectiveSlice {
        cut,
        assertions: effective,
        counters,
    })
}

fn assertion_candidates(
    view: &ReadView,
    scope: &EffectScope,
    check: &mut impl FnMut(u64) -> Result<(), DatabaseError>,
    reserve: &mut impl FnMut(u64) -> Result<(), DatabaseError>,
) -> Result<(RoaringTreemap, u64), DatabaseError> {
    if matches!(scope, EffectScope::All) {
        return all_assertion_candidates(view, check, reserve);
    }

    let unchecked = view.unchecked_assertions();
    check(unchecked.len())?;
    let mut workspace = unchecked.len().saturating_mul(512).saturating_add(256);
    reserve(workspace)?;
    let mut candidates = unchecked.clone();
    let posit_role = view
        .normalized_role("posit")
        .ok_or_else(|| DatabaseError::Invariant("built-in posit role is missing".into()))?;
    // Follow (target, posit) to every source's assertion history, including
    // revisions and zeroes. The target postings themselves stay borrowed.
    let mut visit = |target| -> Result<(), DatabaseError> {
        check(1)?;
        let appearance = Appearance::new(target, Arc::clone(&posit_role));
        for set in view.matching_appearance_sets(&appearance, |s| s.assertion_parties().is_some()) {
            let posting = view
                .set_posting(set)
                .ok_or_else(|| DatabaseError::Invariant("assertion set has no posting".into()))?;
            check(posting.len())?;
            workspace = workspace.saturating_add(posting.len().saturating_mul(512));
            reserve(workspace)?;
            posting.union_into(&mut candidates);
        }
        Ok(())
    };
    match scope {
        EffectScope::Role(id) => {
            if let Some(targets) = view.role_posting(*id) {
                targets.iter().try_for_each(visit)?;
            }
        }
        EffectScope::Set(set) => {
            if let Some(targets) = view.set_posting(set) {
                targets.iter().try_for_each(visit)?;
            }
        }
        EffectScope::Member(thing, role) => {
            let appearance = Appearance::new(*thing, Arc::clone(role));
            for set in view.matching_appearance_sets(&appearance, |_| true) {
                if let Some(targets) = view.set_posting(set) {
                    targets.iter().try_for_each(&mut visit)?;
                }
            }
        }
        EffectScope::Empty => {}
        EffectScope::All => unreachable!(),
    }
    Ok((candidates, workspace))
}

fn all_assertion_candidates(
    view: &ReadView,
    check: &mut impl FnMut(u64) -> Result<(), DatabaseError>,
    reserve: &mut impl FnMut(u64) -> Result<(), DatabaseError>,
) -> Result<(RoaringTreemap, u64), DatabaseError> {
    let targets = view.role_posting(POSIT_ROLE_ID);
    let sources = view.role_posting(ASCERTAINS_ROLE_ID);
    let count = targets
        .map_or(0, RoaringTreemap::len)
        .saturating_add(sources.map_or(0, RoaringTreemap::len));
    check(count.saturating_mul(2))?;
    let workspace = count.saturating_mul(512).saturating_add(256);
    reserve(workspace)?;
    let mut candidates = targets.cloned().unwrap_or_default();
    candidates &= sources.cloned().unwrap_or_default();
    Ok((candidates, workspace))
}

fn count_comparison(
    counters: &mut EffectCounters,
    limits: EffectLimits,
) -> Result<(), DatabaseError> {
    counters.temporal_comparisons = counters
        .temporal_comparisons
        .checked_add(1)
        .ok_or_else(|| DatabaseError::Invariant("effect comparison count overflowed".into()))?;
    if counters.temporal_comparisons > limits.temporal_comparisons {
        return Err(DatabaseError::ResourceLimit {
            resource: "effective temporal comparisons",
            limit: limits.temporal_comparisons,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_resolution_counts_all_revisions_and_checks_limits_during_lookup() {
        let db = Database::memory().unwrap();
        db.execute(
            "add role wanted, other; \
             add posit +target [{(+x, wanted)}, 1, @BOT] and assert by +source with 90% at '2020'; \
             add posit [{(target, posit), (source, ascertains)}, 0%, '2021'], \
                       [{(x, wanted)}, 2, '2022'] and assert by source with 80% at '2023', \
                       [{(x, other)}, 3, @BOT] and assert by source with 100% at @BOT;",
        )
        .unwrap();
        let view = db.read_view();
        let scope = EffectScope::Role(view.role("wanted").unwrap().role());
        let cut = EffectCut::new(Time::new_end_of_time(), Time::new_end_of_time());
        let resolve = |limit| {
            resolve_budgeted(
                &view,
                cut.clone(),
                &scope,
                EffectLimits {
                    assertion_candidates: limit,
                    ..Default::default()
                },
                |_| Ok(()),
                |_| Ok(()),
                |_| Ok(()),
            )
        };
        assert_eq!(
            db.information_in_effect(cut.clone())
                .unwrap()
                .counters()
                .assertion_candidates,
            4
        );
        let counters = resolve(3).unwrap().counters();
        assert_eq!(counters.assertion_candidates, 3);
        assert_eq!(counters.retractions, 1);
        assert_eq!(counters.effective_assertions, 1);
        assert!(matches!(
            resolve(2),
            Err(DatabaseError::ResourceLimit {
                resource: "effective assertion candidates",
                limit: 2,
            })
        ));

        let mut work = 0;
        let cancelled = assertion_candidates(
            &view,
            &scope,
            &mut |units| {
                work += units;
                if work > 1 {
                    Err(DatabaseError::Cancelled)
                } else {
                    Ok(())
                }
            },
            &mut |_| Ok(()),
        );
        assert!(matches!(cancelled, Err(DatabaseError::Cancelled)));
    }
}
