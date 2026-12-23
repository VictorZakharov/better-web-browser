//! Finds the DirectX Shader Compiler (DXC) shipped next to the browser.
//!
//! FXC, the compiler inside Windows, takes several times longer on large
//! shaders and refuses some valid ones. It remains the fallback, so a missing
//! or unreadable library costs speed and never WebGPU itself.
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::PCWSTR;

const LIBRARY: &str = "dxcompiler.dll";

/// The library beside `executable`. Never searches `PATH` or the current
/// directory, where another program could have placed a different one.
pub fn beside(executable: &Path) -> Option<PathBuf> {
    let directory = executable.parent()?;
    let mut candidates = vec![directory.join(LIBRARY)];
    // Cargo runs test executables from `deps`, one level below the browser.
    if directory.file_name().is_some_and(|name| name == "deps") {
        candidates.push(directory.parent()?.join(LIBRARY));
    }
    candidates.into_iter().find(|path| path.is_file())
}

/// The absolute path of the compiler once this process has loaded it.
pub(crate) fn loaded() -> Option<&'static str> {
    static LOADED: OnceLock<Option<String>> = OnceLock::new();
    LOADED
        .get_or_init(|| {
            let path = beside(&std::env::current_exe().ok()?)?;
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: `wide` is a null-terminated absolute path. The library
            // stays loaded for the life of the process, as wgpu-hal expects.
            unsafe {
                LoadLibraryExW(
                    PCWSTR(wide.as_ptr()),
                    None,
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            }
            .ok()?;
            path.into_os_string().into_string().ok()
        })
        .as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_browser_directory_is_searched() {
        let root = std::env::temp_dir().join(format!("breeze-dxc-{}", std::process::id()));
        let deps = root.join("deps");
        std::fs::create_dir_all(&deps).unwrap();
        assert_eq!(beside(&root.join("browser.exe")), None);
        std::fs::write(root.join(LIBRARY), b"").unwrap();
        assert_eq!(beside(&root.join("browser.exe")), Some(root.join(LIBRARY)));
        assert_eq!(beside(&deps.join("test.exe")), Some(root.join(LIBRARY)));
        assert_eq!(beside(&root.join("other").join("browser.exe")), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
