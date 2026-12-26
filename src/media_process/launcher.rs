use crate::limits::{MEDIA_COMMAND_TIMEOUT, MEDIA_SHUTDOWN_TIMEOUT, MEDIA_STARTUP_TIMEOUT};
use crate::media_protocol::{MediaSessionId, Nonce};
use crate::renderer_process::launcher::contained_environment;
use crate::renderer_process::windows::{
    AppContainerSid, InheritedInputPipe, InheritedOutputPipe, LaunchAttributes, PipeSet,
    create_media_job, last_error, random_nonce, raw,
};
use std::fs::{self, File};
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, EXTENDED_STARTUPINFO_PRESENT,
    PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

static NEXT_MEDIA_SESSION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaStartupFault {
    Silent,
    WrongNonce,
    MalformedFrame,
    OversizedFrame,
    IncompatibleVersion,
}

#[derive(Clone, Debug)]
pub struct MediaLaunchOptions {
    pub executable: PathBuf,
    pub startup_timeout: Duration,
    pub command_timeout: Duration,
    pub shutdown_timeout: Duration,
    pub test_mode: bool,
    pub silent_audio: bool,
    pub muted_audio: bool,
    pub startup_fault: Option<MediaStartupFault>,
}

impl MediaLaunchOptions {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            startup_timeout: MEDIA_STARTUP_TIMEOUT,
            command_timeout: MEDIA_COMMAND_TIMEOUT,
            shutdown_timeout: MEDIA_SHUTDOWN_TIMEOUT,
            test_mode: false,
            silent_audio: false,
            muted_audio: false,
            startup_fault: None,
        }
    }

    pub fn current_executable() -> Result<Self, String> {
        std::env::current_exe()
            .map(Self::new)
            .map_err(|error| format!("locate media executable: {error}"))
    }
}

pub(crate) struct LaunchedMediaWorker {
    pub(crate) process: OwnedHandle,
    pub(crate) job: OwnedHandle,
    pub(crate) browser_input: File,
    pub(crate) browser_output: File,
    pub(crate) browser_data_output: File,
    pub(crate) browser_frame_input: File,
    pub(crate) process_id: u32,
    pub(crate) session: MediaSessionId,
    pub(crate) nonce: Nonce,
}

pub(crate) struct MediaWorkerOwner {
    pub(crate) process: OwnedHandle,
    pub(crate) job: OwnedHandle,
}

impl Drop for MediaWorkerOwner {
    fn drop(&mut self) {
        crate::renderer_process::windows::terminate_job(&self.job, 0x4d05);
        crate::renderer_process::windows::wait_for_process(&self.process, Duration::from_secs(2));
    }
}

impl LaunchedMediaWorker {
    pub(crate) fn renderer_handles(&self) -> [windows_sys::Win32::Foundation::HANDLE; 4] {
        [
            self.browser_input.as_raw_handle() as _,
            self.browser_output.as_raw_handle() as _,
            self.browser_data_output.as_raw_handle() as _,
            self.browser_frame_input.as_raw_handle() as _,
        ]
    }

    pub(crate) fn into_owner(self) -> MediaWorkerOwner {
        MediaWorkerOwner {
            process: self.process,
            job: self.job,
        }
    }
}

/// Starts the child with only the listed handles inherited, and returns its process id too.
fn spawn(
    executable: &Path,
    command_line: &str,
    pipes: &PipeSet,
    attributes: &LaunchAttributes,
) -> Result<(OwnedHandle, u32), String> {
    let application = wide_path(executable);
    let mut command_line = wide(command_line);
    let environment = contained_environment(executable)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = raw(&pipes.child_input);
    startup.StartupInfo.hStdOutput = raw(&pipes.child_output);
    startup.StartupInfo.hStdError = raw(&pipes.child_output);
    startup.lpAttributeList = attributes.as_ptr();
    let mut process = PROCESS_INFORMATION::default();
    let flags = CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            null(),
            null(),
            1,
            flags,
            environment.as_ptr().cast(),
            null(),
            &startup.StartupInfo,
            &mut process,
        )
    };
    if created == 0 {
        return Err(last_error("launch contained media worker"));
    }
    unsafe { CloseHandle(process.hThread) };
    let process_handle = unsafe {
        use std::os::windows::io::{FromRawHandle, RawHandle};
        OwnedHandle::from_raw_handle(process.hProcess as RawHandle)
    };
    Ok((process_handle, process.dwProcessId))
}

