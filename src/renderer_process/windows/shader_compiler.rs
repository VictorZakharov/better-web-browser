//! Lets the contained renderer load the shader compiler shipped with Breeze.
//!
//! An AppContainer can read files under Program Files, but not those in an
//! ordinary folder. The browser therefore grants its renderer profile read and
//! execute access to this one public, Microsoft-signed file. Without it the
//! renderer falls back to the slower compiler that is part of Windows.
use super::app_container::AppContainerSid;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Once;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, SE_FILE_OBJECT, SetEntriesInAclW,
    SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::{ACL, DACL_SECURITY_INFORMATION, NO_INHERITANCE};

/// `FILE_GENERIC_READ | FILE_GENERIC_EXECUTE`
const READ_AND_EXECUTE: u32 = 0x0012_00A9;

/// Best effort, once per browser process: a read-only installation keeps the
/// access its installer chose.
pub(crate) fn grant_access(executable: &Path, renderer: &AppContainerSid) {
    static GRANTED: Once = Once::new();
    GRANTED.call_once(|| {
        let library = breeze_webgpu::shader_compiler_beside(executable);
        if let Some(library) = library {
            let _ = grant(&library, renderer);
        }
    });
}

fn grant(file: &Path, renderer: &AppContainerSid) -> Result<(), u32> {
    let path = wide_path(file);
    let mut current: *mut ACL = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: every out pointer is valid; `current` points into `descriptor`,
    // which stays allocated until the end of this function.
    let result = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut current,
            null_mut(),
            &mut descriptor,
        )
    };
    check(result)?;
    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: READ_AND_EXECUTE,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: 0,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: renderer.as_ptr().cast(),
        },
    };
    let mut updated: *mut ACL = null_mut();
    // SAFETY: `entry` and its SID outlive the call, which allocates `updated`.
    let mut result = check(unsafe { SetEntriesInAclW(1, &entry, current, &mut updated) });
    if result.is_ok() {
        // SAFETY: a null DACL already allows everyone. Merging an entry that is
        // present leaves the size unchanged, so later launches write nothing.
        let present = current.is_null() || unsafe { (*current).AclSize >= (*updated).AclSize };
        if !present {
            // SAFETY: the path is null-terminated and `updated` is a valid ACL.
            result = check(unsafe {
                SetNamedSecurityInfoW(
                    path.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    updated,
                    null(),
                )
            });
        }
    }
    // SAFETY: both were allocated by the calls above with LocalAlloc, or are null.
    unsafe {
        LocalFree(updated.cast());
        LocalFree(descriptor);
    }
    result
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn check(code: u32) -> Result<(), u32> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(file: &Path) -> u16 {
        let path = wide_path(file);
        let (mut acl, mut descriptor): (*mut ACL, _) = (null_mut(), null_mut());
        // SAFETY: as in `grant`.
        unsafe {
            let result = GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut acl,
                null_mut(),
                &mut descriptor,
            );
            assert_eq!(result, ERROR_SUCCESS);
            let size = (*acl).AclSize;
            LocalFree(descriptor);
            size
        }
    }

    #[test]
    fn the_grant_adds_one_entry_and_repeats_without_change() {
        let file = std::env::temp_dir().join(format!("breeze-grant-{}.bin", std::process::id()));
        std::fs::write(&file, b"public").unwrap();
        let renderer = AppContainerSid::create_renderer().unwrap();
        let before = size(&file);
        grant(&file, &renderer).unwrap();
        let after = size(&file);
        assert!(after > before);
        grant(&file, &renderer).unwrap();
        assert_eq!(size(&file), after);
        std::fs::remove_file(&file).unwrap();
        assert!(grant(&file, &renderer).is_err());
    }
}
