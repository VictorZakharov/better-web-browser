//! MIME Sniffing's parsing algorithm, retaining only playback-relevant fields.
//! https://mimesniff.spec.whatwg.org/#parse-a-mime-type
//!
//! Splitting at semicolons is incorrect: an unrelated quoted value may contain
//! `;codecs=...`. Valid duplicate parameter names use their first valid value.

pub(super) struct MediaType {
    pub(super) essence: String,
    pub(super) codecs: Option<String>,
    pub(super) parameters: usize,
}

fn whitespace(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\r' | '\n')
}

fn token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

fn quoted_value(text: &str) -> bool {
    text.chars()
        .all(|character| matches!(character, '\t' | '\u{20}'..='\u{7e}' | '\u{80}'..='\u{ff}'))
}

/// Reads the value at the start of `text`, which is not empty, and returns the rest. An empty
/// unquoted value counts as none.
fn read_value(text: &str) -> (Option<String>, &str) {
    if text.starts_with('"') {
        let (value, rest) = read_quoted(text);
        return (Some(value), rest);
    }
    let end = text.find(';').unwrap_or(text.len());
    let value = text[..end].trim_end_matches(whitespace);
    ((!value.is_empty()).then(|| value.to_string()), &text[end..])
}

fn read_quoted(text: &str) -> (String, &str) {
    let mut characters = text[1..].char_indices();
    let mut value = String::new();
    let mut end = text.len();
    while let Some((position, character)) = characters.next() {
        if character == '"' {
            end = position + 2;
            break;
        }
        if character == '\\' {
            value.push(characters.next().map_or('\\', |(_, escaped)| escaped));
        } else {
            value.push(character);
        }
    }
    let rest = &text[end..];
    // Garbage after a closing quote belongs to that value, not another
    // parameter; MIME parsing skips it until the next delimiter.
    let end = rest.find(';').unwrap_or(rest.len());
    (value, &rest[end..])
}

/// The type and subtype in lower case, when both are valid tokens.
fn normalized_essence(essence: &str) -> Option<String> {
    let (major, subtype) = essence.split_once('/')?;
    let subtype = subtype.trim_end_matches(whitespace);
    (token(major) && token(subtype)).then(|| {
        format!(
            "{}/{}",
            major.to_ascii_lowercase(),
            subtype.to_ascii_lowercase()
        )
    })
}

pub(super) fn parse(input: &str) -> Option<MediaType> {
    let input = input.trim_matches(whitespace);
    let (essence, parameters) = input.split_once(';').unwrap_or((input, ""));
    let mut kind = MediaType {
        essence: normalized_essence(essence)?,
        codecs: None,
        parameters: 0,
    };
    let mut names = std::collections::HashSet::new();
    let mut remaining = parameters;
    while !remaining.is_empty() {
        remaining = remaining.trim_start_matches(whitespace);
        let delimiter = remaining.find([';', '=']).unwrap_or(remaining.len());
        let name = &remaining[..delimiter];
        remaining = &remaining[delimiter..];
        if !remaining.starts_with('=') {
            remaining = remaining.strip_prefix(';').unwrap_or("");
            continue;
        }
        remaining = &remaining[1..];
        if remaining.is_empty() {
            break;
        }
        let (value, rest) = read_value(remaining);
        remaining = rest;
        let Some(value) = value else {
            remaining = remaining.strip_prefix(';').unwrap_or("");
            continue;
        };
        if token(name) && quoted_value(&value) && names.insert(name.to_ascii_lowercase()) {
            kind.parameters += 1;
            if name.eq_ignore_ascii_case("codecs") {
                kind.codecs = Some(value);
            }
        }
        remaining = remaining.strip_prefix(';').unwrap_or("");
    }
    Some(kind)
}
