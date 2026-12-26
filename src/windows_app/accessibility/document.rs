//! Transactional browser-side validation of renderer semantic deltas.

use better_web_browser::limits::{MAX_ACCESSIBILITY_EDGES, MAX_ACCESSIBILITY_NODES};
use better_web_browser::renderer_protocol::{
    AccessibilityUpdate, DocumentId, DocumentNodeId, SemanticNode,
};
use std::collections::{HashMap, HashSet, hash_map::Entry};

pub(super) const DOCUMENT_PLATFORM_ID_BASE: u64 = 1 << 32;

#[derive(Clone)]
pub(in crate::windows_app) struct AccessibilityDocument {
    document: Option<DocumentId>,
    revision: u64,
    root: Option<DocumentNodeId>,
    focus: Option<DocumentNodeId>,
    nodes: HashMap<DocumentNodeId, SemanticNode>,
    platform_ids: HashMap<DocumentNodeId, u64>,
    document_ids: HashMap<u64, DocumentNodeId>,
    next_platform_id: u64,
}

impl Default for AccessibilityDocument {
    fn default() -> Self {
        Self {
            document: None,
            revision: 0,
            root: None,
            focus: None,
            nodes: HashMap::new(),
            platform_ids: HashMap::new(),
            document_ids: HashMap::new(),
            next_platform_id: DOCUMENT_PLATFORM_ID_BASE,
        }
    }
}

pub(in crate::windows_app) struct AppliedAccessibilityUpdate {
    pub(super) changed: Vec<DocumentNodeId>,
    pub(super) full: bool,
}

impl AccessibilityDocument {
    pub(in crate::windows_app) fn apply(
        &mut self,
        document: DocumentId,
        revision: u64,
        update: AccessibilityUpdate,
    ) -> Result<AppliedAccessibilityUpdate, String> {
        self.check_revision(document, revision)?;
        let new_document = self.document != Some(document);
        if update.is_unchanged() && (new_document || self.nodes.is_empty()) {
            // The renderer builds no tree until an assistive technology is active; see
            // `BrowserMessage::AccessibilityPolicy`. A new document still retires the old tree.
            let had_tree = self.clear();
            self.document = Some(document);
            self.revision = revision;
            return Ok(AppliedAccessibilityUpdate {
                changed: Vec::new(),
                full: had_tree,
            });
        }
        self.check_fullness(new_document, &update)?;
        let full = update.full;
        let mut next = self.stage(full, update.nodes.len());
        next.remove(&update.removed)?;
        let mut changed = next.add(update.nodes, &update.added, full)?;
        validate_tree(update.root, update.focus, &next.nodes)?;

        self.document = Some(document);
        self.revision = revision;
        self.root = Some(update.root);
        self.focus = Some(update.focus);
        self.nodes = next.nodes;
        self.platform_ids = next.platform_ids;
        self.document_ids = next.document_ids;
        self.next_platform_id = next.next_platform_id;
        changed.sort_by_key(|id| id.get());
        Ok(AppliedAccessibilityUpdate {
            changed,
            full: update.full || new_document,
        })
    }

    fn check_revision(&self, document: DocumentId, revision: u64) -> Result<(), String> {
        if revision == 0 {
            return Err("zero accessibility revision".into());
        }
        if self.document == Some(document) && revision <= self.revision {
            return Err("stale accessibility revision".into());
        }
        Ok(())
    }

    /// A document starts with one full tree and then sends only deltas.
    fn check_fullness(
        &self,
        new_document: bool,
        update: &AccessibilityUpdate,
    ) -> Result<(), String> {
        let started = !new_document && !self.nodes.is_empty();
        if !started && !update.full {
            return Err("accessibility delta arrived before its full tree".into());
        }
        if started && update.full {
            return Err("accessibility document sent a second full tree".into());
        }
        if started && update.root != self.root.unwrap() {
            return Err("accessibility document root changed".into());
        }
        Ok(())
    }

    /// Copies the tree for a delta, or starts an empty one.
    fn stage(&self, full: bool, nodes: usize) -> StagedNodes {
        if full {
            return StagedNodes {
                nodes: HashMap::with_capacity(nodes),
                platform_ids: HashMap::with_capacity(nodes),
                document_ids: HashMap::with_capacity(nodes),
                next_platform_id: DOCUMENT_PLATFORM_ID_BASE,
            };
        }
        StagedNodes {
            nodes: self.nodes.clone(),
            platform_ids: self.platform_ids.clone(),
            document_ids: self.document_ids.clone(),
            next_platform_id: self.next_platform_id,
        }
    }

