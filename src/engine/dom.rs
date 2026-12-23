//! DOM facade: stable node identity, mutations, document queries, and HTML tree construction.
mod budget;
mod cloning;
pub(crate) mod document;
pub(crate) mod incremental;
mod mutation;
pub(crate) mod node;
mod node_lookup;
mod shadow;
pub use document::{Dom, parse, parse_with_scripting};
pub use node::{Descendants, ElementData, Node, NodeData, NodeId, NodeRef, ShadowRootMode};
#[cfg(test)]
mod tests;
