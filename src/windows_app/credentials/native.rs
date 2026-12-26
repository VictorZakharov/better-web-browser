//! Windows' Web Authentication API, which owns the prompt and every authenticator.
//! https://learn.microsoft.com/windows/win32/api/webauthn/

use better_web_browser::renderer_protocol::{
    Attachment, Attestation, Base64Bytes, CredentialAssertion, CredentialCreation,
    CredentialDescriptor, CredentialError, CredentialValue, Requirement,
};
use std::ptr::{null, null_mut};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Foundation::{HWND, NTE_EXISTS};
use windows_sys::Win32::Networking::WindowsWebServices::*;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::core::{BOOL, GUID, HRESULT, PCWSTR, w};

pub(super) type Outcome = Result<CredentialValue, CredentialError>;

type MakeCredential = unsafe extern "system" fn(
    HWND,
    *const WEBAUTHN_RP_ENTITY_INFORMATION,
    *const WEBAUTHN_USER_ENTITY_INFORMATION,
    *const WEBAUTHN_COSE_CREDENTIAL_PARAMETERS,
    *const WEBAUTHN_CLIENT_DATA,
    *const WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS,
    *mut *mut WEBAUTHN_CREDENTIAL_ATTESTATION,
) -> HRESULT;
type GetAssertion = unsafe extern "system" fn(
    HWND,
    PCWSTR,
    *const WEBAUTHN_CLIENT_DATA,
    *const WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS,
    *mut *mut WEBAUTHN_ASSERTION,
) -> HRESULT;
type FreeAttestation = unsafe extern "system" fn(*const WEBAUTHN_CREDENTIAL_ATTESTATION);
type FreeAssertion = unsafe extern "system" fn(*const WEBAUTHN_ASSERTION);
type NewCancellation = unsafe extern "system" fn(*mut GUID) -> HRESULT;
type Cancel = unsafe extern "system" fn(*const GUID) -> HRESULT;
type VerifierAvailable = unsafe extern "system" fn(*mut BOOL) -> HRESULT;
type ErrorName = unsafe extern "system" fn(HRESULT) -> PCWSTR;

/// webauthn.dll is loaded by the first request: Windows 10 before 1903 does not have it, and no
/// other start-up should pay for it.
struct Library {
    version: u32,
    make_credential: MakeCredential,
    get_assertion: GetAssertion,
    free_attestation: FreeAttestation,
    free_assertion: FreeAssertion,
    new_cancellation: NewCancellation,
    cancel: Cancel,
    verifier_available: VerifierAvailable,
    error_name: ErrorName,
}

fn library() -> Option<&'static Library> {
    static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
    // SAFETY: Each name is looked up in the system's own library and has the signature that its
    // header declares. The library is never unloaded.
    LIBRARY
        .get_or_init(|| unsafe {
            let module =
                LoadLibraryExW(w!("webauthn.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if module.is_null() {
                return None;
            }
            macro_rules! function {
                ($signature:ty, $name:literal) => {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $signature>(
                        GetProcAddress(module, $name.as_ptr().cast())?,
                    )
                };
            }
            let version = function!(
                unsafe extern "system" fn() -> u32,
                c"WebAuthNGetApiVersionNumber"
            );
            Some(Library {
                version: version(),
                make_credential: function!(MakeCredential, c"WebAuthNAuthenticatorMakeCredential"),
                get_assertion: function!(GetAssertion, c"WebAuthNAuthenticatorGetAssertion"),
                free_attestation: function!(FreeAttestation, c"WebAuthNFreeCredentialAttestation"),
                free_assertion: function!(FreeAssertion, c"WebAuthNFreeAssertion"),
                new_cancellation: function!(NewCancellation, c"WebAuthNGetCancellationId"),
                cancel: function!(Cancel, c"WebAuthNCancelCurrentOperation"),
                verifier_available: function!(
                    VerifierAvailable,
                    c"WebAuthNIsUserVerifyingPlatformAuthenticatorAvailable"
                ),
                error_name: function!(ErrorName, c"WebAuthNGetErrorName"),
            })
        })
        .as_ref()
}

pub(super) fn platform_verifier_available() -> bool {
    let mut available = 0;
    library().is_some_and(|library| {
        // SAFETY: The result is a valid location for one BOOL.
        unsafe { (library.verifier_available)(&mut available) >= 0 && available != 0 }
    })
}

/// Closes the prompt of one request, from any thread.
#[derive(Clone)]
pub(super) struct Cancellation(Arc<CancellationState>);

struct CancellationState {
    cancelled: AtomicBool,
    prompt: OnceLock<GUID>,
}

