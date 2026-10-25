use std::collections::HashSet;
use std::ffi::c_void;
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
#[derive(Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Modifier(i64),
    Regular(i64),
}

/// Hotkey state machine. Pure Rust, no FFI, so transitions are unit-testable.
#[derive(Debug)]
struct State {
    key: Key,
    fn_enabled: bool,
    held: bool,
    physical_keys: HashSet<i64>,
    fn_down: bool,
    fn_eligible: bool,
    left_shift_down: bool,
    right_shift_down: bool,
    suppress_fn_up: bool,
    suppress_space_up: bool,
    recording: u8,
    processing: bool,
    panel_visible: bool,
}

/// Result of one key event: what to report, and whether to swallow the event.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    event: Option<HotkeyEvent>,
    swallow: bool,
}

impl Outcome {
    fn pass(event: Option<HotkeyEvent>) -> Self {
        Self {
            event,
            swallow: false,
        }
    }
}

impl State {
    fn new(hotkey: &str) -> Self {
        Self {
            key: parse(hotkey),
            fn_enabled: hotkey == "Fn",
            held: false,
            physical_keys: HashSet::new(),
            fn_down: false,
            fn_eligible: false,
            left_shift_down: false,
            right_shift_down: false,
            suppress_fn_up: false,
            suppress_space_up: false,
            recording: 0,
            processing: false,
            panel_visible: false,
        }
    }

    fn configure(&mut self, new_key: &str) {
        let parsed_key = parse(new_key);
        let code = match parsed_key {
            Key::Modifier(code) | Key::Regular(code) => code,
        };
        self.held = self.physical_keys.contains(&code);
        self.key = parsed_key;
        self.fn_enabled = new_key == "Fn";
        self.fn_eligible = false;
        self.recording = 0;
    }

    fn recording_failed(&mut self) {
        self.processing = false;
        self.recording = 0;
        self.fn_eligible = false;
        self.suppress_fn_up = false;
    }

    /// Apply one CGEvent (type, keycode, flags) and return the resulting outcome.
    fn step(&mut self, typ: u32, k: i64, flags: u64) -> Outcome {
        use std::mem::replace;

        if matches!(k, 54 | 61 | 62 | 96 | 97 | 98 | 100 | 101 | 103 | 109 | 111) {
            if typ == FLAGS && matches!(k, 54 | 61 | 62) {
                if !self.physical_keys.remove(&k) {
                    self.physical_keys.insert(k);
                }
            } else if typ == DOWN {
                self.physical_keys.insert(k);
            } else if typ == UP {
                self.physical_keys.remove(&k);
            }
        }
        if k == SHIFT && typ == FLAGS {
            self.left_shift_down = !self.left_shift_down;
        } else if k == RIGHT_SHIFT && typ == FLAGS {
            self.right_shift_down = !self.right_shift_down;
        }
        let processing = self.processing;
        if typ == DOWN && k == 53 {
            self.fn_eligible = false;
            let was_recording = replace(&mut self.recording, 0) != 0;
            if self.fn_down {
                self.suppress_fn_up = true;
            }
            if was_recording && !processing {
                return Outcome::pass(Some(HotkeyEvent::Cancelled));
            } else if replace(&mut self.panel_visible, false) {
                return Outcome::pass(Some(HotkeyEvent::Dismissed));
            }
            return Outcome::pass(None);
        }
        if k == FN && typ == FLAGS {
            let is_down = flags & FN_FLAG != 0;
            let was = replace(&mut self.fn_down, is_down);
            if is_down && !was {
                let enabled = self.fn_enabled;
                self.fn_eligible = !processing && enabled;
                if processing || !enabled {
                    return Outcome::pass(None);
                }
                if replace(&mut self.recording, 0) != 0 {
                    self.suppress_fn_up = true;
                    self.fn_eligible = false;
                    return Outcome::pass(Some(HotkeyEvent::Stopped));
                } else if self.left_shift_down
                    || (flags & SHIFT_FLAG != 0 && !self.right_shift_down)
                {
                    self.recording = mode_num(RecordingMode::Translate);
                    return Outcome::pass(Some(HotkeyEvent::Started(RecordingMode::Translate)));
                }
            } else if !is_down && was {
                let eligible = replace(&mut self.fn_eligible, false);
                let suppressed = replace(&mut self.suppress_fn_up, false);
                if !processing
                    && self.fn_enabled
                    && self.recording == 0
                    && eligible
                    && !suppressed
                {
                    self.recording = mode_num(RecordingMode::Dictate);
                    return Outcome::pass(Some(HotkeyEvent::Started(RecordingMode::Dictate)));
                }
            }
            return Outcome::pass(None);
        }
        // Swallow the whole Ask Space press, including auto-repeat key-downs.
        // A leaked repeat types a space over the selection and replaces it.
        if k == SPACE && self.suppress_space_up {
            if typ == UP {
                self.suppress_space_up = false;
            }
            return Outcome {
                event: None,
                swallow: true,
            };
        }
        if processing {
            match self.key {
                Key::Modifier(code) if k == code && typ == FLAGS => {
                    self.held = !self.held;
                }
                Key::Regular(code) if k == code && typ == DOWN => {
                    self.held = true;
                }
                Key::Regular(code) if k == code && typ == UP => {
                    self.held = false;
                }
                _ => {}
            }
            return Outcome::pass(None);
        }
        if self.fn_enabled && self.fn_eligible && self.fn_down && self.recording == 0 {
            let mode = if k == SPACE && typ == DOWN {
                Some(RecordingMode::Ask)
            } else if k == SHIFT && typ == FLAGS && self.left_shift_down && flags & FN_FLAG != 0 {
                Some(RecordingMode::Translate)
            } else {
                None
            };
            if let Some(m) = mode {
                self.recording = mode_num(m);
                if m == RecordingMode::Ask {
                    self.suppress_space_up = true;
                }
                return Outcome {
                    event: Some(HotkeyEvent::Started(m)),
                    swallow: m == RecordingMode::Ask && typ == DOWN,
                };
            }
        }
        // Preserve legacy hold-to-talk custom shortcuts.
        let pressed = match self.key {
            Key::Modifier(code) => {
                if k == code && typ == FLAGS {
                    !self.held
                } else {
                    return Outcome::pass(None);
                }
            }
            Key::Regular(code) => {
                if k == code && typ == DOWN {
                    true
                } else if k == code && typ == UP {
                    false
                } else {
                    return Outcome::pass(None);
                }
            }
        };
        let old = replace(&mut self.held, pressed);
        if pressed && !old && self.recording == 0 {
            self.recording = mode_num(RecordingMode::Dictate);
            Outcome::pass(Some(HotkeyEvent::Started(RecordingMode::Dictate)))
        } else if !pressed && old && replace(&mut self.recording, 0) != 0 {
            Outcome::pass(Some(HotkeyEvent::Stopped))
        } else {
            Outcome::pass(None)
        }
    }
}

