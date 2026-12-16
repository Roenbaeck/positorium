//! A single unconditional append for callers that already know the identities.
//! Only construction of the command differs from Traqula's add posit path.

use super::{
    CancellationToken, Engine, ExecutionOptions, ExecutionParameter, ResultCellKind,
    append::check_reference, parameter_literal_family,
};
use crate::construct::{
    Appearance, AppearanceSet, LiteralAssertionSpec, LiteralPositSpec, ReadView, RoleKeeper,
    ScriptView, StagedPosits, Thing, ThingGenerator, format_uuid,
};
use crate::datatype::Time;
use crate::{Database, DatabaseError, LiteralFamily, LiteralValue, Result};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// Maximum number of target rows in one atomic typed append.
pub const MAX_INSERT_ROWS: usize = 16_384;

/// A Thing's identity together with its originating store UUID.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ThingRef {
    store: [u8; 16],
    id: Thing,
}

impl ThingRef {
    /// The numeric identity within the originating store.
    pub fn id(self) -> u64 {
        self.id
    }

    fn local_id(self, database: &Database) -> Result<Thing> {
        if self.store != database.store_uuid {
            return Err(DatabaseError::Parameter(format!(
                "identity {self} belongs to another store"
            )));
        }
        Ok(self.id)
    }
}

impl fmt::Display for ThingRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", format_uuid(self.store), self.id)
    }
}

impl From<ThingRef> for ExecutionParameter {
    fn from(reference: ThingRef) -> Self {
        Self::Thing {
            text: reference.to_string(),
        }
    }
}

/// A store-qualified role resolved by [`Database::role_ref`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct RoleRef(ThingRef);

/// A concrete time or the single clock reading shared by this batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchTime {
    Now,
    At(Time),
}

impl From<Time> for BatchTime {
    fn from(time: Time) -> Self {
        Self::At(time)
    }
}

impl BatchTime {
    fn resolve(&self, now: &Time) -> Time {
        match self {
            Self::Now => now.clone(),
            Self::At(t) => t.clone(),
        }
    }
}

/// One source's signed assertion about the target on the same row.
#[derive(Clone, Debug)]
pub struct AssertionInput {
    pub by: ThingRef,
    /// Signed percentage from -100 to 100. Zero retracts this source's assertion.
    pub percent: i8,
    pub time: BatchTime,
}

/// A typed posit with a borrowed, nonempty set of (Thing, role) pairs.
/// Multiple rows may borrow the same appearance set.
#[derive(Clone, Debug)]
pub struct PositInput<'a> {
    pub appearances: &'a [(ThingRef, RoleRef)],
    pub value: LiteralValue,
    pub time: BatchTime,
    pub assertion: Option<AssertionInput>,
}

impl<'a> PositInput<'a> {
    pub fn new(
        appearances: &'a [(ThingRef, RoleRef)],
        value: impl Into<LiteralValue>,
        time: impl Into<BatchTime>,
    ) -> Self {
        Self {
            appearances,
            value: value.into(),
            time: time.into(),
            assertion: None,
        }
    }

    /// Attach an assertion. Repeat the target on another row for a second source.
    #[must_use]
    pub fn and_assert(mut self, by: ThingRef, percent: i8, time: impl Into<BatchTime>) -> Self {
        self.assertion = Some(AssertionInput {
            by,
            percent,
            time: time.into(),
        });
        self
    }
}

/// Settings for one typed append. The default returns counts without an identity vector.
#[derive(Clone, Debug, Default)]
pub struct InsertOptions {
    /// Override the shared clock for all occurrences of [`BatchTime::Now`].
    pub now: Option<Time>,
    pub return_identities: bool,
    pub timeout: Option<Duration>,
    pub cancellation: Option<CancellationToken>,
}

/// Canonical identities for one input row, including any previously stored posits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PositIdentities {
    pub target: ThingRef,
    pub assertion: Option<ThingRef>,
}

