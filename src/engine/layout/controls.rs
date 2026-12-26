mod button;
mod spec;
use super::*;
pub(super) use spec::ControlFrame;

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    pub(super) fn collect_input(
        &self,
        node: &NodeRef,
        style: &ComputedStyle,
        output: &mut Vec<InlineAtom>,
        containing_block: InlineContainingBlock,
    ) {
        let Some((kind, value)) = input_control_data(node) else {
            return;
        };
        let select = (kind == ControlKind::Select).then(|| select_data(node));
        let default_width = match &select {
            Some(select) => select.preferred_width(style.font_size),
            None => default_control_width(node, kind, &value, style.font_size),
        };
        let content_width = resolve_replaced_length(
            node,
            "width",
            style.width.clone(),
            Some(containing_block.width),
            style.font_size,
        )
        .unwrap_or(default_width);
        let content_height = resolve_replaced_length(
            node,
            "height",
            style.height.clone(),
            containing_block.height,
            style.font_size,
        )
        .unwrap_or_else(|| default_control_content_height(node, &kind, style));
        let margin = style
            .margin
            .resolve(containing_block.width, style.font_size);
        let padding = style
            .padding
            .resolve(containing_block.width, style.font_size);
        let borders = style
            .border_width
            .resolve(containing_block.width, style.font_size);
        let (width, height) = if style.box_sizing == BoxSizing::BorderBox {
            (content_width, content_height)
        } else {
            let horizontal_insets = padding.horizontal() + borders.horizontal();
            let vertical_insets = padding.vertical() + borders.vertical();
            (
                content_width + horizontal_insets,
                content_height + vertical_insets,
            )
        };
        let frame = ControlFrame {
            rect: RectF {
                x: 0.0,
                y: 0.0,
                width,
                height,
            },
            borders,
            padding,
        };
        output.push(InlineAtom::Control {
            spec: Box::new(ControlSpec {
                rect: RectF::default(),
                ..self.control_spec(node, style, (kind, value), select, frame)
            }),
            width: width + margin.horizontal(),
            height: height + margin.vertical(),
            inset_x: margin.left,
            inset_y: margin.top,
            control_width: width,
            control_height: height,
            opacity: style.opacity,
        });
    }
}

/// The content width of a control other than a `select` when none is specified.
fn default_control_width(node: &NodeRef, kind: ControlKind, value: &str, font_size: f32) -> f32 {
    let columns = match kind {
        _ if kind.is_checkable() => return 13.0,
        ControlKind::Submit | ControlKind::Button | ControlKind::Reset | ControlKind::File => {
            let label = input_control_label(node, kind, value);
            let minimum = if kind == ControlKind::File {
                180.0
            } else {
                70.0
            };
            return (label.chars().count().min(50) as f32 * font_size * 0.58 + 22.0).max(minimum);
        }
        ControlKind::TextArea => "cols",
        _ => "size",
    };
    node.attr(columns)
        .and_then(|columns| columns.parse::<f32>().ok())
        .map(|columns| columns * font_size * 0.55 + 16.0)
        .unwrap_or(180.0)
}
