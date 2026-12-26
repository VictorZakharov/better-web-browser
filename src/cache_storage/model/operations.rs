//! The steps of each cache command. A change answers with its result and whether it changed
//! anything.

use super::*;

pub(super) fn open(
    caches: &mut Vec<NamedCache>,
    name: String,
) -> Result<(Value, bool), CacheError> {
    validate_name(&name)?;
    if caches.iter().any(|cache| cache.name == name) {
        return Ok((json!(null), false));
    }
    caches.push(NamedCache {
        name,
        entries: Vec::new(),
    });
    Ok((json!(null), true))
}

pub(super) fn delete_cache(caches: &mut Vec<NamedCache>, name: &str) -> (Value, bool) {
    let previous = caches.len();
    caches.retain(|cache| cache.name != name);
    let changed = previous != caches.len();
    (json!(changed), changed)
}

/// Searches one cache, or all of them in creation order when no name is given.
pub(super) fn find(
    caches: &[NamedCache],
    name: Option<&str>,
    request: &CacheRequest,
    options: CacheQueryOptions,
) -> Value {
    let found = caches
        .iter()
        .filter(|cache| name.is_none_or(|name| name == cache.name))
        .flat_map(|cache| &cache.entries)
        .find(|entry| matches_entry(request, entry, options));
    json!(found.map(|entry| &entry.response))
}

/// The entries of one cache that match a request, or all of them without a request.
pub(super) fn select<'a>(
    caches: &'a [NamedCache],
    name: &str,
    request: Option<&'a CacheRequest>,
    options: CacheQueryOptions,
) -> impl Iterator<Item = &'a CacheEntry> {
    caches
        .iter()
        .find(|cache| cache.name == name)
        .into_iter()
        .flat_map(|cache| &cache.entries)
        .filter(move |entry| request.is_none_or(|request| matches_entry(request, entry, options)))
}

pub(super) fn put(
    caches: &mut [NamedCache],
    name: &str,
    entries: Vec<CacheEntry>,
) -> Result<(Value, bool), CacheError> {
    validate_name(name)?;
    if entries.is_empty() {
        return Ok((json!(null), false));
    }
    for entry in &entries {
        validate_entry(entry)?;
    }
    for (index, entry) in entries.iter().enumerate() {
        if entries[..index]
            .iter()
            .any(|previous| matches_entry(&entry.request, previous, CacheQueryOptions::default()))
        {
            return Err(CacheError::Duplicate);
        }
    }
    let cache = caches
        .iter_mut()
        .find(|cache| cache.name == name)
        .ok_or(CacheError::InvalidRequest)?;
    for entry in entries {
        cache
            .entries
            .retain(|stored| !matches_entry(&entry.request, stored, CacheQueryOptions::default()));
        cache.entries.push(entry);
    }
    Ok((json!(null), true))
}

pub(super) fn delete_entry(
    caches: &mut [NamedCache],
    name: &str,
    request: &CacheRequest,
    options: CacheQueryOptions,
) -> (Value, bool) {
    let Some(cache) = caches.iter_mut().find(|cache| cache.name == name) else {
        return (json!(false), false);
    };
    let previous = cache.entries.len();
    cache
        .entries
        .retain(|entry| !matches_entry(request, entry, options));
    let changed = previous != cache.entries.len();
    (json!(changed), changed)
}
