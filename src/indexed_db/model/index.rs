//! Secondary indexes derived from browser-owned structured-clone records.
//!
//! The small alpha profile quota makes on-demand ordered index views viable.
//! Persisting only definitions avoids stale secondary data after a crash and
//! keeps unique checks in the same atomic state transition as object-store writes.
mod extract;

use super::*;
use extract::keys_for_value;
use std::collections::BTreeSet;

#[derive(Clone)]
struct IndexEntry {
    key: Key,
    primary: Key,
    value: String,
}

/// The index that a request names, and its key range.
fn request_target(operation: &DbOperation) -> (&str, Option<&KeyRange>) {
    match operation {
        DbOperation::IndexGet { index, range, .. } => (index, Some(range)),
        DbOperation::IndexGetAll { index, range, .. }
        | DbOperation::IndexCount { index, range, .. }
        | DbOperation::IndexScan { index, range, .. } => (index, range.as_ref()),
        _ => unreachable!(),
    }
}

impl IndexDefinition {
    pub(super) fn validate(&self) -> Result<(), DbError> {
        if self.name.len() > MAX_NAME_BYTES {
            return Err(DbError::Quota);
        }
        match &self.key_path {
            IndexKeyPath::Single(path) => validate_path(path)?,
            IndexKeyPath::Compound(paths) => {
                if paths.is_empty() || self.multi_entry {
                    return Err(DbError::Data("invalid compound index key path"));
                }
                for path in paths {
                    validate_path(path)?;
                }
            }
        }
        Ok(())
    }
}

impl StoreDefinition {
    pub(super) fn validate(&self) -> Result<(), DbError> {
        validate_name(&self.name)?;
        if let Some(path) = &self.key_path
            && (path.len() > MAX_NAME_BYTES || path.split('.').any(|part| part.is_empty()))
        {
            return Err(DbError::Data("invalid key path"));
        }
        let mut names = BTreeSet::new();
        for index in &self.indexes {
            index.validate()?;
            if !names.insert(&index.name) {
                return Err(DbError::Constraint("index already exists"));
            }
        }
        Ok(())
    }
}

fn validate_path(path: &str) -> Result<(), DbError> {
    if path.len() > MAX_NAME_BYTES
        || path.split('.').any(|part| part.is_empty()) && !path.is_empty()
    {
        Err(DbError::Data("invalid index key path"))
    } else {
        Ok(())
    }
}

impl Database {
    pub(super) fn validate_indexes(&self) -> Result<(), DbError> {
        for store in self.stores.values() {
            store.validate_indexes()?;
        }
        Ok(())
    }
}

