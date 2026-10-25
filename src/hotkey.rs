use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{mpsc, Mutex};

pub enum ListenerCommand {
    Configure(String),
    Processing(bool),
    PanelVisible(bool),
    RecordingFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingMode {
    Dictate,
    Translate,
    Ask,
}
pub enum HotkeyEvent {
    Started(RecordingMode),
    Stopped,
    Cancelled,
    Dismissed,
}
const FLAGS: u32 = 12;
const DOWN: u32 = 10;
const UP: u32 = 11;
const DISABLED_TIMEOUT: u32 = 0xFFFFFFFE;
const DISABLED_USER: u32 = 0xFFFFFFFF;
const KEYCODE: u32 = 9;
const PID: u32 = 41;
const FN: i64 = 63;
const SPACE: i64 = 49;
const SHIFT: i64 = 56;
const RIGHT_SHIFT: i64 = 60;
const SHIFT_FLAG: u64 = 0x00020000;
const FN_FLAG: u64 = 0x800000;
type Ref = *const c_void;
type Callback = unsafe extern "C" fn(*const c_void, u32, Ref, *mut c_void) -> Ref;
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        mask: u64,
        callback: Callback,
        info: *mut c_void,
    ) -> Ref;
    fn CGEventTapEnable(tap: Ref, enable: bool);
    fn CGEventGetIntegerValueField(event: Ref, field: u32) -> i64;
    fn CGEventGetFlags(event: Ref) -> u64;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFMachPortCreateRunLoopSource(allocator: *const c_void, port: Ref, order: isize) -> Ref;
    fn CFRunLoopAddSource(rl: Ref, source: Ref, mode: Ref);
    fn CFRunLoopGetCurrent() -> Ref;
    fn CFRunLoopRunInMode(mode: Ref, seconds: f64, return_after_source: bool) -> i32;
    static kCFRunLoopCommonModes: Ref;
    static kCFRunLoopDefaultMode: Ref;
}

