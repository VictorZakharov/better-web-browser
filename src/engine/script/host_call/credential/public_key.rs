//! The new credential's public key, for `getPublicKey()`, as SubjectPublicKeyInfo.
//! https://www.w3.org/TR/webauthn-3/#sctn-public-key-easy

const ES256: i64 = -7;
const EDDSA: i64 = -8;
const RS256: i64 = -257;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct PublicKey {
    pub(super) algorithm: i64,
    /// `None` for an algorithm whose key only the site can read, as the specification allows.
    pub(super) subject_public_key_info: Option<Vec<u8>>,
}

/// Reads the attested credential data: a 32-byte hash, flags, a counter, an AAGUID, the
/// identifier with its length, then the key as a CBOR map.
pub(super) fn read(authenticator_data: &[u8]) -> Option<PublicKey> {
    const ATTESTED: u8 = 0x40;
    if authenticator_data.get(32)? & ATTESTED == 0 {
        return None;
    }
    let length = authenticator_data.get(53..55)?;
    let id = usize::from(u16::from_be_bytes([length[0], length[1]]));
    Key::parse(authenticator_data.get(55 + id..)?)?.convert()
}

#[derive(Default)]
struct Key<'a> {
    kind: i64,
    algorithm: i64,
    curve: i64,
    /// Labels -1, -2 and -3: a modulus and exponent, or an x and y coordinate.
    first: &'a [u8],
    second: &'a [u8],
    third: &'a [u8],
}

impl<'a> Key<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        let mut cbor = Cbor(bytes);
        let (5, entries) = cbor.head()? else {
            return None;
        };
        let mut key = Self::default();
        for _ in 0..entries {
            let label = cbor.integer()?;
            match (label, cbor.value()?) {
                (1, Value::Integer(value)) => key.kind = value,
                (3, Value::Integer(value)) => key.algorithm = value,
                (-1, Value::Integer(value)) => key.curve = value,
                (-1, Value::Bytes(value)) => key.first = value,
                (-2, Value::Bytes(value)) => key.second = value,
                (-3, Value::Bytes(value)) => key.third = value,
                _ => {}
            }
        }
        (key.algorithm != 0).then_some(key)
    }

    fn convert(self) -> Option<PublicKey> {
        let subject_public_key_info = match (self.algorithm, self.kind, self.curve) {
            (ES256, 2, 1) if self.second.len() == 32 && self.third.len() == 32 => {
                // id-ecPublicKey with prime256v1, then an uncompressed point.
                let mut point = vec![0, 4];
                point.extend_from_slice(self.second);
                point.extend_from_slice(self.third);
                Some(key_info(
                    &[
                        0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
                        0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07,
                    ],
                    &point,
                ))
            }
            (EDDSA, 1, 6) if self.second.len() == 32 => {
                let mut point = vec![0];
                point.extend_from_slice(self.second);
                Some(key_info(&[0x06, 0x03, 0x2b, 0x65, 0x70], &point))
            }
            (RS256, 3, _) if !self.first.is_empty() && !self.second.is_empty() => {
                let mut numbers = unsigned(self.first);
                numbers.extend(unsigned(self.second));
                let mut key = vec![0];
                key.extend(der(0x30, &numbers));
                Some(key_info(
                    &[
                        0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05,
                        0x00,
                    ],
                    &key,
                ))
            }
            _ => None,
        };
        Some(PublicKey {
            algorithm: self.algorithm,
            subject_public_key_info,
        })
    }
}

fn key_info(algorithm: &[u8], key: &[u8]) -> Vec<u8> {
    let mut contents = der(0x30, algorithm);
    contents.extend(der(0x03, key));
    der(0x30, &contents)
}

fn unsigned(value: &[u8]) -> Vec<u8> {
    let start = value
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(value.len());
    let mut number = value[start..].to_vec();
    if number.first().is_none_or(|byte| byte & 0x80 != 0) {
        number.insert(0, 0);
    }
    der(0x02, &number)
}