/// Counts describe the submitted rows and the total number of new physical posits.
#[derive(Debug)]
pub struct InsertResult {
    pub targets: usize,
    pub assertions: usize,
    /// New targets and assertions combined, after deduplication.
    pub inserted: usize,
    pub resolved_now: Time,
    /// Exactly one entry per input row when requested, in input order.
    pub identities: Option<Vec<PositIdentities>>,
}

/// Invalid input identifies its zero-based row. Other failures apply to the entire batch.
#[derive(Debug, thiserror::Error)]
pub enum InsertError {
    #[error("invalid posit at row {index}: {source}")]
    Row {
        index: usize,
        #[source]
        source: DatabaseError,
    },
    #[error(transparent)]
    Database(#[from] DatabaseError),
}

impl From<InsertError> for DatabaseError {
    fn from(error: InsertError) -> Self {
        match error {
            InsertError::Database(error) => error,
            row => Self::Parameter(row.to_string()),
        }
    }
}

impl Database {
    /// Qualify a numeric identity obtained from this database. The batch validates
    /// membership under the writer lock so a missing identity has a row index.
    pub fn thing_ref(&self, id: u64) -> ThingRef {
        ThingRef {
            store: self.store_uuid,
            id,
        }
    }

    /// Resolve a catalog name once, using the same NFC normalization as Traqula.
    pub fn role_ref(&self, name: &str) -> Result<RoleRef> {
        let role = self
            .read_view()
            .role(name)
            .ok_or_else(|| DatabaseError::UnknownRole(name.to_owned()))?;
        Ok(RoleRef(self.thing_ref(role.role())))
    }

    /// Append at most [`MAX_INSERT_ROWS`] targets and their optional assertions
    /// as one atomic command. An empty slice is a no-op.
    ///
    /// ```
    /// use positorium::{BatchTime::Now, Database, PositInput};
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let db = Database::memory()?;
    /// let keys = db.execute_one(
    ///     "add role item_key, reading;
    ///      add posit [{(+sensor, item_key)}, 1, @BOT], [{(+source, item_key)}, 2, @BOT];
    ///      search [{(?id, item_key)}, ?n, *] return ?id, ?n order by ?n;"
    /// )?;
    /// let sensor = db.thing_ref(keys.rows[0][0].as_str().parse()?);
    /// let source = db.thing_ref(keys.rows[1][0].as_str().parse()?);
    /// let set = [(sensor, db.role_ref("reading")?)];
    /// let row = PositInput::new(&set, 42, Now).and_assert(source, 90, Now);
    /// let result = db.insert_posits(&[row])?;
    /// assert_eq!(result.inserted, 2);
    /// # Ok(()) }
    /// ```
    pub fn insert_posits(
        &self,
        rows: &[PositInput<'_>],
    ) -> std::result::Result<InsertResult, InsertError> {
        self.insert_posits_with_options(rows, InsertOptions::default())
    }

    /// As [`Database::insert_posits`], with a fixed clock, cooperative cancellation
    /// or optional canonical identities. A commit in progress runs to completion.
    pub fn insert_posits_with_options(
        &self,
        rows: &[PositInput<'_>],
        options: InsertOptions,
    ) -> std::result::Result<InsertResult, InsertError> {
        if rows.len() > MAX_INSERT_ROWS {
            return Err(DatabaseError::ResourceLimit {
                resource: "typed insert rows",
                limit: MAX_INSERT_ROWS as u64,
            }
            .into());
        }
        let execution = ExecutionOptions {
            now: options.now,
            timeout: options.timeout,
            cancellation: options.cancellation,
            ..ExecutionOptions::default()
        }
        .resolve(self.store_id())?;
        execution.check()?;
        let now = &execution.metadata.resolved_now;
        let owner = Engine::new(self).acquire_owner(&execution)?;
        let mut current = ScriptView::new(self, Some(owner));
        let mut targets = Vec::with_capacity(rows.len());
        let mut assertions = Vec::new();
        {
            let generator = self
                .thing_generator
                .lock()
                .map_err(|e| DatabaseError::Lock(e.to_string()))?;
            let roles = self
                .role_keeper
                .lock()
                .map_err(|e| DatabaseError::Lock(e.to_string()))?;
            let catalog = Catalog {
                database: self,
                view: current.read(),
                generator: &generator,
                roles: &roles,
            };
            for (index, row) in rows.iter().enumerate() {
                execution.check()?;
                let (target, assertion) = catalog
                    .prepare(index, row, now)
                    .map_err(|source| InsertError::Row { index, source })?;
                targets.push(target);
                assertions.extend(assertion);
            }
        }

        execution.check()?;
        let mut staged = StagedPosits::default();
        let kept = self.stage_asserted(&mut staged, targets, &[], assertions)?;
        let identities = options.return_identities.then(|| {
            let mut ids: Vec<_> = kept
                .targets
                .iter()
                .map(|target| PositIdentities {
                    target: self.thing_ref(target.posit()),
                    assertion: None,
                })
                .collect();
            let asserted = ids
                .iter_mut()
                .zip(rows)
                .filter(|(_, row)| row.assertion.is_some());
            for ((id, _), assertion) in asserted.zip(&kept.assertions) {
                id.assertion = Some(self.thing_ref(assertion.posit()));
            }
            ids
        });
        let result = InsertResult {
            targets: kept.targets.len(),
            assertions: kept.assertions.len(),
            inserted: staged.len(),
            resolved_now: now.clone(),
            identities,
        };
        drop(kept);
        execution.check()?;
        self.publish_staged(current.write()?, Vec::new(), staged)?;
        Ok(result)
    }
}

// Hold the ordered writer and borrow the catalogs only during validation.
// Staging can then reserve identities without re-locking for each appearance.
struct Catalog<'a> {
    database: &'a Database,
    view: &'a ReadView,
    generator: &'a ThingGenerator,
    roles: &'a RoleKeeper,
}

impl Catalog<'_> {
    fn thing(&self, reference: ThingRef) -> Result<Thing> {
        check_reference(
            self.view,
            self.generator,
            ResultCellKind::Thing,
            reference.local_id(self.database)?,
        )
    }

