//! Finds the trees that have left their document, so the node registry can let go of them.
//! See docs/detached-node-collection.md.
use super::*;

/// Smaller registries are never searched.
const FIRST_SWEEP: usize = 20_000;
/// Nodes that must be added before the next search.
const SWEEP_GROWTH: usize = 10_000;

/// These can receive an event or keep working without a wrapper that script can reach.
const ACTIVE_TAGS: [&str; 16] = [
    "audio", "canvas", "embed", "frame", "iframe", "image", "img", "input", "link", "object",
    "picture", "script", "source", "style", "track", "video",
];

pub(in crate::engine::script) struct DetachedTrees {
    next_sweep: usize,
    next_tree: u32,
    /// The nodes of each tree whose wrappers the bootstrap no longer holds.
    released: HashMap<u32, Vec<NodeId>>,
    tree_of: HashMap<NodeId, u32>,
}

impl Default for DetachedTrees {
    fn default() -> Self {
        Self {
            next_sweep: FIRST_SWEEP,
            next_tree: 1,
            released: HashMap::new(),
            tree_of: HashMap::new(),
        }
    }
}

impl DetachedTrees {
    pub(in crate::engine::script) fn tree_of(&self, node: NodeId) -> u32 {
        self.tree_of.get(&node).copied().unwrap_or(0)
    }

    /// The bootstrap holds the wrappers of this tree again.
    pub(in crate::engine::script) fn retain(&mut self, tree: u32) {
        for node in self.released.remove(&tree).into_iter().flatten() {
            self.tree_of.remove(&node);
        }
    }

    fn release(&mut self, nodes: Vec<NodeId>) -> u32 {
        let tree = self.next_tree;
        self.next_tree = self.next_tree.saturating_add(1);
        self.tree_of.extend(nodes.iter().map(|node| (*node, tree)));
        self.released.insert(tree, nodes);
        tree
    }
}

/// What the bootstrap and the wrapper table have to forget.
#[derive(Default)]
pub(in crate::engine::script) struct Sweep {
    /// "tree,node,node;tree,node": wrappers to hold weakly from now on.
    pub(in crate::engine::script) released: String,
    pub(in crate::engine::script) released_nodes: usize,
    /// "tree,tree": released trees that have been dropped.
    pub(in crate::engine::script) gone: String,
    pub(in crate::engine::script) dropped: Vec<NodeId>,
}

impl HostState {
    pub(in crate::engine::script) fn detached_sweep_due(&self) -> bool {
        self.nodes.len() >= self.detached_trees.next_sweep
    }

    /// Drops detached trees without a live wrapper, and names the others for release.
    pub(in crate::engine::script) fn sweep_detached_trees(
        &mut self,
        is_live: impl Fn(NodeId) -> bool,
    ) -> Sweep {
        let mut sweep = Sweep::default();
        for tree in self.detached_tree_nodes() {
            if tree.iter().any(may_act_alone) {
                continue;
            }
            let live: Vec<_> = tree.iter().filter(|node| is_live(node.id())).collect();
            if live.is_empty() {
                self.drop_tree(&tree, &mut sweep);
            } else {
                self.release_tree(&tree, &live, &mut sweep);
            }
        }
        self.detached_trees.next_sweep = FIRST_SWEEP.max(self.nodes.len() + SWEEP_GROWTH);
        sweep
    }

    fn detached_tree_nodes(&self) -> Vec<Vec<NodeRef>> {
        let mut seen = HashSet::new();
        // A template does not lead back from its contents, so contents wait for their template.
        let mut contents = HashSet::new();
        for node in self.nodes.values() {
            if matches!(node.data, NodeData::Document) && !seen.contains(&node.id()) {
                walk_tree(node, |member| _ = seen.insert(member.id()));
            }
            contents.extend(template_contents(node).map(|contents| contents.id()));
        }
        let mut trees = Vec::new();
        for node in self.nodes.values() {
            if seen.contains(&node.id()) {
                continue;
            }
            let root = Node::shadow_including_root(node);
            if matches!(root.data, NodeData::Document) || contents.contains(&root.id()) {
                continue;
            }
            let mut tree = Vec::new();
            walk_tree(&root, |member| {
                seen.insert(member.id());
                tree.push(member.clone());
            });
            trees.push(tree);
        }
        trees
    }

    fn release_tree(&mut self, tree: &[NodeRef], live: &[&NodeRef], sweep: &mut Sweep) {
        let known = self.detached_trees.tree_of(live[0].id());
        if known != 0
            && live
                .iter()
                .all(|node| self.detached_trees.tree_of(node.id()) == known)
        {
            return;
        }
        // A wrapper of another realm may belong to a node that this registry never had.
        let Some(ids) = live
            .iter()
            .map(|node| self.node_ids.get(&node.id()).copied())
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let id = self
            .detached_trees
            .release(tree.iter().map(|node| node.id()).collect());
        push_separated(&mut sweep.released, ';', id);
        for node in ids {
            push_separated(&mut sweep.released, ',', node);
        }
        sweep.released_nodes += tree.len();
    }

    fn drop_tree(&mut self, tree: &[NodeRef], sweep: &mut Sweep) {
        let mut documents = self.documents.borrow_mut();
        for node in tree {
            let id = node.id();
            let released = self.detached_trees.tree_of(id);
            if released != 0 {
                self.detached_trees.retain(released);
                push_separated(&mut sweep.gone, ',', released);
            }
            if let Some(registered) = self.node_ids.remove(&id) {
                self.nodes.remove(&registered);
            }
            // An adopted node still needs its owner if the engine brings it back.
            if documents.owner_documents.get(&id) == Some(&id.document()) {
                documents.owner_documents.remove(&id);
            }
            sweep.dropped.push(id);
        }
    }
}

fn push_separated(text: &mut String, separator: char, value: u32) {
    if !text.is_empty() {
        text.push(separator);
    }
    text.push_str(&value.to_string());
}

fn may_act_alone(node: &NodeRef) -> bool {
    node.tag_name()
        .is_some_and(|tag| ACTIVE_TAGS.contains(&tag))
}

fn template_contents(node: &NodeRef) -> Option<NodeRef> {
    node.element()
        .and_then(|element| element.template_contents.borrow().clone())
}

/// Children, shadow trees and template contents.
fn walk_tree(root: &NodeRef, mut visit: impl FnMut(&NodeRef)) {
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        visit(&node);
        stack.extend(node.children.borrow().iter().cloned());
        stack.extend(node.shadow_root());
        stack.extend(template_contents(&node));
    }
}