impl ObjectStore {
    pub(super) fn validate_indexes(&self) -> Result<(), DbError> {
        let mut names = BTreeSet::new();
        for index in &self.definition.indexes {
            index.validate()?;
            if !names.insert(&index.name) {
                return Err(DbError::Constraint("index name already exists"));
            }
            if !index.unique {
                continue;
            }
            let mut seen = BTreeSet::new();
            for record in &self.records {
                for key in keys_for_value(index, &record.value) {
                    if !seen.insert(key) {
                        return Err(DbError::Constraint("unique index key already exists"));
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn check_unique_index_values(
        &self,
        primary: &Key,
        value: &str,
    ) -> Result<(), DbError> {
        for index in self.definition.indexes.iter().filter(|index| index.unique) {
            let proposed = keys_for_value(index, value);
            for record in self.records.iter().filter(|record| &record.key != primary) {
                let existing = keys_for_value(index, &record.value);
                if proposed.iter().any(|key| existing.contains(key)) {
                    return Err(DbError::Constraint("unique index key already exists"));
                }
            }
        }
        Ok(())
    }

    fn index_entries(&self, name: &str) -> Result<Vec<IndexEntry>, DbError> {
        let index = self
            .definition
            .indexes
            .iter()
            .find(|index| index.name == name)
            .ok_or(DbError::InvalidState("index does not exist"))?;
        let mut entries = Vec::new();
        for record in &self.records {
            for key in keys_for_value(index, &record.value) {
                entries.push(IndexEntry {
                    key,
                    primary: record.key.clone(),
                    value: record.value.clone(),
                });
            }
        }
        entries.sort_by(|left, right| {
            left.key
                .cmp(&right.key)
                .then_with(|| left.primary.cmp(&right.primary))
        });
        Ok(entries)
    }

    pub(super) fn apply_index(&self, operation: &DbOperation) -> Result<DbResult, DbError> {
        let (name, range) = request_target(operation);
        if let Some(range) = range {
            range.validate()?;
        }
        let entries = self.index_entries(name)?;
        let matches = || {
            entries
                .iter()
                .filter(|entry| range.is_none_or(|range| range.contains(&entry.key)))
        };
        match operation {
            DbOperation::IndexGet { keys_only, .. } => {
                Ok(first_result(matches().next(), *keys_only))
            }
            DbOperation::IndexGetAll {
                limit, keys_only, ..
            } => {
                let values = matches().take(limit.map_or(usize::MAX, |count| count as usize));
                Ok(page_result(values, *keys_only))
            }
            DbOperation::IndexCount { .. } => Ok(DbResult::Count(matches().count() as u64)),
            DbOperation::IndexScan {
                after,
                after_primary,
                inclusive,
                skip,
                reverse,
                unique,
                keys_only,
                ..
            } => IndexCursor {
                after: after.as_ref(),
                after_primary: after_primary.as_ref(),
                inclusive: *inclusive,
                skip: *skip as usize,
                reverse: *reverse,
                unique: *unique,
                keys_only: *keys_only,
            }
            .read(&entries, range),
            _ => unreachable!(),
        }
    }
}

fn first_result(first: Option<&IndexEntry>, keys_only: bool) -> DbResult {
    if keys_only {
        DbResult::Keys(
            first
                .map(|entry| vec![entry.primary.clone()])
                .unwrap_or_default(),
        )
    } else {
        DbResult::Value(first.map(|entry| entry.value.clone()))
    }
}

fn page_result<'a>(entries: impl Iterator<Item = &'a IndexEntry>, keys_only: bool) -> DbResult {
    if keys_only {
        DbResult::Keys(entries.map(|entry| entry.primary.clone()).collect())
    } else {
        DbResult::Values(entries.map(|entry| entry.value.clone()).collect())
    }
}

/// A cursor request over the ordered entries of one index.
struct IndexCursor<'a> {
    after: Option<&'a Key>,
    after_primary: Option<&'a Key>,
    inclusive: bool,
    skip: usize,
    reverse: bool,
    unique: bool,
    keys_only: bool,
}

impl IndexCursor<'_> {
    fn read(&self, entries: &[IndexEntry], range: Option<&KeyRange>) -> Result<DbResult, DbError> {
        if let Some(after) = self.after {
            after.validate(0)?;
        }
        if let Some(primary) = self.after_primary {
            primary.validate(0)?;
        }
        let ordered: Box<dyn Iterator<Item = &IndexEntry>> = if self.reverse {
            Box::new(entries.iter().rev())
        } else {
            Box::new(entries.iter())
        };
        let mut previous_key = None;
        let entry = ordered
            .filter(|entry| range.is_none_or(|range| range.contains(&entry.key)))
            .filter(|entry| {
                if !self.unique {
                    return true;
                }
                if previous_key.as_ref() == Some(&entry.key) {
                    return false;
                }
                previous_key = Some(entry.key.clone());
                true
            })
            .filter(|entry| self.is_past(entry))
            .nth(self.skip);
        Ok(DbResult::Record(entry.map(|entry| CursorRecord {
            key: entry.key.clone(),
            primary_key: Some(entry.primary.clone()),
            value: (!self.keys_only).then(|| entry.value.clone()),
        })))
    }

    fn is_past(&self, entry: &IndexEntry) -> bool {
        self.after.is_none_or(|after| {
            let mut order = entry.key.cmp(after);
            if order.is_eq()
                && let Some(primary) = self.after_primary
            {
                order = entry.primary.cmp(primary);
            }
            let past = if self.reverse {
                order.is_lt()
            } else {
                order.is_gt()
            };
            past || (self.inclusive && order.is_eq())
        })
    }
}