    fn prepare(
        &self,
        index: usize,
        row: &PositInput<'_>,
        now: &Time,
    ) -> Result<(LiteralPositSpec, Option<LiteralAssertionSpec>)> {
        if row.appearances.is_empty() {
            return Err(DatabaseError::InvalidAppearanceSet(
                "an appearance set cannot be empty".into(),
            ));
        }
        let mut members = Vec::with_capacity(row.appearances.len());
        for &(reference, RoleRef(role)) in row.appearances {
            let id = role.local_id(self.database)?;
            let role = self
                .roles
                .lookup(&id)
                .ok_or_else(|| DatabaseError::UnknownRole(id.to_string()))?;
            members.push(Arc::new(Appearance::new(self.thing(reference)?, role)));
        }
        let target = (
            AppearanceSet::checked(members)?,
            row.literal(now)?,
            row.time.resolve(now),
        );
        let assertion = match &row.assertion {
            Some(a) => Some(LiteralAssertionSpec {
                target_index: index,
                positor: self.thing(a.by)?,
                certainty: LiteralValue::new(format!("{}%", a.percent), LiteralFamily::Certainty)
                    .map_err(DatabaseError::Parameter)?,
                time: a.time.resolve(now),
            }),
            None => None,
        };
        Ok((target, assertion))
    }
}

impl PositInput<'_> {
    // LiteralValue validates the token within its family. Check that the same
    // token would denote that family as a Traqula parameter (JSON can contain
    // bare numbers and strings, and time tokens can contain @NOW).
    fn literal(&self, now: &Time) -> Result<LiteralValue> {
        let token = self.value.token();
        if parameter_literal_family(token, now)? != self.value.family() {
            return Err(DatabaseError::Parameter(
                "literal family does not match its token".into(),
            ));
        }
        if token == "@NOW" {
            return LiteralValue::new(format!("'{now}'"), LiteralFamily::Time)
                .map_err(DatabaseError::Parameter);
        }
        Ok(self.value.clone())
    }
}