fn new_session() -> Result<(Nonce, MediaSessionId), String> {
    let nonce = random_nonce()?;
    let session_value = NEXT_MEDIA_SESSION.fetch_add(1, Ordering::Relaxed);
    let session = MediaSessionId::new(session_value)
        .map_err(|error| format!("allocate media session: {error}"))?;
    Ok((nonce, session))
}

pub(crate) fn launch(options: &MediaLaunchOptions) -> Result<LaunchedMediaWorker, String> {
    validate_executable(&options.executable)?;
    let (nonce, session) = new_session()?;
    let pipes = PipeSet::create()?;
    let data_pipe = InheritedInputPipe::create("browser-to-media data")?;
    let frame_pipe = InheritedOutputPipe::create("media-to-browser frame")?;
    let job = create_media_job()?;
    let sid = AppContainerSid::create_media()?;
    let attributes = LaunchAttributes::with_inherited(
        &pipes.child_input,
        &pipes.child_output,
        &[raw(&data_pipe.child_input), raw(&frame_pipe.child_output)],
        &job,
        &sid,
    )?;

    let command_line = command_line(
        options,
        nonce,
        session,
        raw(&data_pipe.child_input) as usize,
        raw(&frame_pipe.child_output) as usize,
    );
    let (process, process_id) = spawn(&options.executable, &command_line, &pipes, &attributes)?;
    drop(pipes.child_input);
    drop(pipes.child_output);
    drop(data_pipe.child_input);
    drop(frame_pipe.child_output);
    Ok(LaunchedMediaWorker {
        process,
        job,
        browser_input: File::from(pipes.browser_input),
        browser_output: File::from(pipes.browser_output),
        browser_data_output: File::from(data_pipe.browser_output),
        browser_frame_input: File::from(frame_pipe.browser_input),
        process_id,
        session,
        nonce,
    })
}

fn validate_executable(path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("media executable path must be absolute".into());
    }
    let metadata = fs::metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!(
                "media executable does not exist: {}: {error}",
                path.display()
            )
        } else {
            format!("inspect media executable {}: {error}", path.display())
        }
    })?;
    if !metadata.is_file() {
        return Err(format!(
            "media executable is not a file: {}",
            path.display()
        ));
    }
    Ok(())
}

fn command_line(
    options: &MediaLaunchOptions,
    nonce: Nonce,
    session: MediaSessionId,
    data_handle: usize,
    frame_handle: usize,
) -> String {
    let mut command = format!(
        "\"{}\" --media-process --media-nonce {} --media-session {} --media-data-handle {} --media-frame-handle {}",
        options.executable.display(),
        nonce.to_hex(),
        session.get(),
        data_handle,
        frame_handle,
    );
    if options.test_mode {
        command.push_str(" --media-test-mode");
    }
    if options.silent_audio {
        command.push_str(" --media-silent-audio");
    }
    if options.muted_audio {
        command.push_str(" --media-muted-audio");
    }
    if let Some(fault) = options.startup_fault {
        command.push_str(" --media-startup-fault ");
        command.push_str(match fault {
            MediaStartupFault::Silent => "silent",
            MediaStartupFault::WrongNonce => "wrong-nonce",
            MediaStartupFault::MalformedFrame => "malformed",
            MediaStartupFault::OversizedFrame => "oversized",
            MediaStartupFault::IncompatibleVersion => "incompatible",
        });
    }
    command
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_is_hidden_role_bound_and_nonce_bound() {
        let mut options = MediaLaunchOptions::new(PathBuf::from("C:\\Breeze\\browser.exe"));
        options.silent_audio = true;
        options.muted_audio = true;
        let nonce = Nonce::new([3; 32]);
        let line = command_line(&options, nonce, MediaSessionId::new(7).unwrap(), 42, 43);
        assert!(line.contains("--media-process"));
        assert!(line.contains("--media-nonce"));
        assert!(line.contains("--media-session 7"));
        assert!(line.contains("--media-data-handle 42"));
        assert!(line.contains("--media-frame-handle 43"));
        assert!(line.contains("--media-silent-audio"));
        assert!(line.contains("--media-muted-audio"));
        assert!(!line.contains("--benchmark"));
    }
}