struct Ctx {
    state: Mutex<State>,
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
    let outcome = c.state.lock().unwrap().step(typ, k, flags);
    if let Some(e) = outcome.event {
        (c.callback)(e);
    }
    if outcome.swallow {
        std::ptr::null()
    } else {
        event
    }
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
                state: Mutex::new(State::new(&hotkey)),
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
                    let mut state = (*p).state.lock().unwrap();
                    match command {
                        ListenerCommand::Configure(new_key) => state.configure(&new_key),
                        ListenerCommand::Processing(busy) => state.processing = busy,
                        ListenerCommand::PanelVisible(visible) => state.panel_visible = visible,
                        ListenerCommand::RecordingFailed => state.recording_failed(),
                    }
                }
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, true);
            }
        })
        .expect("無法建立快捷鍵監聽執行緒");
    update_tx
}

#[cfg(test)]
mod tests {
    use super::*;

    const ESC: i64 = 53;
    const RIGHT_CTRL: i64 = 62;

    fn fn_down(s: &mut State) -> Outcome {
        s.step(FLAGS, FN, FN_FLAG)
    }
    fn fn_up(s: &mut State) -> Outcome {
        s.step(FLAGS, FN, 0)
    }
    fn started(mode: RecordingMode) -> Outcome {
        Outcome::pass(Some(HotkeyEvent::Started(mode)))
    }

    #[test]
    fn fn_tap_starts_dictate_on_release() {
        let mut s = State::new("Fn");
        assert_eq!(fn_down(&mut s), Outcome::pass(None));
        assert_eq!(fn_up(&mut s), started(RecordingMode::Dictate));
    }

    #[test]
    fn second_fn_press_stops_and_its_release_is_ignored() {
        let mut s = State::new("Fn");
        fn_down(&mut s);
        fn_up(&mut s);
        assert_eq!(fn_down(&mut s), Outcome::pass(Some(HotkeyEvent::Stopped)));
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
        assert_eq!(s.recording, 0);
    }