    pub(in crate::windows_app) fn clear(&mut self) -> bool {
        let had_tree = !self.nodes.is_empty();
        *self = Self::default();
        had_tree
    }

    pub(in crate::windows_app) fn root(&self) -> Option<DocumentNodeId> {
        self.root
    }

    pub(in crate::windows_app) fn focus(&self) -> Option<DocumentNodeId> {
        self.focus
    }

    pub(in crate::windows_app) fn node(&self, id: DocumentNodeId) -> Option<&SemanticNode> {
        self.nodes.get(&id)
    }

    pub(in crate::windows_app) fn nodes(&self) -> impl Iterator<Item = &SemanticNode> {
        self.nodes.values()
    }

    pub(in crate::windows_app) fn platform_id(&self, id: DocumentNodeId) -> Option<u64> {
        self.platform_ids.get(&id).copied()
    }

    pub(in crate::windows_app) fn document_id_for_platform(
        &self,
        id: u64,
    ) -> Option<DocumentNodeId> {
        self.document_ids.get(&id).copied()
    }
}

/// The nodes of an update that is not yet known to be valid.
struct StagedNodes {
    nodes: HashMap<DocumentNodeId, SemanticNode>,
    platform_ids: HashMap<DocumentNodeId, u64>,
    document_ids: HashMap<u64, DocumentNodeId>,
    next_platform_id: u64,
}

impl StagedNodes {
    fn remove(&mut self, removed: &[DocumentNodeId]) -> Result<(), String> {
        for removed in removed {
            if self.nodes.remove(removed).is_none() {
                return Err("accessibility delta removed an unknown node".into());
            }
            if let Some(platform_id) = self.platform_ids.remove(removed) {
                self.document_ids.remove(&platform_id);
            }
        }
        Ok(())
    }

    /// Adds or replaces nodes and returns their identities.
    fn add(
        &mut self,
        nodes: Vec<SemanticNode>,
        added: &[DocumentNodeId],
        full: bool,
    ) -> Result<Vec<DocumentNodeId>, String> {
        let added = added.iter().copied().collect::<HashSet<_>>();
        let mut changed = Vec::with_capacity(nodes.len());
        for node in nodes {
            if !full && added.contains(&node.id) == self.nodes.contains_key(&node.id) {
                return Err("accessibility delta has an invalid new-node marker".into());
            }
            changed.push(node.id);
            if let Entry::Vacant(entry) = self.platform_ids.entry(node.id) {
                let platform_id = self.next_platform_id;
                self.next_platform_id = platform_id
                    .checked_add(1)
                    .ok_or("AccessKit document identity space exhausted")?;
                entry.insert(platform_id);
                self.document_ids.insert(platform_id, node.id);
            }
            self.nodes.insert(node.id, node);
        }
        Ok(changed)
    }
}

fn validate_tree(
    root: DocumentNodeId,
    focus: DocumentNodeId,
    nodes: &HashMap<DocumentNodeId, SemanticNode>,
) -> Result<(), String> {
    if nodes.is_empty()
        || nodes.len() > MAX_ACCESSIBILITY_NODES
        || !nodes.contains_key(&root)
        || !nodes.contains_key(&focus)
    {
        return Err("accessibility tree has an invalid root or focus".into());
    }
    let mut parents = HashMap::with_capacity(nodes.len().saturating_sub(1));
    let mut edges = 0_usize;
    for node in nodes.values() {
        edges = edges
            .checked_add(node.children.len())
            .ok_or_else(|| "accessibility edge count overflowed".to_string())?;
        if edges > MAX_ACCESSIBILITY_EDGES {
            return Err("accessibility tree exceeded its edge budget".into());
        }
        for child in &node.children {
            if !nodes.contains_key(child) || parents.insert(*child, node.id).is_some() {
                return Err("accessibility node has an invalid or duplicate parent".into());
            }
        }
    }
    if parents.contains_key(&root) {
        return Err("accessibility root has a parent".into());
    }
    let mut visited = HashSet::with_capacity(nodes.len());
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            return Err("accessibility tree contains a cycle".into());
        }
        stack.extend(nodes[&id].children.iter().copied());
    }
    if visited.len() != nodes.len() {
        return Err("accessibility tree contains unreachable nodes".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