impl Cancellation {
    pub(super) fn new() -> Self {
        Self(Arc::new(CancellationState {
            cancelled: AtomicBool::new(false),
            prompt: OnceLock::new(),
        }))
    }

    pub(super) fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        if let (Some(library), Some(prompt)) = (library(), self.0.prompt.get()) {
            // SAFETY: The identifier came from the same library and outlives the call.
            unsafe { (library.cancel)(prompt) };
        }
    }

    fn identifier(&self, library: &Library) -> Result<GUID, CredentialError> {
        let mut identifier = GUID::default();
        // SAFETY: The result is a valid location for one GUID.
        if unsafe { (library.new_cancellation)(&mut identifier) } < 0 {
            return Err(CredentialError::Unknown);
        }
        let _ = self.0.prompt.set(identifier);
        if self.0.cancelled.load(Ordering::Acquire) {
            return Err(CredentialError::NotAllowed);
        }
        Ok(identifier)
    }
}

fn attachment_code(attachment: Attachment) -> u32 {
    match attachment {
        Attachment::Any => WEBAUTHN_AUTHENTICATOR_ATTACHMENT_ANY,
        Attachment::Platform => WEBAUTHN_AUTHENTICATOR_ATTACHMENT_PLATFORM,
        Attachment::CrossPlatform => WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM,
    }
}

pub(super) fn create(
    window: usize,
    party: &str,
    options: &CredentialCreation,
    mut client_data: Vec<u8>,
    cancellation: &Cancellation,
) -> Outcome {
    let library = library().ok_or(CredentialError::NotSupported)?;
    let mut identifier = cancellation.identifier(library)?;
    let (party, party_name) = (wide(party), wide(&options.rp_name));
    let (name, display_name) = (wide(&options.user_name), wide(&options.user_display_name));
    let mut user_id = options.user_id.0.clone();
    let mut algorithms: Vec<_> = options
        .algorithms
        .iter()
        .map(|algorithm| WEBAUTHN_COSE_CREDENTIAL_PARAMETER {
            dwVersion: 1,
            pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
            lAlg: *algorithm,
        })
        .collect();
    let mut excluded = CredentialList::new(&options.exclude);
    let resident = options.resident_key;
    let native_options = WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
        // Version 4 added the preference for a discoverable credential.
        dwVersion: if library.version >= 3 { 4 } else { 3 },
        dwTimeoutMilliseconds: options.timeout_millis,
        dwAuthenticatorAttachment: attachment_code(options.attachment),
        bRequireResidentKey: BOOL::from(resident == Requirement::Required),
        bPreferResidentKey: BOOL::from(resident == Requirement::Preferred),
        dwUserVerificationRequirement: verification(options.user_verification),
        dwAttestationConveyancePreference: match options.attestation {
            Attestation::None => WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
            Attestation::Indirect => WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_INDIRECT,
            Attestation::Direct => WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_DIRECT,
        },
        pCancellationId: &mut identifier,
        pExcludeCredentialList: excluded.as_native(),
        ..Default::default()
    };
    let mut created = null_mut();
    // SAFETY: Every pointer refers to a value that lives until the call returns, and each
    // structure's version and lengths describe it. Windows checks the window handle.
    let result = unsafe {
        (library.make_credential)(
            window as HWND,
            &WEBAUTHN_RP_ENTITY_INFORMATION {
                dwVersion: 1,
                pwszId: party.as_ptr(),
                pwszName: party_name.as_ptr(),
                pwszIcon: null(),
            },
            &WEBAUTHN_USER_ENTITY_INFORMATION {
                dwVersion: 1,
                cbId: user_id.len() as u32,
                pbId: user_id.as_mut_ptr(),
                pwszName: name.as_ptr(),
                pwszIcon: null(),
                pwszDisplayName: display_name.as_ptr(),
            },
            &WEBAUTHN_COSE_CREDENTIAL_PARAMETERS {
                cCredentialParameters: algorithms.len() as u32,
                pCredentialParameters: algorithms.as_mut_ptr(),
            },
            &native_client_data(&mut client_data),
            &native_options,
            &mut created,
        )
    };
    if result < 0 || created.is_null() {
        return Err(failure(library, result));
    }
    // SAFETY: Success returns one attestation, which stays valid until it is freed below. Fields
    // that a later version added are read only when the returned version has them.
    unsafe {
        let attestation = &*created;
        let transport = (attestation.dwVersion >= 3).then_some(attestation.dwUsedTransport);
        let value = CredentialValue::Created {
            id: copy(attestation.pbCredentialId, attestation.cbCredentialId),
            client_data: Base64Bytes(client_data),
            attestation_object: copy(
                attestation.pbAttestationObject,
                attestation.cbAttestationObject,
            ),
            authenticator_data: copy(
                attestation.pbAuthenticatorData,
                attestation.cbAuthenticatorData,
            ),
            transports: transport.map(transport_names).unwrap_or_default(),
            attachment: transport.and_then(attachment),
            discoverable: (attestation.dwVersion >= 4).then_some(attestation.bResidentKey != 0),
        };
        (library.free_attestation)(created);
        Ok(value)
    }
}

