//! CSS display roles shared by computed styles and box-tree construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    None,
    Contents,
    Block,
    FlowRoot,
    Inline,
    InlineBlock,
    InlineFlex,
    Flex,
    Grid,
    Table,
    InlineTable,
    TableRow,
    TableCell,
    TableCaption,
    TableRowGroup,
    TableHeaderGroup,
    TableFooterGroup,
    TableColumn,
    TableColumnGroup,
}

impl Display {
    pub(crate) const fn is_table(self) -> bool {
        matches!(self, Self::Table | Self::InlineTable)
    }

    pub(crate) const fn css_keyword(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Contents => "contents",
            Self::Block => "block",
            Self::FlowRoot => "flow-root",
            Self::Inline => "inline",
            Self::InlineBlock => "inline-block",
            Self::InlineFlex => "inline-flex",
            Self::Flex => "flex",
            Self::Grid => "grid",
            Self::Table => "table",
            Self::InlineTable => "inline-table",
            Self::TableRow => "table-row",
            Self::TableCell => "table-cell",
            Self::TableCaption => "table-caption",
            Self::TableRowGroup => "table-row-group",
            Self::TableHeaderGroup => "table-header-group",
            Self::TableFooterGroup => "table-footer-group",
            Self::TableColumn => "table-column",
            Self::TableColumnGroup => "table-column-group",
        }
    }
}

/// A `display` value, with the box it generates.
pub(crate) struct DisplayKeyword {
    text: &'static str,
    pub(crate) display: Display,
    /// The legacy WebKit box model is not the modern flexbox model. Treating it as modern flex
    /// drops anonymous text children in our flex layout (notably YouTube's watch title). Block
    /// flow is the safer compatibility fallback until the legacy algorithm is implemented; sites
    /// that provide a later `flex` value still select the modern flex layout through the normal
    /// cascade. The authored legacy value is recorded separately so `-webkit-line-clamp`
    /// activation can distinguish it from an ordinary block.
    pub(crate) legacy_webkit_box: bool,
    /// Whether `CSS.supports()` claims the value.
    pub(crate) complete: bool,
}

impl DisplayKeyword {
    pub(crate) fn find(value: &str) -> Option<&'static Self> {
        KEYWORDS.iter().find(|keyword| keyword.text == value)
    }

    const fn new(text: &'static str, display: Display) -> Self {
        Self {
            text,
            display,
            legacy_webkit_box: false,
            complete: true,
        }
    }

    const fn incomplete(mut self) -> Self {
        self.complete = false;
        self
    }

    const fn legacy_webkit_box(mut self) -> Self {
        self.legacy_webkit_box = true;
        self
    }
}

const KEYWORDS: [DisplayKeyword; 37] = [
    DisplayKeyword::new("none", Display::None),
    DisplayKeyword::new("contents", Display::Contents),
    DisplayKeyword::new("block", Display::Block),
    DisplayKeyword::new("flow", Display::Block),
    DisplayKeyword::new("block flow", Display::Block),
    DisplayKeyword::new("flow block", Display::Block),
    DisplayKeyword::new("inline", Display::Inline),
    DisplayKeyword::new("inline flow", Display::Inline),
    DisplayKeyword::new("flow inline", Display::Inline),
    DisplayKeyword::new("flow-root", Display::FlowRoot),
    DisplayKeyword::new("block flow-root", Display::FlowRoot),
    DisplayKeyword::new("flow-root block", Display::FlowRoot),
    DisplayKeyword::new("inline flow-root", Display::InlineBlock),
    DisplayKeyword::new("flow-root inline", Display::InlineBlock),
    DisplayKeyword::new("inline-block", Display::InlineBlock),
    DisplayKeyword::new("inline-box", Display::InlineBlock).incomplete(),
    DisplayKeyword::new("inline-flex", Display::InlineFlex),
    DisplayKeyword::new("-webkit-inline-flex", Display::InlineFlex),
    DisplayKeyword::new("inline flex", Display::InlineFlex),
    DisplayKeyword::new("flex inline", Display::InlineFlex),
    DisplayKeyword::new("flex", Display::Flex),
    DisplayKeyword::new("-webkit-flex", Display::Flex),
    DisplayKeyword::new("block flex", Display::Flex),
    DisplayKeyword::new("flex block", Display::Flex),
    DisplayKeyword::new("-webkit-box", Display::Block).legacy_webkit_box(),
    DisplayKeyword::new("grid", Display::Grid),
    DisplayKeyword::new("-ms-grid", Display::Grid),
    DisplayKeyword::new("table", Display::Table),
    DisplayKeyword::new("inline-table", Display::InlineTable).incomplete(),
    DisplayKeyword::new("table-row", Display::TableRow),
    DisplayKeyword::new("table-cell", Display::TableCell),
    DisplayKeyword::new("table-caption", Display::TableCaption).incomplete(),
    DisplayKeyword::new("table-row-group", Display::TableRowGroup).incomplete(),
    DisplayKeyword::new("table-header-group", Display::TableHeaderGroup).incomplete(),
    DisplayKeyword::new("table-footer-group", Display::TableFooterGroup).incomplete(),
    DisplayKeyword::new("table-column", Display::TableColumn).incomplete(),
    DisplayKeyword::new("table-column-group", Display::TableColumnGroup).incomplete(),
];
