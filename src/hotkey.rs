use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

pub enum HotkeyEvent {
    Pressed,
    Released,
    Cancelled,
}

// CGEventType
const EVENT_FLAGS_CHANGED: u32 = 12;
const EVENT_KEY_DOWN: u32 = 10;
const EVENT_KEY_UP: u32 = 11;
// System disables the tap when the callback is too slow
const EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFFFFFE;
const EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFFFFFF;

// CGEventField
const FIELD_KEYCODE: u32 = 9;
const FIELD_SOURCE_UNIX_PID: u32 = 41; // kCGEventSourceUnixProcessID


type CGEventRef = *const c_void;
type CFMachPortRef = *const c_void;
type CFRunLoopSourceRef = *const c_void;
type CFRunLoopRef = *const c_void;
type CFStringRef = *const c_void;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: unsafe extern "C" fn(*const c_void, u32, CGEventRef, *mut c_void) -> CGEventRef,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFMachPortCreateRunLoopSource(
        allocator: *const c_void,
        port: CFMachPortRef,
        order: isize,
    ) -> CFRunLoopSourceRef;
    fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopRun();
    static kCFRunLoopCommonModes: CFStringRef;
}

#[derive(Clone, Copy)]
enum KeyKind {
    /// Modifier key (Cmd/Ctrl/Option): detected via kCGEventFlagsChanged
    Modifier { keycode: i64 },
    /// Regular key (F5–F12): detected via kCGEventKeyDown / kCGEventKeyUp
    Regular { keycode: i64 },
}

struct Ctx {
    key: KeyKind,
    is_held: AtomicBool,
    // Stored so tap_callback can re-enable if system disables the tap
    tap: CFMachPortRef,
    callback: Box<dyn Fn(HotkeyEvent) + Send + Sync>,
}

// CFMachPortRef is an opaque pointer — safe to send across threads
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}

unsafe extern "C" fn tap_callback(
    _proxy: *const c_void,
    event_type: u32,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef {
    let ctx = &*(user_info as *const Ctx);

    // Re-enable tap if system disabled it (e.g. callback too slow)
    if event_type == EVENT_TAP_DISABLED_BY_TIMEOUT
        || event_type == EVENT_TAP_DISABLED_BY_USER_INPUT
    {
        CGEventTapEnable(ctx.tap, true);
        return event;
    }

    // Ignore events synthesized by our own process (e.g. enigo's Cmd+V)
    let src_pid = CGEventGetIntegerValueField(event, FIELD_SOURCE_UNIX_PID);
    if src_pid != 0 && src_pid == std::process::id() as i64 {
        return event;
    }

    let keycode = CGEventGetIntegerValueField(event, FIELD_KEYCODE);

    // Esc (keycode 53) during recording → cancel without transcribing
    if event_type == EVENT_KEY_DOWN && keycode == 53 {
        if ctx.is_held.swap(false, Ordering::SeqCst) {
            (ctx.callback)(HotkeyEvent::Cancelled);
        }
        return event;
    }

    let pressed = match ctx.key {
        KeyKind::Modifier { keycode: kc } => {
            if keycode != kc || event_type != EVENT_FLAGS_CHANGED {
                return event;
            }
            // Use is_held to detect direction — avoids aggregate-flag ambiguity
            // when both left and right modifier are held simultaneously
            !ctx.is_held.load(Ordering::SeqCst)
        }
        KeyKind::Regular { keycode: kc } => {
            if keycode != kc {
                return event;
            }
            match event_type {
                EVENT_KEY_DOWN => true,
                EVENT_KEY_UP => false,
                _ => return event,
            }
        }
    };

    let was_held = ctx.is_held.swap(pressed, Ordering::SeqCst);
    if pressed && !was_held {
        (ctx.callback)(HotkeyEvent::Pressed);
    } else if !pressed && was_held {
        (ctx.callback)(HotkeyEvent::Released);
    }

    event
}

pub fn start_listener(hotkey: String, on_event: impl Fn(HotkeyEvent) + Send + Sync + 'static) {
    let key = parse_key(&hotkey);

    std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || {
            // Placeholder — will be filled after CGEventTapCreate
            let ctx = Box::new(Ctx {
                key,
                is_held: AtomicBool::new(false),
                tap: std::ptr::null(),
                callback: Box::new(on_event),
            });
            let ctx_ptr = Box::into_raw(ctx);

            let mask = (1u64 << EVENT_FLAGS_CHANGED)
                | (1u64 << EVENT_KEY_DOWN)
                | (1u64 << EVENT_KEY_UP);

            unsafe {
                let tap = CGEventTapCreate(
                    0, // kCGHIDEventTap
                    0, // kCGHeadInsertEventTap
                    0, // kCGEventTapOptionDefault
                    mask,
                    tap_callback,
                    ctx_ptr as *mut c_void,
                );

                if tap.is_null() {
                    eprintln!(
                        "⚠️  無法建立 CGEventTap，請至 系統設定 → 隱私權與安全性 → \
                         輔助使用（及輸入監控）授權 Rtype"
                    );
                    drop(Box::from_raw(ctx_ptr));
                    return;
                }

                // Store tap handle so callback can re-enable it if disabled
                (*ctx_ptr).tap = tap;

                CGEventTapEnable(tap, true);
                let source = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
                let rl = CFRunLoopGetCurrent();
                CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
                CFRunLoopRun();

                drop(Box::from_raw(ctx_ptr));
            }
        })
        .expect("無法建立快捷鍵監聽執行緒");
}

fn parse_key(s: &str) -> KeyKind {
    match s {
        "RightCmd"  => KeyKind::Modifier { keycode: 54 },
        "RightCtrl" => KeyKind::Modifier { keycode: 62 },
        "RightAlt"  => KeyKind::Modifier { keycode: 61 },
        "F5"  => KeyKind::Regular { keycode: 96  },
        "F6"  => KeyKind::Regular { keycode: 97  },
        "F7"  => KeyKind::Regular { keycode: 98  },
        "F8"  => KeyKind::Regular { keycode: 100 },
        "F9"  => KeyKind::Regular { keycode: 101 },
        "F10" => KeyKind::Regular { keycode: 109 },
        "F11" => KeyKind::Regular { keycode: 103 },
        "F12" => KeyKind::Regular { keycode: 111 },
        _ => {
            eprintln!("未知快捷鍵 '{}'，使用 F5", s);
            KeyKind::Regular { keycode: 96 }
        }
    }
}
