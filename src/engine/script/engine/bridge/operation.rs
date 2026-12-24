//! Short strings of a script call: the native operation it asks for, or a selector.
use std::ops::Deref;

/// Longer than every operation the browser defines.
const INLINE: usize = 48;

/// Read on every call from script, so the usual short name needs no allocation.
pub(super) enum Operation {
    Inline([u8; INLINE], usize),
    Heap(String),
}

impl Operation {
    pub(super) fn read(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> Self {
        if let Ok(name) = v8::Local::<v8::String>::try_from(value)
            && name.length() <= INLINE
            && name.is_onebyte()
        {
            let mut bytes = [0; INLINE];
            let length = name.length();
            name.write_one_byte_v2(scope, 0, &mut bytes[..length], v8::WriteFlags::empty());
            if bytes[..length].is_ascii() {
                return Self::Inline(bytes, length);
            }
        }
        Self::Heap(value.to_rust_string_lossy(scope))
    }
}

impl Deref for Operation {
    type Target = str;

    fn deref(&self) -> &str {
        match self {
            Self::Inline(bytes, length) => {
                std::str::from_utf8(&bytes[..*length]).expect("ASCII was checked")
            }
            Self::Heap(name) => name,
        }
    }
}
