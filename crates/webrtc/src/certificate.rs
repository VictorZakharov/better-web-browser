//! The self-signed certificate that identifies one side of a connection. The other side checks
//! it against the fingerprint in the session description, so nothing in it but the key counts.
//! Windows makes the key in memory, which also works in a process without access to key storage.
//!
//! https://www.rfc-editor.org/rfc/rfc5280, https://www.rfc-editor.org/rfc/rfc5958

use crate::error::{Error, ErrorKind, Result};
use crate::random_bytes;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use str0m::config::DtlsCert;
use windows::Win32::Security::Cryptography::{
    BCRYPT_ECCPRIVATE_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE,
    BCRYPT_SHA256_ALG_HANDLE, BCryptDestroyKey, BCryptExportKey, BCryptFinalizeKeyPair,
    BCryptGenerateKeyPair, BCryptHash, BCryptSignHash,
};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// The size of a coordinate, of the private number and of half a signature.
const PART: usize = 32;

const EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const PRIME256V1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const ECDSA_WITH_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];

#[derive(Clone, Debug)]
pub struct Certificate {
    pub(crate) inner: DtlsCert,
    /// SHA-256 in pairs of hexadecimal digits.
    pub fingerprint: String,
    pub expires: SystemTime,
}

impl Certificate {
    /// Valid from yesterday, because clocks differ, for `lifetime` of at most a year.
    pub fn generate(lifetime: Duration) -> Result<Self> {
        let key = Key::generate()?;
        let now = SystemTime::now();
        let expires = now + lifetime.min(DAY * 365);
        let (public, private) = key.export()?;
        let algorithm = sequence(&[tagged(6, ECDSA_WITH_SHA256)]);
        let name = sequence(&[tagged(
            0x31,
            &sequence(&[tagged(6, COMMON_NAME), tagged(0x0c, b"WebRTC")]),
        )]);
        let curve = sequence(&[tagged(6, EC_PUBLIC_KEY), tagged(6, PRIME256V1)]);
        let mut point = vec![4];
        point.extend(&public);
        let body = sequence(&[
            tagged(0xa0, &integer(&[2])),
            integer(&random_bytes(8)),
            algorithm.clone(),
            name.clone(),
            sequence(&[time(now - DAY), time(expires)]),
            name,
            sequence(&[curve.clone(), bits(&point)]),
        ]);
        let signature = key.sign(&sha256(&body)?)?;
        let signature = sequence(&[integer(&signature[..PART]), integer(&signature[PART..])]);
        let certificate = sequence(&[body, algorithm, bits(&signature)]);
        let private_key = sequence(&[
            integer(&[1]),
            tagged(4, &private),
            tagged(0xa1, &bits(&point)),
        ]);
        let private_key = sequence(&[integer(&[0]), curve, tagged(4, &private_key)]);
        let digest = sha256(&certificate)?;
        Ok(Self {
            inner: DtlsCert {
                certificate,
                private_key,
            },
            fingerprint: digest.map(|byte| format!("{byte:02X}")).join(":"),
            expires,
        })
    }
}

struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: The handle came from `BCryptGenerateKeyPair` and nothing uses it afterwards.
        let _ = unsafe { BCryptDestroyKey(self.0) };
    }
}

impl Key {
    fn generate() -> Result<Self> {
        let mut handle = BCRYPT_KEY_HANDLE::default();
        // SAFETY: The algorithm is a constant pseudo handle and the key handle is written once.
        unsafe { BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut handle, 256, 0) }
            .ok()
            .map_err(failed)?;
        let key = Self(handle);
        // SAFETY: The key is live and not finished yet.
        unsafe { BCryptFinalizeKeyPair(key.0, 0) }
            .ok()
            .map_err(failed)?;
        Ok(key)
    }

    /// Both coordinates of the public point, and the private number.
    fn export(&self) -> Result<([u8; 2 * PART], [u8; PART])> {
        // The magic number, the size of a part, and the three parts.
        let mut blob = [0; 8 + 3 * PART];
        let mut length = 0;
        // SAFETY: The output buffer is as long as the binding says and outlives the call.
        unsafe {
            BCryptExportKey(
                self.0,
                None,
                BCRYPT_ECCPRIVATE_BLOB,
                Some(&mut blob),
                &mut length,
                0,
            )
        }
        .ok()
        .map_err(failed)?;
        let mut public = [0; 2 * PART];
        let mut private = [0; PART];
        public.copy_from_slice(&blob[8..8 + 2 * PART]);
        private.copy_from_slice(&blob[8 + 2 * PART..]);
        Ok((public, private))
    }

    fn sign(&self, digest: &[u8]) -> Result<[u8; 2 * PART]> {
        let mut signature = [0; 2 * PART];
        let mut length = 0;
        // SAFETY: Input and output are slices that outlive the call; ECDSA takes no padding.
        unsafe {
            BCryptSignHash(
                self.0,
                None,
                digest,
                Some(&mut signature),
                &mut length,
                BCRYPT_FLAGS(0),
            )
        }
        .ok()
        .map_err(failed)?;
        Ok(signature)
    }
}

fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    let mut digest = [0; 32];
    // SAFETY: The algorithm is a constant pseudo handle; both slices outlive the call.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut digest) }
        .ok()
        .map_err(failed)?;
    Ok(digest)
}

fn failed(error: windows::core::Error) -> Error {
    Error::new(ErrorKind::Operation, format!("make a certificate: {error}"))
}

/// One DER element.
fn tagged(tag: u8, contents: &[u8]) -> Vec<u8> {
    let mut element = vec![tag];
    match contents.len() {
        length @ 0..=0x7f => element.push(length as u8),
        length @ 0x80..=0xff => element.extend([0x81, length as u8]),
        length => element.extend([0x82, (length >> 8) as u8, length as u8]),
    }
    element.extend(contents);
    element
}

fn sequence(elements: &[Vec<u8>]) -> Vec<u8> {
    tagged(0x30, &elements.concat())
}

/// A number that is not negative, in the shortest form.
fn integer(number: &[u8]) -> Vec<u8> {
    let start = number
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(number.len() - 1);
    let mut contents = Vec::with_capacity(number.len() + 1);
    if number[start] & 0x80 != 0 {
        contents.push(0);
    }
    contents.extend(&number[start..]);
    tagged(2, &contents)
}

fn bits(contents: &[u8]) -> Vec<u8> {
    let mut whole = vec![0];
    whole.extend(contents);
    tagged(3, &whole)
}

/// `UTCTime`, which reaches to 2049.
fn time(time: SystemTime) -> Vec<u8> {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let (year, month, day) = date(seconds / DAY.as_secs());
    let clock = seconds % DAY.as_secs();
    let text = format!(
        "{:02}{month:02}{day:02}{:02}{:02}{:02}Z",
        year % 100,
        clock / 3600,
        clock / 60 % 60,
        clock % 60
    );
    tagged(0x17, text.as_bytes())
}

/// The Gregorian date of a day since 1970. Years start in March, so that a leap day is the last.
/// https://howardhinnant.github.io/date_algorithms.html#civil_from_days
fn date(days: u64) -> (u64, u64, u64) {
    let days = days + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day_of_year - (153 * shifted + 2) / 5 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::Cryptography::{
        CERT_CONTEXT, CRYPT_VERIFY_CERT_SIGN_ISSUER_CERT, CRYPT_VERIFY_CERT_SIGN_SUBJECT_CERT,
        CertCreateCertificateContext, CertFreeCertificateContext,
        CryptVerifyCertificateSignatureEx, X509_ASN_ENCODING,
    };

    #[test]
    fn windows_reads_the_certificate_and_accepts_its_signature() {
        // Short numbers and leading zeros show up only in some keys.
        for _ in 0..40 {
            let certificate = Certificate::generate(DAY * 30).unwrap();
            // SAFETY: The context is checked before use and freed after the last one.
            unsafe {
                let context: *mut CERT_CONTEXT =
                    CertCreateCertificateContext(X509_ASN_ENCODING, &certificate.inner.certificate);
                assert!(!context.is_null());
                CryptVerifyCertificateSignatureEx(
                    None,
                    X509_ASN_ENCODING,
                    CRYPT_VERIFY_CERT_SIGN_SUBJECT_CERT,
                    context.cast(),
                    CRYPT_VERIFY_CERT_SIGN_ISSUER_CERT,
                    Some(context.cast()),
                    Default::default(),
                    None,
                )
                .unwrap();
                let _ = CertFreeCertificateContext(Some(context));
            }
            assert_eq!(certificate.fingerprint.len(), 95);
        }
    }

    #[test]
    fn days_have_their_dates() {
        assert_eq!(date(0), (1970, 1, 1));
        assert_eq!(date(11_016), (2000, 2, 29));
        assert_eq!(date(11_017), (2000, 3, 1));
        assert_eq!(date(20_813), (2026, 12, 26));
    }
}
