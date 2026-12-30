use super::backend;
use super::launcher::MediaStartupFault;
use crate::media_data_protocol::MediaDataReader;
use crate::media_frame_protocol::MediaFrameWriter as DecodedFrameWriter;
use crate::media_protocol::{
    BrowserMediaMessage, ContainmentReport, MediaFrameReader, MediaFrameWriter, MediaLimits,
    MediaRestrictionReport, STREAM_PCM_CONTEXT, WorkerMediaMessage,
};
use std::fs::File;
use std::mem::size_of;
use std::net::{SocketAddr, TcpStream};
use std::os::windows::io::{FromRawHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr::null_mut;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TokenIsAppContainer};
use windows_sys::Win32::System::Console::{
    GetConsoleWindow, GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, GetCurrentProcess, OpenProcessToken,
};

mod audio;
mod commands;
mod containment;
mod live_video;
use containment::*;
mod options;
mod playback;
mod startup;
mod testing;

use commands::Worker;
use options::ChildOptions;
use playback::Playback;
use startup::inject_fault;

pub(super) fn run(arguments: &[String]) -> Result<(), String> {
    let options = ChildOptions::parse(arguments)?;
    breeze_platform::priority::raise_current_process();
    audio::set_output_muted(options.muted_audio);
    let input_handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let output_handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if !valid_handle(input_handle) || !valid_handle(output_handle) {
        return Err("media IPC standard handles are invalid".into());
    }
    let data_handle = options.data_handle as HANDLE;
    let frame_handle = options.frame_handle as HANDLE;
    if !valid_handle(data_handle) || !valid_handle(frame_handle) {
        return Err("media data or frame handle is invalid".into());
    }
    let input = unsafe { File::from_raw_handle(input_handle as RawHandle) };
    let output = unsafe { File::from_raw_handle(output_handle as RawHandle) };
    let data_input = unsafe { File::from_raw_handle(data_handle as RawHandle) };
    let frame_output = unsafe { File::from_raw_handle(frame_handle as RawHandle) };
    run_protocol(input, output, data_input, frame_output, options)
}

fn run_protocol(
    input: File,
    output: File,
    data_input: File,
    frame_output: File,
    options: ChildOptions,
) -> Result<(), String> {
    if options.fault == Some(MediaStartupFault::Silent) {
        std::thread::sleep(Duration::from_secs(60));
        return Ok(());
    }
    let mut reader = MediaFrameReader::new(input, options.session);
    let BrowserMediaMessage::Hello { nonce, limits } = reader
        .read_browser()
        .map_err(|error| format!("read media hello: {error}"))?
    else {
        return Err("media worker expected Hello as its first message".into());
    };
    if nonce != options.nonce {
        return Err("media bootstrap nonce mismatch".into());
    }
    limits.validate().map_err(|error| error.to_string())?;

    let mut writer = MediaFrameWriter::new(output, options.session);
    if let Some(fault) = options.fault {
        return inject_fault(fault, writer, options.session);
    }
    writer
        .send_worker(&WorkerMediaMessage::Ready {
            nonce,
            containment: containment_report()?,
        })
        .map_err(|error| error.to_string())?;
    Worker::new(
        (reader, writer),
        MediaDataReader::new(data_input, options.session, options.nonce),
        DecodedFrameWriter::new(frame_output, options.session, options.nonce),
        limits,
        options.test_mode,
        options.test_mode || options.silent_audio,
    )
    .run()
}

fn bounded_media_failure(mut error: String) -> String {
    while error.len() > crate::limits::MAX_MEDIA_FAILURE_BYTES {
        error.pop();
    }
    if error.is_empty() {
        "media decode failed".into()
    } else {
        error
    }
}

fn valid_handle(handle: HANDLE) -> bool {
    !handle.is_null() && handle != INVALID_HANDLE_VALUE
}