pub(super) fn get(
    window: usize,
    party: &str,
    options: &CredentialAssertion,
    mut client_data: Vec<u8>,
    cancellation: &Cancellation,
) -> Outcome {
    let library = library().ok_or(CredentialError::NotSupported)?;
    let mut identifier = cancellation.identifier(library)?;
    let party = wide(party);
    let mut allowed = CredentialList::new(&options.allow);
    let native_options = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
        dwVersion: 4,
        dwTimeoutMilliseconds: options.timeout_millis,
        dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_ANY,
        dwUserVerificationRequirement: verification(options.user_verification),
        pCancellationId: &mut identifier,
        pAllowCredentialList: allowed.as_native(),
        ..Default::default()
    };
    let mut asserted = null_mut();
    // SAFETY: As for `create`.
    let result = unsafe {
        (library.get_assertion)(
            window as HWND,
            party.as_ptr(),
            &native_client_data(&mut client_data),
            &native_options,
            &mut asserted,
        )
    };
    if result < 0 || asserted.is_null() {
        return Err(failure(library, result));
    }
    // SAFETY: As for `create`.
    unsafe {
        let assertion = &*asserted;
        let user_handle = copy(assertion.pbUserId, assertion.cbUserId);
        let value = CredentialValue::Asserted {
            id: copy(assertion.Credential.pbId, assertion.Credential.cbId),
            client_data: Base64Bytes(client_data),
            authenticator_data: copy(assertion.pbAuthenticatorData, assertion.cbAuthenticatorData),
            signature: copy(assertion.pbSignature, assertion.cbSignature),
            user_handle: (!user_handle.0.is_empty()).then_some(user_handle),
            attachment: (assertion.dwVersion >= 4)
                .then_some(assertion.dwUsedTransport)
                .and_then(attachment),
        };
        (library.free_assertion)(asserted);
        Ok(value)
    }
}

/// The credentials a request lists, in the pointer-to-pointer form that Windows reads.
struct CredentialList {
    _ids: Vec<Vec<u8>>,
    _entries: Vec<WEBAUTHN_CREDENTIAL_EX>,
    pointers: Vec<*mut WEBAUTHN_CREDENTIAL_EX>,
    list: WEBAUTHN_CREDENTIAL_LIST,
}

impl CredentialList {
    fn new(credentials: &[CredentialDescriptor]) -> Self {
        let mut ids: Vec<_> = credentials.iter().map(|entry| entry.id.0.clone()).collect();
        let mut entries: Vec<_> = ids
            .iter_mut()
            .zip(credentials)
            .map(|(id, credential)| WEBAUTHN_CREDENTIAL_EX {
                dwVersion: 1,
                cbId: id.len() as u32,
                pbId: id.as_mut_ptr(),
                pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
                dwTransports: transport_flags(&credential.transports),
            })
            .collect();
        let pointers = entries.iter_mut().map(|entry| entry as *mut _).collect();
        Self {
            _ids: ids,
            _entries: entries,
            pointers,
            list: WEBAUTHN_CREDENTIAL_LIST::default(),
        }
    }

    fn as_native(&mut self) -> *mut WEBAUTHN_CREDENTIAL_LIST {
        if self.pointers.is_empty() {
            return null_mut();
        }
        self.list = WEBAUTHN_CREDENTIAL_LIST {
            cCredentials: self.pointers.len() as u32,
            ppCredentials: self.pointers.as_mut_ptr(),
        };
        &mut self.list
    }
}

/// In the order of their names, as `getTransports()` returns them.
const TRANSPORTS: [(u32, &str); 5] = [
    (WEBAUTHN_CTAP_TRANSPORT_BLE, "ble"),
    (WEBAUTHN_CTAP_TRANSPORT_HYBRID, "hybrid"),
    (WEBAUTHN_CTAP_TRANSPORT_INTERNAL, "internal"),
    (WEBAUTHN_CTAP_TRANSPORT_NFC, "nfc"),
    (WEBAUTHN_CTAP_TRANSPORT_USB, "usb"),
];

/// Zero, for a site that names no known transport, lets Windows try them all.
fn transport_flags(names: &[String]) -> u32 {
    TRANSPORTS
        .iter()
        .filter(|(_, name)| names.iter().any(|wanted| wanted == name))
        .fold(0, |flags, (flag, _)| flags | flag)
}

