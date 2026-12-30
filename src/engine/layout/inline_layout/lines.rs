//! Breaks an inline formatting context into lines around its floats.
use super::*;
use inline_truncate::LinePlacement;
use word_breaks::BreakableWord;

/// A formatting context being filled: the area it has and the line that is still open.
struct LineFlow<'a> {
    x: f32,
    y: f32,
    width: f32,
    policy: TruncationPolicy,
    format: LineFormat,
    default_line_height: f32,
    line: Vec<MeasuredAtom<'a>>,
    line_width: f32,
    line_height: f32,
    /// The band between floats that the open line stands in.
    line_x: f32,
    available: f32,
    deferred_floats: Vec<NodeRef>,
}

impl<'a> LineFlow<'a> {
    fn push(&mut self, measured: MeasuredAtom<'a>) {
        self.line_width += measured.width;
        self.line_height = self.line_height.max(measured.height);
        self.line.push(measured);
    }
}

impl<M: TextMeasurer> LayoutEngine<'_, M> {
    /// Lays out one inline formatting context. `clamp` carries the shared line
    /// budget across the several flushes of a block container; single-call
    /// sites pass `None` and receive an ephemeral budget. `more_follows` tells
    /// the final flush whether content continues outside this atom run (a
    /// following float or block child), which an in-run lookahead cannot see.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine::layout) fn layout_inline_atoms(
        &mut self,
        atoms: &[InlineAtom],
        x: f32,
        y: f32,
        width: f32,
        style: &ComputedStyle,
        clamp: &mut Option<ClampState>,
        more_follows: bool,
    ) -> f32 {
        let transformed = text_transform::apply(atoms);
        let atoms = transformed.as_ref();
        self.begin_inline_measurement_context();
        let policy = TruncationPolicy::for_style(style);
        let format = self.line_format(style);
        let default_line_height = self.used_line_height(style);
        let mut ephemeral = ClampState::fresh(&policy);
        let clamp: &mut Option<ClampState> = if clamp.is_some() {
            clamp
        } else {
            &mut ephemeral
        };
        let runs = self.unbreakable_run_widths(atoms, width);
        let (line_x, available) = self.floats.band(x, y, width, default_line_height);
        let mut flow = LineFlow {
            x,
            y,
            width,
            policy,
            format,
            default_line_height,
            line: Vec::new(),
            line_width: 0.0,
            line_height: 0.0,
            line_x,
            available,
            deferred_floats: Vec::new(),
        };
        for (index, atom) in atoms.iter().enumerate() {
            let clamped = clamp.as_ref().is_some_and(|state| state.finished);
            match atom {
                InlineAtom::Float { node } => self.flow_float(&mut flow, node, clamped),
                _ if clamped => {}
                InlineAtom::Break => {
                    let more = more_follows
                        || atoms[index + 1..]
                            .iter()
                            .any(|atom| !matches!(atom, InlineAtom::Break));
                    self.break_line(&mut flow, clamp, more);
                }
                _ => self.flow_atom(&mut flow, clamp, atoms, index, &runs),
            }
        }
        if !flow.line.is_empty() && !clamp.as_ref().is_some_and(|state| state.finished) {
            self.end_line(&mut flow, clamp, true, more_follows);
        }
        self.place_deferred_floats(&mut flow.deferred_floats, x, flow.y, width);
        flow.y
    }

    fn flow_float(&mut self, flow: &mut LineFlow<'_>, node: &NodeRef, clamped: bool) {
        if clamped {
            // Floats past a line clamp still get boxes, below the last line.
            flow.deferred_floats.push(node.clone());
            return;
        }
        let area = (flow.x, flow.y, flow.width);
        let line = (flow.line_width, flow.available, flow.line.is_empty());
        if self.reach_inline_float(node, area, line, &mut flow.deferred_floats) {
            let height = flow.line_height.max(flow.default_line_height);
            (flow.line_x, flow.available) = self.floats.band(flow.x, flow.y, flow.width, height);
        }
    }

    /// Adds an atom to the open line, or to a new one when it does not fit. `runs` holds each
    /// atom's width up to the next place where the content can break.
    fn flow_atom<'a>(
        &mut self,
        flow: &mut LineFlow<'a>,
        clamp: &mut Option<ClampState>,
        atoms: &'a [InlineAtom],
        index: usize,
        runs: &[f32],
    ) {
        let (atom, run_width) = (&atoms[index], runs[index]);
        let mut measured = self.measure_atom(atom, flow.line.is_empty(), flow.width);
        if flow.line.is_empty() {
            self.fit_line(flow, run_width, measured.height);
        } else if flow.line_width + run_width > flow.available + 1.0 / 64.0
            && self.inline_break_before(atoms, index)
        {
            // The wrapping atom itself is still pending, so more content
            // always follows a wrap flush.
            self.end_line(flow, clamp, false, true);
            self.fit_line(flow, run_width, measured.height);
            measured = self.measure_atom(atom, true, flow.width);
        }
        let hanging = self.hanging_space_width(atom);
        // Content that cannot leave this atom takes the end of a broken word along.
        let attached = match runs.get(index + 1) {
            Some(run) if !self.inline_break_before(atoms, index + 1) => *run,
            _ => 0.0,
        };
        if flow.line_width + measured.width + attached - hanging > flow.available + 1.0 / 64.0
            && let Some(word) = self.breakable_word(&measured, attached)
        {
            self.flow_broken_word(flow, clamp, word);
        } else {
            flow.push(measured);
        }
    }

    /// Fills lines with parts of a word that does not fit in the open one.
    fn flow_broken_word<'a>(
        &mut self,
        flow: &mut LineFlow<'a>,
        clamp: &mut Option<ClampState>,
        mut word: BreakableWord<'a>,
    ) {
        while !word.is_used_up() {
            let part = word.take(flow.available - flow.line_width, flow.line.is_empty());
            if let Some(part) = part {
                flow.push(part);
            }
            if word.is_used_up() {
                return;
            }
            self.end_line(flow, clamp, false, true);
            if clamp.as_ref().is_some_and(|state| state.finished) {
                return;
            }
            (flow.line_x, flow.available) =
                self.floats
                    .band(flow.x, flow.y, flow.width, flow.default_line_height);
        }
    }

    /// Moves the open line down to where its first run fits beside the floats.
    fn fit_line(&self, flow: &mut LineFlow<'_>, run_width: f32, height: f32) {
        (flow.line_x, flow.y, flow.available) = self.floats.fit(
            flow.x,
            flow.y,
            flow.width,
            run_width,
            height.max(flow.default_line_height),
        );
    }

    fn break_line(&mut self, flow: &mut LineFlow<'_>, clamp: &mut Option<ClampState>, more: bool) {
        let format = flow.format;
        flow.format.broken = true;
        self.end_line(flow, clamp, true, more);
        flow.format = format;
        (flow.line_x, flow.available) =
            self.floats
                .band(flow.x, flow.y, flow.width, flow.default_line_height);
    }

    /// Paints the open line, then the floats that waited for it to end.
    fn end_line(
        &mut self,
        flow: &mut LineFlow<'_>,
        clamp: &mut Option<ClampState>,
        forced_end: bool,
        more: bool,
    ) {
        let placement = LinePlacement {
            x: flow.line_x,
            available: flow.available,
            format: flow.format,
            width: flow.line_width,
            height: flow.line_height.max(flow.default_line_height),
            forced_end,
        };
        flow.y = self.flush_line(
            &mut flow.line,
            flow.y,
            &placement,
            &flow.policy,
            clamp,
            more,
        );
        self.place_deferred_floats(&mut flow.deferred_floats, flow.x, flow.y, flow.width);
        flow.line_width = 0.0;
        flow.line_height = 0.0;
    }
}
