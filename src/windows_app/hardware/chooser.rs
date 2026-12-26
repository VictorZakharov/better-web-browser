//! The window in which the user picks a device. It belongs to the browser window and shows which
//! site asks; the list grows while devices are found.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const LIST: i32 = 100;
const TIMER: usize = 1;
const REFRESH_MILLIS: u32 = 200;
const MAX_CHOICES: usize = 256;
/// Where a dialog keeps its own data, after its result and its procedure.
const DIALOG_DATA: i32 = 2 * size_of::<isize>() as i32;

/// Devices by a number of the caller's choosing, with the names that the user sees.
type Rows = Vec<(u64, String)>;

/// The devices on offer, and how often they have changed.
#[derive(Clone, Default)]
pub(super) struct Choices(Arc<Mutex<(u64, Rows)>>);

impl Choices {
    /// A number for a device that has none of its own.
    pub(super) fn next_key(&self) -> u64 {
        static LAST: AtomicU64 = AtomicU64::new(0);
        LAST.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub(super) fn offer(&self, key: u64, label: &str) {
        let label = readable(label);
        let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match list.1.iter().position(|(known, _)| *known == key) {
            Some(row) if list.1[row].1 == label => return,
            Some(row) => list.1[row].1 = label,
            None if list.1.len() >= MAX_CHOICES => return,
            None => list.1.push((key, label)),
        }
        list.0 += 1;
    }

    pub(super) fn withdraw(&self, key: u64) {
        let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let before = list.1.len();
        list.1.retain(|(known, _)| *known != key);
        if list.1.len() != before {
            list.0 += 1;
        }
    }

    pub(super) fn changed_since(&self, version: u64) -> Option<(u64, Rows)> {
        let list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        (list.0 != version).then(|| list.clone())
    }
}

/// A device names itself, so the name must not pass for something else in the list.
fn readable(label: &str) -> String {
    const MAX_CHARACTERS: usize = 80;
    let direction = |character| matches!(character, '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let text: String = label
        .chars()
        .filter(|character| !character.is_control() && !direction(*character))
        .take(MAX_CHARACTERS)
        .collect();
    match text.trim() {
        "" => "Unnamed device".into(),
        text => text.into(),
    }
}

/// Closes the window from elsewhere, for example because the page has gone.
#[derive(Clone, Default)]
pub(super) struct Closer(Arc<AtomicBool>);

impl Closer {
    pub(super) fn close(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub(super) fn is_closed(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

struct Dialog {
    choices: Choices,
    closer: Closer,
    shown: u64,
    chosen: Option<u64>,
}

/// Shows the window and waits, on this thread, for the user. The browser window goes on painting.
pub(super) fn choose(
    owner: usize,
    question: &str,
    choices: Choices,
    closer: Closer,
) -> Option<u64> {
    let template = template(question);
    let mut dialog = Dialog {
        choices,
        closer,
        // No list has this version, so that the first look fills the window.
        shown: u64::MAX,
        chosen: None,
    };
    // SAFETY: The template is aligned and complete, and `dialog` outlives the modal call, which
    // alone uses it.
    unsafe {
        DialogBoxIndirectParamW(
            GetModuleHandleW(std::ptr::null()),
            template.as_ptr().cast(),
            owner as HWND,
            Some(procedure),
            (&raw mut dialog) as LPARAM,
        );
    }
    dialog.chosen
}

/// SAFETY: Windows calls this for the dialog of `choose`, on the thread that waits there.
unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        if message == WM_INITDIALOG {
            SetWindowLongPtrW(window, DIALOG_DATA, lparam);
            SetTimer(window, TIMER, REFRESH_MILLIS, None);
            (*(lparam as *mut Dialog)).refresh(window);
            return 1;
        }
        let dialog = GetWindowLongPtrW(window, DIALOG_DATA) as *mut Dialog;
        if dialog.is_null() {
            return 0;
        }
        let command = (wparam & 0xffff) as i32;
        let notification = (wparam >> 16) as u32 & 0xffff;
        match message {
            WM_TIMER if (*dialog).closer.is_closed() => {
                EndDialog(window, 0);
            }
            WM_TIMER => (*dialog).refresh(window),
            WM_COMMAND if command == IDCANCEL => {
                EndDialog(window, 0);
            }
            WM_COMMAND if command == IDOK || (command == LIST && notification == LBN_DBLCLK) => {
                (*dialog).chosen = selected(window);
                if (*dialog).chosen.is_some() {
                    EndDialog(window, 0);
                }
            }
            WM_COMMAND if command == LIST => enable_button(window),
            _ => return 0,
        }
        1
    }
}

impl Dialog {
    /// Fills the list anew when it has changed, and keeps what the user has selected.
    unsafe fn refresh(&mut self, window: HWND) {
        let Some((version, choices)) = self.choices.changed_since(self.shown) else {
            return;
        };
        self.shown = version;
        unsafe {
            let kept = selected(window);
            SendDlgItemMessageW(window, LIST, WM_SETREDRAW, 0, 0);
            SendDlgItemMessageW(window, LIST, LB_RESETCONTENT, 0, 0);
            for (key, label) in choices {
                let text = wide(&label);
                let row =
                    SendDlgItemMessageW(window, LIST, LB_ADDSTRING, 0, text.as_ptr() as LPARAM);
                if row >= 0 {
                    SendDlgItemMessageW(window, LIST, LB_SETITEMDATA, row as WPARAM, key as LPARAM);
                    if kept == Some(key) {
                        SendDlgItemMessageW(window, LIST, LB_SETCURSEL, row as WPARAM, 0);
                    }
                }
            }
            SendDlgItemMessageW(window, LIST, WM_SETREDRAW, 1, 0);
            windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                GetDlgItem(window, LIST),
                std::ptr::null(),
                1,
            );
            enable_button(window);
        }
    }
}

unsafe fn selected(window: HWND) -> Option<u64> {
    unsafe {
        let row = SendDlgItemMessageW(window, LIST, LB_GETCURSEL, 0, 0);
        (row >= 0)
            .then(|| SendDlgItemMessageW(window, LIST, LB_GETITEMDATA, row as WPARAM, 0) as u64)
    }
}

unsafe fn enable_button(window: HWND) {
    unsafe {
        let enabled = selected(window).is_some();
        EnableWindow(GetDlgItem(window, IDOK), enabled.into());
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The dialog's description in memory, in dialog units.
/// https://learn.microsoft.com/windows/win32/dlgbox/using-dialog-boxes
fn template(question: &str) -> Vec<u32> {
    const BUTTON: u16 = 0x80;
    const STATIC: u16 = 0x82;
    const LISTBOX: u16 = 0x83;
    let child = WS_CHILD | WS_VISIBLE;
    let items = [
        (child, [10, 8, 220, 20], -1, STATIC, question),
        (
            child
                | WS_BORDER
                | WS_VSCROLL
                | WS_TABSTOP
                | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32,
            [10, 32, 220, 110],
            LIST,
            LISTBOX,
            "",
        ),
        (
            child | WS_TABSTOP | WS_DISABLED | BS_DEFPUSHBUTTON as u32,
            [126, 150, 50, 14],
            IDOK,
            BUTTON,
            "Connect",
        ),
        (
            child | WS_TABSTOP | BS_PUSHBUTTON as u32,
            [180, 150, 50, 14],
            IDCANCEL,
            BUTTON,
            "Cancel",
        ),
    ];
    let mut words = Words::default();
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
    words.long(style | (DS_MODALFRAME | DS_SETFONT | DS_CENTER) as u32);
    words.long(0);
    words.0.push(items.len() as u16);
    words.0.extend([0, 0, 240, 172]);
    // Neither a menu nor a window class of its own.
    words.0.extend([0, 0]);
    words.0.extend(wide("Choose a device"));
    words.0.push(9);
    words.0.extend(wide("Segoe UI"));
    for (style, place, identifier, class, text) in items {
        if words.0.len() % 2 == 1 {
            words.0.push(0);
        }
        words.long(style);
        words.long(0);
        words.0.extend(place);
        words.0.push(identifier as u16);
        words.0.extend([0xffff, class]);
        words.0.extend(wide(text));
        words.0.push(0);
    }
    words
        .0
        .chunks(2)
        .map(|pair| u32::from(pair[0]) | u32::from(*pair.get(1).unwrap_or(&0)) << 16)
        .collect()
}

#[derive(Default)]
struct Words(Vec<u16>);

impl Words {
    fn long(&mut self, value: u32) {
        self.0.extend([value as u16, (value >> 16) as u16]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_changes_only_when_a_device_does() {
        let choices = Choices::default();
        choices.offer(1, "Lamp");
        let (version, list) = choices.changed_since(u64::MAX).unwrap();
        assert_eq!(list, [(1, "Lamp".to_string())]);
        choices.offer(1, "Lamp");
        choices.withdraw(9);
        assert!(choices.changed_since(version).is_none());
        choices.offer(1, "Kitchen lamp");
        choices.offer(2, "Band");
        let (version, list) = choices.changed_since(version).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].1, "Kitchen lamp");
        choices.withdraw(1);
        assert_eq!(choices.changed_since(version).unwrap().1.len(), 1);
    }

    #[test]
    fn names_from_devices_are_plain_short_text() {
        assert_eq!(readable("  Band\r\n\u{202e}7 "), "Band7");
        assert_eq!(readable("\u{7}"), "Unnamed device");
        assert_eq!(readable(&"x".repeat(500)).len(), 80);
    }

    /// Windows itself reads the description, without showing the window.
    #[test]
    fn windows_accepts_the_description() {
        unsafe extern "system" fn ignore(_: HWND, _: u32, _: WPARAM, _: LPARAM) -> isize {
            0
        }
        let template = template("https://example.test wants to use a USB device");
        // SAFETY: The template is complete; the window is destroyed before it goes away.
        unsafe {
            let window = CreateDialogIndirectParamW(
                GetModuleHandleW(std::ptr::null()),
                template.as_ptr().cast(),
                std::ptr::null_mut(),
                Some(ignore),
                0,
            );
            assert!(!window.is_null());
            assert_eq!(IsWindowVisible(window), 0);
            let mut dialog = Dialog {
                choices: Choices::default(),
                closer: Closer::default(),
                shown: u64::MAX,
                chosen: None,
            };
            dialog.choices.offer(5, "Lamp");
            dialog.choices.offer(7, "Band");
            dialog.refresh(window);
            assert_eq!(SendDlgItemMessageW(window, LIST, LB_GETCOUNT, 0, 0), 2);
            assert_eq!(selected(window), None);
            SendDlgItemMessageW(window, LIST, LB_SETCURSEL, 1, 0);
            assert_eq!(selected(window), Some(7));
            // The selection stays with its device when the list changes around it.
            dialog.choices.withdraw(5);
            dialog.refresh(window);
            assert_eq!(selected(window), Some(7));
            DestroyWindow(window);
        }
    }
}