fn der(tag: u8, contents: &[u8]) -> Vec<u8> {
    let mut output = vec![tag];
    match contents.len() {
        length @ 0..=0x7f => output.push(length as u8),
        length => {
            let bytes = length.to_be_bytes();
            let bytes = &bytes[bytes.iter().take_while(|byte| **byte == 0).count()..];
            output.push(0x80 | bytes.len() as u8);
            output.extend_from_slice(bytes);
        }
    }
    output.extend_from_slice(contents);
    output
}

enum Value<'a> {
    Integer(i64),
    Bytes(&'a [u8]),
    Text,
}

/// The parts of CBOR that a COSE key uses. Anything else ends the reading.
struct Cbor<'a>(&'a [u8]);

impl<'a> Cbor<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn head(&mut self) -> Option<(u8, u64)> {
        let first = self.take(1)?[0];
        let argument = match first & 0x1f {
            small @ 0..=23 => u64::from(small),
            size @ 24..=27 => self
                .take(1 << (size - 24))?
                .iter()
                .fold(0, |total, byte| total << 8 | u64::from(*byte)),
            _ => return None,
        };
        Some((first >> 5, argument))
    }

    fn value(&mut self) -> Option<Value<'a>> {
        let (kind, argument) = self.head()?;
        match kind {
            0 => i64::try_from(argument).ok().map(Value::Integer),
            1 => i64::try_from(argument)
                .ok()
                .map(|value| Value::Integer(-1 - value)),
            2 => self.take(usize::try_from(argument).ok()?).map(Value::Bytes),
            3 => self
                .take(usize::try_from(argument).ok()?)
                .map(|_| Value::Text),
            _ => None,
        }
    }

    fn integer(&mut self) -> Option<i64> {
        match self.value()? {
            Value::Integer(value) => Some(value),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attested(key: &[u8]) -> Vec<u8> {
        let mut data = vec![0; 32];
        data.push(0x45);
        data.extend([0; 4 + 16]);
        data.extend([0, 3, 1, 2, 3]);
        data.extend_from_slice(key);
        data
    }

    fn bytes(label: u8, value: &[u8]) -> Vec<u8> {
        let mut output = vec![label, 0x59];
        output.extend((value.len() as u16).to_be_bytes());
        output.extend_from_slice(value);
        output
    }

    #[test]
    fn a_p256_key_becomes_an_uncompressed_point() {
        let mut key = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01];
        key.extend(bytes(0x21, &[7; 32]));
        key.extend(bytes(0x22, &[8; 32]));
        let key = read(&attested(&key)).unwrap();
        let info = key.subject_public_key_info.unwrap();
        assert_eq!(key.algorithm, ES256);
        assert_eq!(info.len(), 91);
        assert_eq!(info[..4], [0x30, 0x59, 0x30, 0x13]);
        assert_eq!(info[23..28], [0x03, 0x42, 0x00, 0x04, 7]);
        assert_eq!(info[90], 8);
    }

    #[test]
    fn an_rsa_key_keeps_its_modulus_positive() {
        let mut key = vec![0xa4, 0x01, 0x03, 0x03, 0x39, 0x01, 0x00];
        key.extend(bytes(0x20, &[0xff; 256]));
        key.extend(bytes(0x21, &[1, 0, 1]));
        let key = read(&attested(&key)).unwrap();
        let info = key.subject_public_key_info.unwrap();
        assert_eq!(key.algorithm, RS256);
        // The length of every 2048-bit RSA key that OpenSSL writes in this form.
        assert_eq!(info.len(), 294);
        assert_eq!(info[..4], [0x30, 0x82, 0x01, 0x22]);
        assert_eq!(info[289..], [0x02, 0x03, 1, 0, 1]);
    }

    #[test]
    fn other_algorithms_and_damaged_keys_have_no_key_info() {
        let unknown = read(&attested(&[0xa2, 0x01, 0x02, 0x03, 0x38, 0x22])).unwrap();
        assert_eq!(unknown.algorithm, -35);
        assert_eq!(unknown.subject_public_key_info, None);
        assert_eq!(read(&attested(&[0xa5, 0x01, 0x02])), None);
        assert_eq!(read(&[0; 60]), None);
        assert_eq!(read(&[]), None);
    }
}
