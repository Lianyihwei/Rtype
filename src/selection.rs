use std::ffi::{c_char, c_void};

use enigo::Keyboard;

type AXUIElementRef = *const c_void;
type CFStringRef = *const c_void;
type CFTypeRef = *const c_void;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementCopyAttributeValue(
        e: AXUIElementRef,
        name: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementSetMessagingTimeout(e: AXUIElementRef, timeout: f32) -> i32;
    fn AXUIElementGetPid(e: AXUIElementRef, pid: *mut i32) -> i32;
    fn AXIsProcessTrusted() -> bool;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: CFTypeRef);
    fn CFRetain(value: CFTypeRef) -> CFTypeRef;
    fn CFGetTypeID(value: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFStringGetCString(s: CFStringRef, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
}

struct CfOwned(CFTypeRef);

impl CfOwned {
    fn new(value: CFTypeRef) -> Option<Self> {
        (!value.is_null()).then_some(Self(value))
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

/// A retained snapshot of the element focused when Ask Anything starts.
pub struct FocusedElement(CfOwned);
unsafe impl Send for FocusedElement {}

impl Clone for FocusedElement {
    fn clone(&self) -> Self {
        unsafe { Self(CfOwned::new(CFRetain(self.0 .0)).expect("retained AX element")) }
    }
}

/// Capture the currently focused element. Call this at Ask mode entry so a
/// later App switch cannot change which element is queried.
pub fn focused_element() -> Option<FocusedElement> {
    unsafe {
        if !AXIsProcessTrusted() {
            return None;
        }
        let system = CfOwned::new(AXUIElementCreateSystemWide())?;
        if AXUIElementSetMessagingTimeout(system.0 as AXUIElementRef, 0.25) != 0 {
            return None;
        }
        let element = copy_attribute(system.0 as AXUIElementRef, "AXFocusedUIElement")?;
        if AXUIElementSetMessagingTimeout(element.0 as AXUIElementRef, 0.25) != 0 {
            return None;
        }
        Some(FocusedElement(element))
    }
}

/// Whether the captured element is a password field.
pub fn is_secure(element: &FocusedElement) -> bool {
    unsafe {
        let element_ref = element.0 .0 as AXUIElementRef;
        let _ = AXUIElementSetMessagingTimeout(element_ref, 0.25);

        let role = copy_attribute(element_ref, "AXRole");
        let subrole = copy_attribute(element_ref, "AXSubrole");
        role.as_ref().and_then(|v| cf_string(v.0)).as_deref() == Some("AXSecureTextField")
            || subrole.as_ref().and_then(|v| cf_string(v.0)).as_deref() == Some("AXSecureTextField")
    }
}

/// Bring the App that owns the captured element back to the front, so a paste
/// lands there even after a click on the Rtype panel activated Rtype.
pub fn activate_owner(element: &FocusedElement) {
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::msg_send;

    let mut pid: i32 = 0;
    if unsafe { AXUIElementGetPid(element.0 .0 as AXUIElementRef, &mut pid) } != 0 {
        return;
    }
    let Some(cls) = AnyClass::get(c"NSRunningApplication") else {
        return;
    };
    unsafe {
        let app: *mut AnyObject = msg_send![cls, runningApplicationWithProcessIdentifier: pid];
        if let Some(app) = app.as_ref() {
            // NSApplicationActivateIgnoringOtherApps
            let _: bool = msg_send![app, activateWithOptions: 1usize << 1];
        }
    }
}

/// Read selected text from the captured element. Failures become voice-only.
pub fn selected_text(element: &FocusedElement) -> Option<String> {
    if is_secure(element) {
        return None;
    }
    unsafe {
        let element_ref = element.0 .0 as AXUIElementRef;
        let selected = copy_attribute(element_ref, "AXSelectedText")?;
        cf_string(selected.0)
            .filter(|s| !s.trim().is_empty())
            .map(limit_selection)
    }
}

/// Cap selection context at SELECTION_MAX_CHARS for both read paths.
fn limit_selection(text: String) -> String {
    text.chars().take(SELECTION_MAX_CHARS).collect()
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceFlagsState(state: i32) -> u64;
    fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
}

const FN_FLAG: u64 = 0x80_0000;
const SHIFT_FLAG: u64 = 0x2_0000;
const SPACE_KEY: u16 = 49;
const SELECTION_MAX_CHARS: usize = 20_000;

/// Copy the current selection with Cmd+C and read it from the clipboard.
/// Used when Accessibility does not expose the selection (e.g. Ghostty).
/// Waits up to `max_wait` for the hotkey to be released first.
pub fn copy_selection(max_wait: std::time::Duration) -> Option<String> {
    wait_for_hotkey_release(max_wait)?;

    let _lock = crate::inject::CLIPBOARD_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut clipboard = arboard::Clipboard::new().ok()?;
    // Only text can be restored; skip the probe if the clipboard holds an image
    // or files, otherwise the user's clipboard would be lost.
    let backup = match clipboard.get_text() {
        Ok(text) => Some(text),
        Err(arboard::Error::ContentNotAvailable) if clipboard.get_image().is_err() => None,
        Err(_) => return None,
    };
    // Restore clipboard on any exit path (normal return, early ?, or panic)
    let _guard = ClipboardRestore {
        backup: backup.clone(),
    };

    let sentinel = format!(
        "rtype-selection-probe-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos()
    );
    clipboard.set_text(sentinel.clone()).ok()?;

    let mut enigo = enigo::Enigo::new(&enigo::Settings::default()).ok()?;
    if enigo
        .key(enigo::Key::Meta, enigo::Direction::Press)
        .is_err()
    {
        return None;
    }
    let click_result = enigo.key(enigo::Key::Unicode('c'), enigo::Direction::Click);
    let _ = enigo.key(enigo::Key::Meta, enigo::Direction::Release);
    click_result.ok()?;

    let mut copied = None;
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        if let Ok(text) = clipboard.get_text() {
            if text != sentinel {
                copied = Some(text);
                break;
            }
        }
    }

    copied.filter(|s| !s.trim().is_empty()).map(limit_selection)
}

// Shift too: Cmd+C with Shift still held becomes Cmd+Shift+C.
fn wait_for_hotkey_release(max_wait: std::time::Duration) -> Option<()> {
    let deadline = std::time::Instant::now() + max_wait;
    loop {
        let flags = unsafe { CGEventSourceFlagsState(1) };
        let modifier_down = flags & (FN_FLAG | SHIFT_FLAG) != 0;
        let space_down = unsafe { CGEventSourceKeyState(1, SPACE_KEY) };
        if !modifier_down && !space_down {
            return Some(());
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

struct ClipboardRestore {
    backup: Option<String>,
}

impl Drop for ClipboardRestore {
    fn drop(&mut self) {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            match &self.backup {
                Some(prev) => {
                    let _ = cb.set_text(prev.clone());
                }
                None => {
                    let _ = cb.clear();
                }
            }
        }
    }
}

unsafe fn copy_attribute(element: AXUIElementRef, name: &str) -> Option<CfOwned> {
    let attribute = CfOwned::new(ax_attr(name)?)?;
    let mut value: CFTypeRef = std::ptr::null();
    let status = AXUIElementCopyAttributeValue(element, attribute.0, &mut value);
    if status != 0 {
        return None;
    }
    CfOwned::new(value)
}

unsafe fn ax_attr(name: &str) -> Option<CFStringRef> {
    let name = std::ffi::CString::new(name).ok()?;
    let value = CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), 0x08000100);
    (!value.is_null()).then_some(value)
}

unsafe fn cf_string(value: CFTypeRef) -> Option<String> {
    if value.is_null() || CFGetTypeID(value) != CFStringGetTypeID() {
        return None;
    }
    // UTF-8 conversion is bounded to avoid unbounded context allocation.
    let mut buffer = vec![0u8; 1024 * 1024];
    if !CFStringGetCString(
        value,
        buffer.as_mut_ptr() as *mut c_char,
        buffer.len() as isize,
        0x08000100,
    ) {
        return None;
    }
    let len = buffer.iter().position(|b| *b == 0)?;
    String::from_utf8(buffer[..len].to_vec()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_selection_caps_by_chars_not_bytes() {
        let long = "字".repeat(SELECTION_MAX_CHARS + 5);
        let limited = limit_selection(long);
        assert_eq!(limited.chars().count(), SELECTION_MAX_CHARS);
    }

    #[test]
    fn limit_selection_keeps_short_text() {
        assert_eq!(limit_selection("hello".into()), "hello");
    }
}
