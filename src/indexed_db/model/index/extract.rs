//! Index keys extracted from serialized structured clones.
use super::*;
use serde_json::Value;
use std::borrow::Cow;

pub(super) fn keys_for_value(index: &IndexDefinition, serialized: &str) -> Vec<Key> {
    let Ok(value) = serde_json::from_str::<Value>(serialized) else {
        return Vec::new();
    };
    if index.multi_entry
        && let IndexKeyPath::Single(path) = &index.key_path
    {
        let Some(projected) = project_path(&value, path) else {
            return Vec::new();
        };
        if projected.get("t").and_then(Value::as_str) == Some("array") {
            let Some(members) = projected.get("v").and_then(Value::as_array) else {
                return Vec::new();
            };
            // MultiEntry conversion omits invalid members rather than invalidating the
            // entire index key. Sparse elements and duplicates are omitted too.
            return members
                .iter()
                .filter_map(|member| member.as_array()?.get(1))
                .filter_map(clone_key)
                .filter(|key| key.validate(0).is_ok())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
        }
    }
    let key = match &index.key_path {
        IndexKeyPath::Single(path) => extract_path(&value, path),
        IndexKeyPath::Compound(paths) => paths
            .iter()
            .map(|path| extract_path(&value, path))
            .collect::<Option<Vec<_>>>()
            .map(Key::Array),
    };
    let Some(key) = key else { return Vec::new() };
    if key.validate(0).is_err() {
        return Vec::new();
    }
    vec![key]
}

fn extract_path(value: &Value, path: &str) -> Option<Key> {
    clone_key(project_path(value, path)?.as_ref())
}

fn project_path<'a>(value: &'a Value, path: &str) -> Option<Cow<'a, Value>> {
    let mut current = value;
    if !path.is_empty() {
        let parts = path.split('.').collect::<Vec<_>>();
        for (position, part) in parts.iter().enumerate() {
            if *part == "length"
                && let Some(length) = clone_length(current)
            {
                return (position + 1 == parts.len()).then(|| Cow::Owned(Value::from(length)));
            }
            current = clone_member(current.get("v")?.as_array()?, part)?;
        }
    }
    Some(Cow::Borrowed(current))
}

fn clone_length(value: &Value) -> Option<f64> {
    if value.get("t").and_then(Value::as_str) == Some("array") {
        value
            .get("l")
            .and_then(Value::as_u64)
            .map(|value| value as f64)
    } else {
        value
            .as_str()
            .map(|value| value.encode_utf16().count() as f64)
    }
}

fn clone_member<'a>(members: &'a [Value], name: &str) -> Option<&'a Value> {
    members.iter().find_map(|member| {
        let pair = member.as_array()?;
        (pair.first()?.as_str()? == name)
            .then(|| pair.get(1))
            .flatten()
    })
}

fn clone_key(value: &Value) -> Option<Key> {
    if let Some(number) = value.as_f64() {
        return number.is_finite().then_some(Key::Number(number));
    }
    if let Some(text) = value.as_str() {
        return Some(Key::String(text.into()));
    }
    let content = value.get("v");
    match value.get("t")?.as_str()? {
        "date" => content?.as_f64().map(Key::Date),
        "number" if content?.as_str()? == "-0" => Some(Key::Number(0.0)),
        "buffer" => decode_base64(content?.as_str()?).map(Key::Binary),
        "array" => clone_array_key(value),
        _ => None,
    }
}

fn clone_array_key(value: &Value) -> Option<Key> {
    let length = usize::try_from(value.get("l")?.as_u64()?).ok()?;
    if length > MAX_OPERATIONS {
        return None;
    }
    let members = value.get("v")?.as_array()?;
    let keys = (0..length)
        .map(|index| clone_member(members, &index.to_string()).and_then(clone_key))
        .collect::<Option<Vec<_>>>()?;
    Some(Key::Array(keys))
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    for chunk in text.as_bytes().chunks_exact(4) {
        let digit = |byte| match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        };
        let a = u32::from(digit(chunk[0])?);
        let b = u32::from(digit(chunk[1])?);
        let c = if chunk[2] == b'=' {
            0
        } else {
            u32::from(digit(chunk[2])?)
        };
        let d = if chunk[3] == b'=' {
            0
        } else {
            u32::from(digit(chunk[3])?)
        };
        let bits = a << 18 | b << 12 | c << 6 | d;
        bytes.push((bits >> 16) as u8);
        if chunk[2] != b'=' {
            bytes.push((bits >> 8) as u8);
        }
        if chunk[3] != b'=' {
            bytes.push(bits as u8);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_entry_skips_invalid_and_sparse_members_without_losing_valid_keys() {
        let index = IndexDefinition {
            name: "tags".into(),
            key_path: IndexKeyPath::Single("tags".into()),
            unique: false,
            multi_entry: true,
        };
        let clone = serde_json::json!({"t":"object","id":1,"n":false,"v":[
            ["tags",{"t":"array","id":2,"l":6,"v":[
                ["0","x"],["1",null],["2","y"],
                ["3","x"],["5",{"t":"undefined"}]]}]]})
        .to_string();
        assert_eq!(
            keys_for_value(&index, &clone),
            vec![Key::String("x".into()), Key::String("y".into())]
        );
    }

    #[test]
    fn key_paths_read_array_and_utf16_string_lengths() {
        let value = serde_json::json!({"t":"object","id":1,"n":false,"v":[
            ["items",{"t":"array","id":2,"l":3,"v":[]}],
            ["word","🚀"]]});
        assert_eq!(extract_path(&value, "items.length"), Some(Key::Number(3.0)));
        assert_eq!(extract_path(&value, "word.length"), Some(Key::Number(2.0)));
    }
}
