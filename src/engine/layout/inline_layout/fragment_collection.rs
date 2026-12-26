//! Capture fragment geometry during the same traversal that positions paint atoms.
use super::*;
use fragments::{SourceUnit, TextFragment, union};
use std::sync::Arc;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(in crate::engine::layout) fn record_atom_fragments(
        &mut self,
        measured: &MeasuredAtom<'_>,
        x: f32,
        y: f32,
        height: f32,
        line: u64,
    ) {
        if !self.retain_fragments {
            return;
        }
        let rect = RectF {
            x,
            y,
            width: measured.width,
            height,
        };
        match measured.atom {
            InlineAtom::Text { .. } => self.record_text_fragments(measured, rect, line),
            InlineAtom::BlockBox { node, .. } => {
                self.record_inline_ancestors(node.id(), rect, y, height, line)
            }
            InlineAtom::Image { node_id, .. } => {
                self.record_inline_ancestors(*node_id, rect, y, height, line)
            }
            InlineAtom::InlineBox {
                node_id: Some(id),
                children,
                ..
            } => {
                self.record_inline_ancestors(*id, rect, y, height, line);
                if children.is_empty() {
                    self.record_inline_box(*id, rect, y, height, line);
                }
            }
            _ => {}
        }
    }

    /// `slot` is as wide as the text and as high as its line.
    fn record_text_fragments(&mut self, measured: &MeasuredAtom<'_>, slot: RectF, line: u64) {
        let InlineAtom::Text {
            text: original,
            font,
            source_units,
            source_node,
            ..
        } = measured.atom
        else {
            return;
        };
        let text = measured.text.unwrap_or_default();
        if text.is_empty() {
            return;
        }
        let geometry = self.measurer.text_geometry(text, font);
        let text_y = slot.y
            + (slot.height - measured.height).max(0.0) / 2.0
            + (measured.height - measured.content_height) / 2.0;
        let skipped = original[..original.len() - text.len()]
            .encode_utf16()
            .count();
        let mut owners = Vec::new();
        for cluster in geometry.clusters.iter() {
            let units = skipped + cluster.start as usize..skipped + cluster.end as usize;
            let Some((id, mut retained)) = source_units
                .get(units)
                .and_then(|units| source_cluster(cluster, units))
            else {
                continue;
            };
            retained.rect.x += slot.x;
            retained.rect.y += text_y;
            include_owner(&mut owners, id, retained.rect);
            self.push_text_cluster(id, line, retained);
        }
        // Generated text has no Range source, but still contributes to its inline box.
        if owners.is_empty()
            && let Some(id) = source_node
        {
            owners.push((
                *id,
                RectF {
                    x: slot.x,
                    y: text_y,
                    width: measured.width,
                    height: geometry.bounds.height,
                },
            ));
        }
        for (id, rect) in owners {
            self.record_inline_ancestors(id, rect, slot.y, slot.height, line);
        }
    }

    fn push_text_cluster(&mut self, id: NodeId, line: u64, cluster: TextCluster) {
        let fragments = Arc::make_mut(
            Arc::make_mut(&mut self.output.fragments)
                .text
                .entry(id)
                .or_default(),
        );
        if fragments.last().is_none_or(|f| f.line != line) {
            fragments.push(TextFragment {
                line,
                clusters: Vec::new(),
            });
        }
        fragments.last_mut().unwrap().clusters.push(cluster);
    }

    fn record_inline_ancestors(&mut self, id: NodeId, rect: RectF, y: f32, height: f32, line: u64) {
        let Some(node) = self.styles.node(id) else {
            return;
        };
        let mut parent = self.styles.parent(&node);
        while let Some(node) = parent {
            if self.styles.get(&node).display != Display::Inline {
                break;
            }
            self.record_inline_box(node.id(), rect, y, height, line);
            parent = self.styles.parent(&node);
        }
    }

    fn record_inline_box(&mut self, id: NodeId, rect: RectF, y: f32, height: f32, line: u64) {
        let Some(node) = self.styles.node(id) else {
            return;
        };
        let style = self.styles.get(&node);
        let font = FontSpec::from_style(style);
        // Inline boxes use their own font's ascent/descent, not a tall child's union.
        let geometry = self.measurer.text_geometry(" ", &font);
        let band = geometry.bounds;
        let measured_height = geometry.layout_height;
        let box_y = y
            + (height - style.line_height).max(0.0) / 2.0
            + (style.line_height - measured_height) / 2.0
            + band.y;
        Arc::make_mut(&mut self.output.fragments).push_inline(
            id,
            line,
            RectF {
                x: rect.x,
                y: box_y,
                width: rect.width,
                height: band.height,
            },
        );
    }
}

/// The cluster in the coordinates of the DOM text that `units` came from, and its text node.
fn source_cluster(cluster: &TextCluster, units: &[SourceUnit]) -> Option<(NodeId, TextCluster)> {
    let id = units.first()?.node?;
    let mut retained = cluster.clone();
    retained.start = units.iter().map(|u| u.start).min()?;
    retained.end = units.iter().map(|u| u.end).max()?;
    Some((id, retained))
}

fn include_owner(owners: &mut Vec<(NodeId, RectF)>, id: NodeId, cluster: RectF) {
    if let Some((_, rect)) = owners.iter_mut().find(|(owner, _)| *owner == id) {
        *rect = union(*rect, cluster);
    } else {
        owners.push((id, cluster));
    }
}
