//! Parse one animation shorthand item without treating quoted names as keywords.
use super::super::item_timing::ItemTiming;
use super::*;

pub(super) fn parse(value: &str) -> Option<AnimationSettings> {
    let mut result = AnimationSettings {
        calculated_times: CalculatedTimes::default(),
        calculated_easings: Vec::new(),
        calculated_iterations: Vec::new(),
        name_scope: None,
        names: Vec::new(),
        durations: Vec::new(),
        delays: Vec::new(),
        easings: Vec::new(),
        iterations: Vec::new(),
        directions: Vec::new(),
        fills: Vec::new(),
        states: Vec::new(),
    };
    for part in split_css_top_level(value, ',') {
        if result.names.len() == 64 {
            return None;
        }
        let tokens = components(part)?;
        if tokens.is_empty() || tokens.len() > 8 {
            return None;
        }
        let mut item = Item::default();
        for token in tokens {
            item.add(token)?;
        }
        item.append_to(&mut result);
    }
    result.calculated_times.compact();
    calculated_easing::compact(&mut result.calculated_easings);
    iterations::compact(&mut result.calculated_iterations);
    (!result.names.is_empty()).then_some(result)
}

// Unlike transition-property, an animation name can be a string containing spaces.
// Use the existing CSS tokenizer rather than a second ad-hoc string/escape parser.
fn components(value: &str) -> Option<Vec<&str>> {
    let mut input = ParserInput::new(value);
    let mut parser = Parser::new(&mut input);
    let mut result = Vec::new();
    while !parser.is_exhausted() {
        parser.skip_whitespace();
        let start = parser.position();
        let token = parser.next().ok()?.clone();
        if matches!(
            token,
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock
        ) {
            parser.parse_nested_block(|inner| consume(inner, 0)).ok()?;
        }
        result.push(parser.slice_from(start));
        if result.len() > 8 {
            return None;
        }
    }
    Some(result)
}

fn consume<'i, 't>(
    parser: &mut cssparser::Parser<'i, 't>,
    depth: usize,
) -> Result<(), cssparser::ParseError<'i, ()>> {
    if depth >= 16 {
        return Err(parser.new_custom_error(()));
    }
    while !parser.is_exhausted() {
        let token = parser.next()?.clone();
        if matches!(
            token,
            Token::Function(_) | Token::ParenthesisBlock | Token::SquareBracketBlock
        ) {
            parser.parse_nested_block(|inner| consume(inner, depth + 1))?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Item {
    name: Option<AnimationName>,
    timing: ItemTiming,
    repeats: Option<IterationValue>,
    direction: Option<String>,
    fill: Option<String>,
    state: Option<String>,
}

impl Item {
    /// Puts a component into the first slot that takes it, and the rest into the name.
    fn add(&mut self, token: &str) -> Option<()> {
        let lower = token.to_ascii_lowercase();
        if self.timing.add(&lower)? {
            return Some(());
        }
        if self.repeats.is_none() {
            self.repeats = IterationValue::parse(&lower);
            if self.repeats.is_some() {
                return Some(());
            }
        }
        if let Some(slot) = self.keyword_slot(&lower)
            && slot.is_none()
        {
            *slot = Some(lower);
            return Some(());
        }
        if self.name.is_some() {
            return None;
        }
        self.name = Some(AnimationName::parse(token)?);
        Some(())
    }

    fn keyword_slot(&mut self, keyword: &str) -> Option<&mut Option<String>> {
        match keyword {
            "normal" | "reverse" | "alternate" | "alternate-reverse" => Some(&mut self.direction),
            "none" | "forwards" | "backwards" | "both" => Some(&mut self.fill),
            "running" | "paused" => Some(&mut self.state),
            _ => None,
        }
    }

    fn append_to(mut self, result: &mut AnimationSettings) {
        result.names.push(self.name.unwrap_or(AnimationName::None));
        self.timing.append_times(
            &mut result.durations,
            &mut result.delays,
            &mut result.calculated_times,
        );
        self.timing
            .easing()
            .append(&mut result.easings, &mut result.calculated_easings);
        self.repeats
            .unwrap_or(IterationValue::Number(NumberValue::Fixed(1.0)))
            .append(&mut result.iterations, &mut result.calculated_iterations);
        let keyword =
            |value: Option<String>, initial: &str| value.unwrap_or_else(|| initial.into());
        result.directions.push(keyword(self.direction, "normal"));
        result.fills.push(keyword(self.fill, "none"));
        result.states.push(keyword(self.state, "running"));
    }
}
