//! Reads the next bytes of a response body, however few have arrived.
use super::*;
use std::ffi::c_void;
use std::io;
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

/// https://learn.microsoft.com/en-us/windows/win32/api/winhttp/nf-winhttp-winhttpreaddataex
type ReadDataEx = unsafe extern "system" fn(
    request: HInternet,
    buffer: *mut c_void,
    bytes_to_read: u32,
    bytes_read: *mut u32,
    flags: u64,
    property_bytes: u32,
    property: *mut c_void,
) -> u32;

/// Not every Windows 10 version has this function.
fn read_data_ex() -> Option<ReadDataEx> {
    static FUNCTION: OnceLock<Option<ReadDataEx>> = OnceLock::new();
    *FUNCTION.get_or_init(|| {
        let name: Vec<u16> = "winhttp.dll\0".encode_utf16().collect();
        // SAFETY: the name is null-terminated, and this executable links to winhttp.dll, so the
        // module stays loaded. The signature is the documented one.
        unsafe {
            let function = GetProcAddress(
                GetModuleHandleW(name.as_ptr()),
                c"WinHttpReadDataEx".as_ptr().cast(),
            )?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                ReadDataEx,
            >(function))
        }
    })
}

/// Waits for data and returns what has arrived, up to one chunk. Empty at the end of the body.
pub(super) fn receive(request: HInternet) -> Result<Vec<u8>, String> {
    match read_data_ex() {
        Some(read) => receive_arrived(request, read),
        None => receive_queried(request),
    }
}

fn receive_arrived(request: HInternet, read: ReadDataEx) -> Result<Vec<u8>, String> {
    let mut buffer = vec![0_u8; MAX_FETCH_STREAM_CHUNK_BYTES];
    let mut bytes_read = 0_u32;
    // Without the fill flag it returns as soon as any data is there.
    // SAFETY: the buffer and the count outlive this synchronous call.
    let error = unsafe {
        read(
            request,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
            &mut bytes_read,
            0,
            0,
            null_mut(),
        )
    };
    if error != 0 {
        return Err(format!(
            "could not read response: {}",
            io::Error::from_raw_os_error(error as i32)
        ));
    }
    buffer.truncate(bytes_read as usize);
    buffer.shrink_to_fit();
    Ok(buffer)
}

/// The older calls hand out at most 8 KiB at a time.
fn receive_queried(request: HInternet) -> Result<Vec<u8>, String> {
    // Query first so ReadData consumes available bytes instead of filling our chunk budget.
    let mut available = 0_u32;
    check(
        // SAFETY: the count outlives this synchronous call.
        unsafe { WinHttpQueryDataAvailable(request, &mut available) },
        "query available response data",
    )?;
    // ReadData, not a zero availability query, is the authoritative EOF signal.
    let mut buffer = vec![0_u8; (available.max(1) as usize).min(MAX_FETCH_STREAM_CHUNK_BYTES)];
    let mut bytes_read = 0_u32;
    check(
        // SAFETY: the buffer and the count outlive this synchronous call.
        unsafe {
            WinHttpReadData(
                request,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut bytes_read,
            )
        },
        "read response",
    )?;
    buffer.truncate(bytes_read as usize);
    Ok(buffer)
}

#[cfg(test)]
pub(in crate::winhttp) fn receives_whole_chunks() -> bool {
    read_data_ex().is_some()
}
