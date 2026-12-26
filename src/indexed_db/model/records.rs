//! Ordered object-store records and transaction operations.
use super::*;

impl Database {
    pub(super) fn info(&self) -> DatabaseInfo {
        DatabaseInfo {
            version: self.version,
            stores: self
                .stores
                .values()
                .map(|store| store.definition.clone())
                .collect(),
        }
    }

    pub(super) fn apply(
        &mut self,
        mode: TransactionMode,
        operations: &[DbOperation],
    ) -> Result<Vec<DbResult>, DbError> {
        operations
            .iter()
            .map(|operation| {
                let (name, writable) = match operation {
                    DbOperation::Put { store, .. } => (store, true),
                    DbOperation::Get { store, .. } => (store, false),
                    DbOperation::GetAll { store, .. } => (store, false),
                    DbOperation::Scan { store, .. } => (store, false),
                    DbOperation::Delete { store, .. } => (store, true),
                    DbOperation::DeleteRange { store, .. } => (store, true),
                    DbOperation::Clear { store } => (store, true),
                    DbOperation::Count { store, .. } => (store, false),
                    DbOperation::IndexGet { store, .. }
                    | DbOperation::IndexGetAll { store, .. }
                    | DbOperation::IndexCount { store, .. }
                    | DbOperation::IndexScan { store, .. } => (store, false),
                };
                if writable && mode == TransactionMode::ReadOnly {
                    return Err(DbError::ReadOnly);
                }
                let store = self
                    .stores
                    .get_mut(name)
                    .ok_or(DbError::InvalidState("object store does not exist"))?;
                store.apply(operation)
            })
            .collect()
    }
}

impl ObjectStore {
    fn locate(&self, key: &Key) -> Result<usize, usize> {
        self.records.binary_search_by(|record| record.key.cmp(key))
    }

    fn apply(&mut self, operation: &DbOperation) -> Result<DbResult, DbError> {
        match operation {
            DbOperation::Put {
                key,
                value,
                overwrite,
                ..
            } => self.put(key.as_ref(), value, *overwrite),
            DbOperation::Delete { key, .. } => {
                key.validate(0)?;
                if let Ok(index) = self.locate(key) {
                    self.records.remove(index);
                }
                Ok(DbResult::Unit)
            }
            DbOperation::DeleteRange { range, .. } => {
                range.validate()?;
                self.records.retain(|record| !range.contains(&record.key));
                Ok(DbResult::Unit)
            }
            DbOperation::Clear { .. } => {
                self.records.clear();
                Ok(DbResult::Unit)
            }
            DbOperation::Get { .. }
            | DbOperation::GetAll { .. }
            | DbOperation::Scan { .. }
            | DbOperation::Count { .. } => self.read(operation),
            DbOperation::IndexGet { .. }
            | DbOperation::IndexGetAll { .. }
            | DbOperation::IndexCount { .. }
            | DbOperation::IndexScan { .. } => self.apply_index(operation),
        }
    }

    fn read(&self, operation: &DbOperation) -> Result<DbResult, DbError> {
        match operation {
            DbOperation::Get { key, .. } => {
                key.validate(0)?;
                Ok(DbResult::Value(
                    self.locate(key)
                        .ok()
                        .map(|index| self.records[index].value.clone()),
                ))
            }
            DbOperation::GetAll {
                range,
                limit,
                keys_only,
                ..
            } => self.get_all(range.as_ref(), *limit, *keys_only),
            DbOperation::Scan {
                range,
                after,
                inclusive,
                skip,
                reverse,
                keys_only,
                ..
            } => {
                let position = ScanPosition {
                    after: after.as_ref(),
                    inclusive: *inclusive,
                    reverse: *reverse,
                };
                self.scan(range.as_ref(), position, *skip as usize, *keys_only)
            }
            DbOperation::Count { range, .. } => {
                Ok(DbResult::Count(self.within(range.as_ref())?.count() as u64))
            }
            _ => unreachable!("only reads are dispatched here"),
        }
    }