fn transport_names(flags: u32) -> Vec<String> {
    TRANSPORTS
        .iter()
        .filter(|(flag, _)| flags & flag != 0)
        .map(|(_, name)| (*name).to_owned())
        .collect()
}

fn attachment(transport: u32) -> Option<Attachment> {
    match transport {
        0 => None,
        WEBAUTHN_CTAP_TRANSPORT_INTERNAL => Some(Attachment::Platform),
        _ => Some(Attachment::CrossPlatform),
    }
}

fn verification(requirement: Requirement) -> u32 {
    match requirement {
        Requirement::Required => WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
        Requirement::Preferred => WEBAUTHN_USER_VERIFICATION_REQUIREMENT_PREFERRED,
        Requirement::Discouraged => WEBAUTHN_USER_VERIFICATION_REQUIREMENT_DISCOURAGED,
    }
}

fn native_client_data(json: &mut [u8]) -> WEBAUTHN_CLIENT_DATA {
    WEBAUTHN_CLIENT_DATA {
        dwVersion: 1,
        cbClientDataJSON: json.len() as u32,
        pbClientDataJSON: json.as_mut_ptr(),
        pwszHashAlgId: WEBAUTHN_HASH_ALGORITHM_SHA_256,
    }
}

/// Windows names the DOMException of each failure. Everything it does not name, a dismissed
/// prompt included, stays a plain refusal so that a page cannot tell why.
fn failure(library: &Library, result: HRESULT) -> CredentialError {
    if result == NTE_EXISTS {
        return CredentialError::InvalidState;
    }
    // SAFETY: The library returns a constant, terminated string for every code.
    let name = unsafe {
        let name = (library.error_name)(result);
        if name.is_null() {
            return CredentialError::NotAllowed;
        }
        let length = (0..64).take_while(|at| *name.add(*at) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(name, length))
    };
    match name.as_str() {
        "InvalidStateError" => CredentialError::InvalidState,
        "ConstraintError" => CredentialError::Constraint,
        "NotSupportedError" => CredentialError::NotSupported,
        "UnknownError" => CredentialError::Unknown,
        _ => CredentialError::NotAllowed,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16()
        .filter(|unit| *unit != 0)
        .chain([0])
        .collect()
}

/// # Safety
/// `data` is null or valid for reading `length` bytes.
unsafe fn copy(data: *const u8, length: u32) -> Base64Bytes {
    if data.is_null() {
        return Base64Bytes::default();
    }
    Base64Bytes(unsafe { std::slice::from_raw_parts(data, length as usize) }.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_provides_every_function_and_names_its_errors() {
        // Loads the library and reads constants only: no prompt and no authenticator.
        let library = library().expect("webauthn.dll on Windows 10 1903 or later");
        assert!(library.version >= 1);
        assert_eq!(failure(library, NTE_EXISTS), CredentialError::InvalidState);
        const CANCELLED_BY_USER: HRESULT = 0x8007_04c7_u32 as i32;
        assert_eq!(
            failure(library, CANCELLED_BY_USER),
            CredentialError::NotAllowed
        );
    }

    #[test]
    fn a_request_cancelled_before_its_prompt_never_opens_one() {
        let cancellation = Cancellation::new();
        cancellation.cancel();
        let library = library().unwrap();
        assert_eq!(
            cancellation.identifier(library).err(),
            Some(CredentialError::NotAllowed)
        );
    }

    #[test]
    fn transports_map_both_ways_and_unknown_names_are_ignored() {
        let names = ["usb", "internal", "smart-card"].map(String::from);
        let flags = transport_flags(&names);
        assert_eq!(transport_names(flags), ["internal", "usb"]);
        assert_eq!(attachment(0), None);
        assert_eq!(
            attachment(WEBAUTHN_CTAP_TRANSPORT_INTERNAL),
            Some(Attachment::Platform)
        );
        assert_eq!(
            attachment(WEBAUTHN_CTAP_TRANSPORT_HYBRID),
            Some(Attachment::CrossPlatform)
        );
    }

    #[test]
    fn listed_credentials_point_at_their_own_bytes() {
        let credentials = [vec![1, 2, 3], vec![4]].map(|id| CredentialDescriptor {
            id: Base64Bytes(id),
            transports: Vec::new(),
        });
        let mut list = CredentialList::new(&credentials);
        // SAFETY: The list owns everything its pointers refer to.
        unsafe {
            let native = &*list.as_native();
            assert_eq!(native.cCredentials, 2);
            let second = &**native.ppCredentials.add(1);
            assert_eq!(copy(second.pbId, second.cbId), credentials[1].id);
        }
        assert!(CredentialList::new(&[]).as_native().is_null());
    }
}
