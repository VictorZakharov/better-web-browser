//! The schema steps of an upgrade transaction.

use super::*;

impl Database {
    pub(super) fn remove_stores(&mut self, names: &[String]) -> Result<(), DbError> {
        for name in names {
            if self.stores.remove(name).is_none() {
                return Err(DbError::InvalidState("object store does not exist"));
            }
        }
        Ok(())
    }

    pub(super) fn create_stores(&mut self, definitions: &[StoreDefinition]) -> Result<(), DbError> {
        for definition in definitions {
            definition.validate()?;
            if self.stores.contains_key(&definition.name) {
                return Err(DbError::Constraint("object store already exists"));
            }
            self.stores.insert(
                definition.name.clone(),
                ObjectStore {
                    definition: definition.clone(),
                    next_key: 1,
                    records: Vec::new(),
                },
            );
        }
        Ok(())
    }

    /// Takes the index changes of the final schema. An empty schema changes nothing.
    pub(super) fn replace_indexes(
        &mut self,
        definitions: &[StoreDefinition],
    ) -> Result<(), DbError> {
        if definitions.is_empty() {
            return Ok(());
        }
        if definitions.len() != self.stores.len() {
            return Err(DbError::Data("incomplete object-store schema"));
        }
        for definition in definitions {
            definition.validate()?;
            let store = self
                .stores
                .get_mut(&definition.name)
                .ok_or(DbError::Data("object-store schema names do not match"))?;
            if store.definition.key_path != definition.key_path
                || store.definition.auto_increment != definition.auto_increment
            {
                return Err(DbError::Data("object-store key configuration changed"));
            }
            store.definition.indexes = definition.indexes.clone();
        }
        Ok(())
    }
}
