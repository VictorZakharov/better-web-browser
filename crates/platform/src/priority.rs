//! Raises work that shows video frames above ordinary work.
//!
//! A frame at 60 a second has 17 ms to get from the decoder to the window, through short steps in
//! three processes. While other programs keep every processor busy, an ordinary thread can wait
//! longer than that for its turn at each step.
//! <https://learn.microsoft.com/windows/win32/procthread/scheduling-priorities>
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetCurrentThread, SetPriorityClass,
    SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
};

/// For a thread that only passes frames on. Without it frames are later, so a failure is ignored.
pub fn raise_current_thread() {
    // SAFETY: the pseudo handle is always valid for the calling thread.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
}

/// For a process that only decodes and plays media, with the threads that the decoders start.
pub fn raise_current_process() {
    // SAFETY: the pseudo handle is always valid for the calling process.
    unsafe { SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) };
}