#[derive(Clone, Copy)]
enum Key {
    Modifier(i64),
    Regular(i64),
}
struct Ctx {
    key: Mutex<Key>,
    fn_enabled: AtomicBool,
    held: AtomicBool,
    physical_keys: Mutex<HashSet<i64>>,
    fn_down: AtomicBool,
    fn_eligible: AtomicBool,
    left_shift_down: AtomicBool,
    right_shift_down: AtomicBool,
    suppress_fn_up: AtomicBool,
    suppress_space_up: AtomicBool,
    recording: AtomicU8,
    processing: AtomicBool,
    panel_visible: AtomicBool,
    tap: Ref,
    callback: Box<dyn Fn(HotkeyEvent) + Send + Sync>,
}
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}
unsafe extern "C" fn callback(_: *const c_void, typ: u32, event: Ref, data: *mut c_void) -> Ref {
    let c = &*(data as *const Ctx);
    if typ == DISABLED_TIMEOUT || typ == DISABLED_USER {
        CGEventTapEnable(c.tap, true);
        return event;
    }
    if CGEventGetIntegerValueField(event, PID) == std::process::id() as i64 {
        return event;
    }
    let k = CGEventGetIntegerValueField(event, KEYCODE);
    let flags = CGEventGetFlags(event);
    if matches!(k, 54 | 61 | 62 | 96 | 97 | 98 | 100 | 101 | 103 | 109 | 111) {
        let mut physical_keys = c.physical_keys.lock().unwrap();
        if typ == FLAGS && matches!(k, 54 | 61 | 62) {
            if !physical_keys.remove(&k) {
                physical_keys.insert(k);
            }
        } else if typ == DOWN {
            physical_keys.insert(k);
        } else if typ == UP {
            physical_keys.remove(&k);
        }
    }
    if k == SHIFT && typ == FLAGS {
        c.left_shift_down.fetch_xor(true, Ordering::SeqCst);
    } else if k == RIGHT_SHIFT && typ == FLAGS {
        c.right_shift_down.fetch_xor(true, Ordering::SeqCst);
    }
    let processing = c.processing.load(Ordering::SeqCst);
    if typ == DOWN && k == 53 {
        c.fn_eligible.store(false, Ordering::SeqCst);
        let was_recording = c.recording.swap(0, Ordering::SeqCst) != 0;
        if c.fn_down.load(Ordering::SeqCst) {
            c.suppress_fn_up.store(true, Ordering::SeqCst);
        }
        if was_recording && !processing {
            (c.callback)(HotkeyEvent::Cancelled);
        } else if c.panel_visible.swap(false, Ordering::SeqCst) {
            (c.callback)(HotkeyEvent::Dismissed);
        }
        return event;
    }
    if k == FN && typ == FLAGS {
        let is_down = flags & FN_FLAG != 0;
        let was = c.fn_down.swap(is_down, Ordering::SeqCst);
        if is_down && !was {
            let enabled = c.fn_enabled.load(Ordering::SeqCst);
            c.fn_eligible
                .store(!processing && enabled, Ordering::SeqCst);
            if processing || !enabled {
                return event;
            }
            if c.recording.swap(0, Ordering::SeqCst) != 0 {
                c.suppress_fn_up.store(true, Ordering::SeqCst);
                c.fn_eligible.store(false, Ordering::SeqCst);
                (c.callback)(HotkeyEvent::Stopped);
            } else if c.left_shift_down.load(Ordering::SeqCst)
                || (flags & SHIFT_FLAG != 0 && !c.right_shift_down.load(Ordering::SeqCst))
            {
                c.recording.store(2, Ordering::SeqCst);
                (c.callback)(HotkeyEvent::Started(RecordingMode::Translate));
            }
        } else if !is_down && was {
            let eligible = c.fn_eligible.swap(false, Ordering::SeqCst);
            let suppressed = c.suppress_fn_up.swap(false, Ordering::SeqCst);
            if !processing
                && c.fn_enabled.load(Ordering::SeqCst)
                && c.recording.load(Ordering::SeqCst) == 0
                && eligible
                && !suppressed
            {
                c.recording
                    .store(mode_num(RecordingMode::Dictate), Ordering::SeqCst);
                (c.callback)(HotkeyEvent::Started(RecordingMode::Dictate));
            }
        }
        return event;
    }
    // Swallow the whole Ask Space press, including auto-repeat key-downs.
    // A leaked repeat types a space over the selection and replaces it.
    if k == SPACE && c.suppress_space_up.load(Ordering::SeqCst) {
        if typ == UP {
            c.suppress_space_up.store(false, Ordering::SeqCst);
        }
        return std::ptr::null();
    }
    if processing {
        let key = *c.key.lock().unwrap();
        match key {
            Key::Modifier(code) if k == code && typ == FLAGS => {
                c.held.fetch_xor(true, Ordering::SeqCst);
            }
            Key::Regular(code) if k == code && typ == DOWN => {
                c.held.store(true, Ordering::SeqCst);
            }
            Key::Regular(code) if k == code && typ == UP => {
                c.held.store(false, Ordering::SeqCst);
            }
            _ => {}
        }
        return event;
    }
    if c.fn_enabled.load(Ordering::SeqCst)
        && c.fn_eligible.load(Ordering::SeqCst)
        && c.fn_down.load(Ordering::SeqCst)
        && c.recording.load(Ordering::SeqCst) == 0
    {
        let mode = if k == SPACE && typ == DOWN {
            Some(RecordingMode::Ask)
        } else if k == SHIFT
            && typ == FLAGS
            && c.left_shift_down.load(Ordering::SeqCst)
            && flags & FN_FLAG != 0
        {
            Some(RecordingMode::Translate)
        } else {
            None
        };
        if let Some(m) = mode {
            c.recording.store(mode_num(m), Ordering::SeqCst);
            if m == RecordingMode::Ask {
                c.suppress_space_up.store(true, Ordering::SeqCst);
            }
            (c.callback)(HotkeyEvent::Started(m));
            return if m == RecordingMode::Ask && typ == DOWN {
                std::ptr::null()
            } else {
                event
            };
        }
    }
    // Preserve legacy hold-to-talk custom shortcuts.
    let key = *c.key.lock().unwrap();
    let pressed = match key {
        Key::Modifier(code) => {
            if k == code && typ == FLAGS {
                !c.held.load(Ordering::SeqCst)
            } else {
                return event;
            }
        }
        Key::Regular(code) => {
            if k == code && typ == DOWN {
                true
            } else if k == code && typ == UP {
                false
            } else {
                return event;
            }
        }
    };
    let old = c.held.swap(pressed, Ordering::SeqCst);
    if pressed && !old && c.recording.load(Ordering::SeqCst) == 0 {
        c.recording.store(1, Ordering::SeqCst);
        (c.callback)(HotkeyEvent::Started(RecordingMode::Dictate));
    } else if !pressed && old && c.recording.swap(0, Ordering::SeqCst) != 0 {
        (c.callback)(HotkeyEvent::Stopped);
    }
    event
}
fn mode_num(m: RecordingMode) -> u8 {
    match m {
        RecordingMode::Dictate => 1,
        RecordingMode::Translate => 2,
        RecordingMode::Ask => 3,
    }
}
fn parse(s: &str) -> Key {
    match s {
        "RightCmd" => Key::Modifier(54),
        "RightCtrl" => Key::Modifier(62),
        "RightAlt" => Key::Modifier(61),
        "F5" => Key::Regular(96),
        "F6" => Key::Regular(97),
        "F7" => Key::Regular(98),
        "F8" => Key::Regular(100),
        "F9" => Key::Regular(101),
        "F10" => Key::Regular(109),
        "F11" => Key::Regular(103),
        "F12" => Key::Regular(111),
        "Fn" => Key::Regular(-1),
        _ => Key::Regular(96),
    }
}
pub fn start_listener(
    hotkey: String,
    on_event: impl Fn(HotkeyEvent) + Send + Sync + 'static,
) -> mpsc::Sender<ListenerCommand> {
    let (update_tx, update_rx) = mpsc::channel::<ListenerCommand>();
    std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || unsafe {
            let ctx = Box::new(Ctx {
                key: Mutex::new(parse(&hotkey)),
                fn_enabled: AtomicBool::new(hotkey == "Fn"),
                held: AtomicBool::new(false),
                physical_keys: Mutex::new(HashSet::new()),
                fn_down: AtomicBool::new(false),
                fn_eligible: AtomicBool::new(false),
                left_shift_down: AtomicBool::new(false),
                right_shift_down: AtomicBool::new(false),
                suppress_fn_up: AtomicBool::new(false),
                suppress_space_up: AtomicBool::new(false),
                recording: AtomicU8::new(0),
                processing: AtomicBool::new(false),
                panel_visible: AtomicBool::new(false),
                tap: std::ptr::null(),
                callback: Box::new(on_event),
            });
            let p = Box::into_raw(ctx);
            let mask = (1u64 << FLAGS) | (1u64 << DOWN) | (1u64 << UP);
            let tap = CGEventTapCreate(0, 0, 0, mask, callback, p as *mut c_void);
            if tap.is_null() {
                eprintln!("無法建立 CGEventTap，請授權輔助使用與輸入監控");
                drop(Box::from_raw(p));
                return;
            }
            (*p).tap = tap;
            CGEventTapEnable(tap, true);
            let src = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
            CFRunLoopAddSource(CFRunLoopGetCurrent(), src, kCFRunLoopCommonModes);
            loop {
                while let Ok(command) = update_rx.try_recv() {
                    match command {
                        ListenerCommand::Configure(new_key) => {
                            let parsed_key = parse(&new_key);
                            let code = match parsed_key {
                                Key::Modifier(code) | Key::Regular(code) => code,
                            };
                            let currently_held = (*p).physical_keys.lock().unwrap().contains(&code);
                            *(*p).key.lock().unwrap() = parsed_key;
                            (*p).fn_enabled.store(new_key == "Fn", Ordering::SeqCst);
                            (*p).held.store(currently_held, Ordering::SeqCst);
                            (*p).fn_eligible.store(false, Ordering::SeqCst);
                            (*p).recording.store(0, Ordering::SeqCst);
                        }
                        ListenerCommand::Processing(busy) => {
                            (*p).processing.store(busy, Ordering::SeqCst);
                        }
                        ListenerCommand::PanelVisible(visible) => {
                            (*p).panel_visible.store(visible, Ordering::SeqCst);
                        }
                        ListenerCommand::RecordingFailed => {
                            (*p).processing.store(false, Ordering::SeqCst);
                            (*p).recording.store(0, Ordering::SeqCst);
                            (*p).fn_eligible.store(false, Ordering::SeqCst);
                            (*p).suppress_fn_up.store(false, Ordering::SeqCst);
                        }
                    }
                }
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, true);
            }
        })
        .expect("無法建立快捷鍵監聽執行緒");
    update_tx
}
