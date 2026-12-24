//! The monotonic clock that the renderer and browser processes share.

/// Microseconds on the system-wide performance counter, which every process reads alike.
/// https://learn.microsoft.com/windows/win32/sysinfo/acquiring-high-resolution-time-stamps
#[cfg(windows)]
pub fn micros() -> i64 {
    unsafe extern "system" {
        fn QueryPerformanceCounter(value: *mut i64) -> i32;
        fn QueryPerformanceFrequency(value: *mut i64) -> i32;
    }
    static FREQUENCY: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let frequency = *FREQUENCY.get_or_init(|| {
        let mut value = 0;
        // Both calls always succeed on the supported Windows versions.
        unsafe { QueryPerformanceFrequency(&mut value) };
        value.max(1)
    });
    let mut ticks = 0;
    unsafe { QueryPerformanceCounter(&mut ticks) };
    (i128::from(ticks) * 1_000_000 / i128::from(frequency)) as i64
}

/// Other platforms have no separate compositor process, so any monotonic origin serves.
#[cfg(not(windows))]
pub fn micros() -> i64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_micros() as i64
}