    #[test]
    fn fn_space_starts_ask_and_swallows_whole_space_press() {
        let mut s = State::new("Fn");
        fn_down(&mut s);
        assert_eq!(
            s.step(DOWN, SPACE, FN_FLAG),
            Outcome {
                event: Some(HotkeyEvent::Started(RecordingMode::Ask)),
                swallow: true,
            }
        );
        let swallowed = Outcome {
            event: None,
            swallow: true,
        };
        // auto-repeat key-down, then key-up
        assert_eq!(s.step(DOWN, SPACE, FN_FLAG), swallowed);
        assert_eq!(s.step(UP, SPACE, FN_FLAG), swallowed);
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
        // later plain spaces pass through
        assert_eq!(s.step(DOWN, SPACE, 0), Outcome::pass(None));
    }

    #[test]
    fn fn_then_left_shift_starts_translate() {
        let mut s = State::new("Fn");
        fn_down(&mut s);
        assert_eq!(
            s.step(FLAGS, SHIFT, FN_FLAG | SHIFT_FLAG),
            started(RecordingMode::Translate)
        );
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
    }

    #[test]
    fn left_shift_then_fn_starts_translate() {
        let mut s = State::new("Fn");
        s.step(FLAGS, SHIFT, SHIFT_FLAG);
        assert_eq!(
            s.step(FLAGS, FN, FN_FLAG | SHIFT_FLAG),
            started(RecordingMode::Translate)
        );
    }

    #[test]
    fn right_shift_then_fn_does_not_translate() {
        let mut s = State::new("Fn");
        s.step(FLAGS, RIGHT_SHIFT, SHIFT_FLAG);
        assert_eq!(s.step(FLAGS, FN, FN_FLAG | SHIFT_FLAG), Outcome::pass(None));
    }

    #[test]
    fn esc_cancels_recording() {
        let mut s = State::new("Fn");
        fn_down(&mut s);
        fn_up(&mut s);
        assert_eq!(
            s.step(DOWN, ESC, 0),
            Outcome::pass(Some(HotkeyEvent::Cancelled))
        );
        assert_eq!(s.recording, 0);
    }

    #[test]
    fn esc_dismisses_visible_panel_once() {
        let mut s = State::new("Fn");
        s.panel_visible = true;
        assert_eq!(
            s.step(DOWN, ESC, 0),
            Outcome::pass(Some(HotkeyEvent::Dismissed))
        );
        assert_eq!(s.step(DOWN, ESC, 0), Outcome::pass(None));
    }

    #[test]
    fn esc_during_fn_hold_suppresses_dictate_on_release() {
        let mut s = State::new("Fn");
        fn_down(&mut s);
        s.step(DOWN, ESC, FN_FLAG);
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
    }

    #[test]
    fn processing_ignores_fn() {
        let mut s = State::new("Fn");
        s.processing = true;
        assert_eq!(fn_down(&mut s), Outcome::pass(None));
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
    }

    #[test]
    fn fn_disabled_for_custom_hotkey() {
        let mut s = State::new("RightCtrl");
        assert_eq!(fn_down(&mut s), Outcome::pass(None));
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
    }

    #[test]
    fn legacy_modifier_is_hold_to_talk() {
        let mut s = State::new("RightCtrl");
        assert_eq!(s.step(FLAGS, RIGHT_CTRL, 0), started(RecordingMode::Dictate));
        assert_eq!(
            s.step(FLAGS, RIGHT_CTRL, 0),
            Outcome::pass(Some(HotkeyEvent::Stopped))
        );
    }

    #[test]
    fn legacy_regular_key_is_hold_to_talk() {
        let mut s = State::new("F5");
        assert_eq!(s.step(DOWN, 96, 0), started(RecordingMode::Dictate));
        assert_eq!(s.step(UP, 96, 0), Outcome::pass(Some(HotkeyEvent::Stopped)));
    }

    #[test]
    fn configure_while_key_physically_held_does_not_start_on_release() {
        let mut s = State::new("Fn");
        s.step(FLAGS, RIGHT_CTRL, 0); // RightCtrl now physically down
        s.configure("RightCtrl");
        assert!(s.held);
        assert!(!s.fn_enabled);
        assert_eq!(s.step(FLAGS, RIGHT_CTRL, 0), Outcome::pass(None));
    }

    #[test]
    fn recording_failed_resets_state() {
        let mut s = State::new("Fn");
        fn_down(&mut s);
        fn_up(&mut s);
        s.processing = true;
        s.recording_failed();
        assert_eq!(s.recording, 0);
        assert!(!s.processing);
        fn_down(&mut s);
        assert_eq!(fn_up(&mut s), started(RecordingMode::Dictate));
    }
}