    fn put(
        &mut self,
        key: Option<&Key>,
        value: &str,
        overwrite: bool,
    ) -> Result<DbResult, DbError> {
        if value.len() > MAX_ORIGIN_BYTES {
            return Err(DbError::Quota);
        }
        let (key, generated) = self.record_key(key)?;
        key.validate(0)?;
        let stored_value = match &self.definition.key_path {
            Some(path) if generated => super::inline_key::inject(value, path, &key)?,
            _ => value.to_owned(),
        };
        self.check_unique_index_values(&key, &stored_value)?;
        if let Key::Number(number) = &key
            && self.definition.auto_increment
            && *number >= self.next_key as f64
            && *number < 9_007_199_254_740_992.0
        {
            self.next_key = number.floor() as u64 + 1;
        }
        match self.locate(&key) {
            Ok(_) if !overwrite => {
                return Err(DbError::Constraint("record already exists"));
            }
            Ok(index) => self.records[index].value = stored_value,
            Err(index) => self.records.insert(
                index,
                Record {
                    key: key.clone(),
                    value: stored_value,
                },
            ),
        }
        Ok(DbResult::Key(key))
    }

    /// Returns the given key, or generates one for an auto-increment store.
    fn record_key(&mut self, key: Option<&Key>) -> Result<(Key, bool), DbError> {
        match key {
            Some(key) => Ok((key.clone(), false)),
            None if self.definition.auto_increment => {
                let key = Key::Number(self.next_key as f64);
                self.next_key = self.next_key.checked_add(1).ok_or(DbError::Quota)?;
                Ok((key, true))
            }
            None => Err(DbError::Data("record has no key")),
        }
    }

    fn within<'a>(
        &'a self,
        range: Option<&'a KeyRange>,
    ) -> Result<impl Iterator<Item = &'a Record> + use<'a>, DbError> {
        if let Some(range) = range {
            range.validate()?;
        }
        Ok(self
            .records
            .iter()
            .filter(move |record| range.is_none_or(|range| range.contains(&record.key))))
    }

    fn get_all(
        &self,
        range: Option<&KeyRange>,
        limit: Option<u32>,
        keys_only: bool,
    ) -> Result<DbResult, DbError> {
        let records = self
            .within(range)?
            .take(limit.map_or(usize::MAX, |limit| limit as usize));
        if keys_only {
            Ok(DbResult::Keys(
                records.map(|record| record.key.clone()).collect(),
            ))
        } else {
            Ok(DbResult::Values(
                records.map(|record| record.value.clone()).collect(),
            ))
        }
    }

    fn scan(
        &self,
        range: Option<&KeyRange>,
        position: ScanPosition<'_>,
        skip: usize,
        keys_only: bool,
    ) -> Result<DbResult, DbError> {
        if let Some(range) = range {
            range.validate()?;
        }
        if let Some(after) = position.after {
            after.validate(0)?;
        }
        let records: Box<dyn Iterator<Item = &Record> + '_> = if position.reverse {
            Box::new(self.records.iter().rev())
        } else {
            Box::new(self.records.iter())
        };
        let record = records
            .filter(|record| {
                range.is_none_or(|range| range.contains(&record.key))
                    && position.is_past(&record.key)
            })
            .nth(skip);
        Ok(DbResult::Record(record.map(|record| CursorRecord {
            key: record.key.clone(),
            primary_key: None,
            value: (!keys_only).then(|| record.value.clone()),
        })))
    }
}

/// Where a cursor continues, in its own direction.
struct ScanPosition<'a> {
    after: Option<&'a Key>,
    inclusive: bool,
    reverse: bool,
}

impl ScanPosition<'_> {
    fn is_past(&self, key: &Key) -> bool {
        self.after.is_none_or(|after| {
            let order = key.cmp(after);
            let past = if self.reverse {
                order.is_lt()
            } else {
                order.is_gt()
            };
            past || (self.inclusive && order.is_eq())
        })
    }
}
