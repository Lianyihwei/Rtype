use std::ffi::c_void;
use std::sync::{mpsc, Mutex};

pub enum ListenerCommand {
    Processing(bool),
    Panel(Panel),
    RecordingFailed,
    /// The app dropped the recording (Translate tap with a selection).
    RecordingDiscarded,
}

/// Which result panel is on screen. Esc dismisses any panel; Enter is only
/// captured for the Translate panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    None,
    Ask,
    Translate,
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
    /// Fn+Left Shift released within TAP_MS: recording keeps running until the
    /// app decides between selection translation and voice translation.
    TranslateTapped,
    Stopped,
    Cancelled,
    Dismissed,
    /// Enter on the Translate panel.
    Confirmed,
}
/// Fn+Left Shift released sooner than this is a tap; later is a hold.
const TAP_MS: u64 = 350;
const RETURN: i64 = 36;
const KEYPAD_ENTER: i64 = 76;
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

/// Hotkey state machine. Pure Rust, no FFI, so transitions are unit-testable.
#[derive(Debug)]
struct State {
    fn_down: bool,
    fn_eligible: bool,
    left_shift_down: bool,
    right_shift_down: bool,
    suppress_fn_up: bool,
    suppress_space_up: bool,
    recording: u8,
    processing: bool,
    panel: Panel,
    /// Time (ms) the Fn+Left Shift combo started; None once a key is released.
    translate_since: Option<u64>,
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
    fn new() -> Self {
        Self {
            fn_down: false,
            fn_eligible: false,
            left_shift_down: false,
            right_shift_down: false,
            suppress_fn_up: false,
            suppress_space_up: false,
            recording: 0,
            processing: false,
            panel: Panel::None,
            translate_since: None,
        }
    }

    fn recording_failed(&mut self) {
        self.processing = false;
        self.recording = 0;
        self.fn_eligible = false;
        self.suppress_fn_up = false;
        self.translate_since = None;
    }

    fn start_translate(&mut self, now: u64) -> Outcome {
        self.recording = mode_num(RecordingMode::Translate);
        self.translate_since = Some(now);
        Outcome::pass(Some(HotkeyEvent::Started(RecordingMode::Translate)))
    }

    /// Apply one CGEvent (type, keycode, flags) at `now` (ms, monotonic) and
    /// return the resulting outcome.
    fn step(&mut self, typ: u32, k: i64, flags: u64, now: u64) -> Outcome {
        use std::mem::replace;

        if k == SHIFT && typ == FLAGS {
            self.left_shift_down = !self.left_shift_down;
        } else if k == RIGHT_SHIFT && typ == FLAGS {
            self.right_shift_down = !self.right_shift_down;
        }
        let processing = self.processing;
        // The first Fn or Left Shift release ends the combo: tap or hold.
        if let Some(since) = self.translate_since {
            let shift_up = k == SHIFT && typ == FLAGS && !self.left_shift_down;
            let fn_up = k == FN && typ == FLAGS && flags & FN_FLAG == 0;
            if shift_up || fn_up {
                self.translate_since = None;
                self.fn_eligible = false;
                if fn_up {
                    self.fn_down = false;
                    self.suppress_fn_up = false;
                }
                if processing || self.recording != mode_num(RecordingMode::Translate) {
                    return Outcome::pass(None);
                }
                if now.saturating_sub(since) < TAP_MS {
                    return Outcome::pass(Some(HotkeyEvent::TranslateTapped));
                }
                self.recording = 0;
                return Outcome::pass(Some(HotkeyEvent::Stopped));
            }
        }
        if typ == DOWN && k == 53 {
            self.fn_eligible = false;
            self.translate_since = None;
            if self.fn_down {
                self.suppress_fn_up = true;
            }
            // While processing, the app may still own a live recording (Translate
            // tap deciding on the selection), so keep the listener in sync with it.
            let was_recording = !processing && replace(&mut self.recording, 0) != 0;
            if was_recording {
                return Outcome::pass(Some(HotkeyEvent::Cancelled));
            } else if replace(&mut self.panel, Panel::None) != Panel::None {
                return Outcome::pass(Some(HotkeyEvent::Dismissed));
            }
            return Outcome::pass(None);
        }
        if typ == DOWN && (k == RETURN || k == KEYPAD_ENTER) && self.panel == Panel::Translate {
            self.panel = Panel::None;
            return Outcome {
                event: Some(HotkeyEvent::Confirmed),
                swallow: true,
            };
        }
        if k == FN && typ == FLAGS {
            let is_down = flags & FN_FLAG != 0;
            let was = replace(&mut self.fn_down, is_down);
            if is_down && !was {
                self.fn_eligible = !processing;
                if processing {
                    return Outcome::pass(None);
                }
                if replace(&mut self.recording, 0) != 0 {
                    self.suppress_fn_up = true;
                    self.fn_eligible = false;
                    return Outcome::pass(Some(HotkeyEvent::Stopped));
                } else if self.left_shift_down
                    || (flags & SHIFT_FLAG != 0 && !self.right_shift_down)
                {
                    return self.start_translate(now);
                }
            } else if !is_down && was {
                let eligible = replace(&mut self.fn_eligible, false);
                let suppressed = replace(&mut self.suppress_fn_up, false);
                if !processing && self.recording == 0 && eligible && !suppressed {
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
            return Outcome::pass(None);
        }
        if self.fn_eligible && self.fn_down && self.recording == 0 {
            let mode = if k == SPACE && typ == DOWN {
                Some(RecordingMode::Ask)
            } else if k == SHIFT && typ == FLAGS && self.left_shift_down && flags & FN_FLAG != 0 {
                Some(RecordingMode::Translate)
            } else {
                None
            };
            if let Some(m) = mode {
                if m == RecordingMode::Translate {
                    return self.start_translate(now);
                }
                self.recording = mode_num(m);
                self.suppress_space_up = true;
                return Outcome {
                    event: Some(HotkeyEvent::Started(m)),
                    swallow: typ == DOWN,
                };
            }
        }
        Outcome::pass(None)
    }
}

struct Ctx {
    state: Mutex<State>,
    epoch: std::time::Instant,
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
    let now = c.epoch.elapsed().as_millis() as u64;
    let outcome = c.state.lock().unwrap().step(typ, k, flags, now);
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
pub fn start_listener(
    on_event: impl Fn(HotkeyEvent) + Send + Sync + 'static,
) -> mpsc::Sender<ListenerCommand> {
    let (update_tx, update_rx) = mpsc::channel::<ListenerCommand>();
    std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || unsafe {
            let ctx = Box::new(Ctx {
                state: Mutex::new(State::new()),
                epoch: std::time::Instant::now(),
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
                        ListenerCommand::Processing(busy) => state.processing = busy,
                        ListenerCommand::Panel(panel) => state.panel = panel,
                        ListenerCommand::RecordingFailed => state.recording_failed(),
                        ListenerCommand::RecordingDiscarded => state.recording = 0,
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

    const SHIFT_DOWN: u64 = FN_FLAG | SHIFT_FLAG;

    /// Step at t=0; tests that care about timing call `step` directly.
    fn key(s: &mut State, typ: u32, k: i64, flags: u64) -> Outcome {
        s.step(typ, k, flags, 0)
    }
    fn fn_down(s: &mut State) -> Outcome {
        key(s, FLAGS, FN, FN_FLAG)
    }
    fn fn_up(s: &mut State) -> Outcome {
        key(s, FLAGS, FN, 0)
    }
    /// Fn then Left Shift pressed at `t`.
    fn press_fn_shift(s: &mut State, t: u64) -> Outcome {
        s.step(FLAGS, FN, FN_FLAG, t);
        s.step(FLAGS, SHIFT, SHIFT_DOWN, t)
    }
    fn started(mode: RecordingMode) -> Outcome {
        Outcome::pass(Some(HotkeyEvent::Started(mode)))
    }

    #[test]
    fn fn_tap_starts_dictate_on_release() {
        let mut s = State::new();
        assert_eq!(fn_down(&mut s), Outcome::pass(None));
        assert_eq!(fn_up(&mut s), started(RecordingMode::Dictate));
    }

    #[test]
    fn second_fn_press_stops_and_its_release_is_ignored() {
        let mut s = State::new();
        fn_down(&mut s);
        fn_up(&mut s);
        assert_eq!(fn_down(&mut s), Outcome::pass(Some(HotkeyEvent::Stopped)));
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
        assert_eq!(s.recording, 0);
    }

    #[test]
    fn fn_space_starts_ask_and_swallows_whole_space_press() {
        let mut s = State::new();
        fn_down(&mut s);
        assert_eq!(
            key(&mut s, DOWN, SPACE, FN_FLAG),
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
        assert_eq!(key(&mut s, DOWN, SPACE, FN_FLAG), swallowed);
        assert_eq!(key(&mut s, UP, SPACE, FN_FLAG), swallowed);
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
        // later plain spaces pass through
        assert_eq!(key(&mut s, DOWN, SPACE, 0), Outcome::pass(None));
    }

    #[test]
    fn fn_then_left_shift_starts_translate() {
        let mut s = State::new();
        assert_eq!(press_fn_shift(&mut s, 0), started(RecordingMode::Translate));
    }

    #[test]
    fn quick_shift_release_is_translate_tap() {
        let mut s = State::new();
        press_fn_shift(&mut s, 1000);
        assert_eq!(
            s.step(FLAGS, SHIFT, FN_FLAG, 1000 + TAP_MS - 1),
            Outcome::pass(Some(HotkeyEvent::TranslateTapped))
        );
        // Recording keeps running; releasing Fn must not start Dictate.
        assert_eq!(s.step(FLAGS, FN, 0, 1200), Outcome::pass(None));
        assert_eq!(s.recording, mode_num(RecordingMode::Translate));
    }

    #[test]
    fn quick_fn_release_is_translate_tap() {
        let mut s = State::new();
        press_fn_shift(&mut s, 0);
        assert_eq!(
            s.step(FLAGS, FN, SHIFT_FLAG, 100),
            Outcome::pass(Some(HotkeyEvent::TranslateTapped))
        );
        assert_eq!(s.step(FLAGS, SHIFT, 0, 150), Outcome::pass(None));
    }

    #[test]
    fn after_tap_without_selection_next_fn_stops() {
        let mut s = State::new();
        press_fn_shift(&mut s, 0);
        s.step(FLAGS, SHIFT, FN_FLAG, 100);
        s.step(FLAGS, FN, 0, 120);
        assert_eq!(
            s.step(FLAGS, FN, FN_FLAG, 3000),
            Outcome::pass(Some(HotkeyEvent::Stopped))
        );
        assert_eq!(s.step(FLAGS, FN, 0, 3100), Outcome::pass(None));
        assert_eq!(s.recording, 0);
    }

    #[test]
    fn hold_release_stops_translate() {
        let mut s = State::new();
        press_fn_shift(&mut s, 0);
        assert_eq!(
            s.step(FLAGS, SHIFT, FN_FLAG, TAP_MS),
            Outcome::pass(Some(HotkeyEvent::Stopped))
        );
        assert_eq!(s.recording, 0);
        // Fn released afterwards: no Dictate.
        assert_eq!(s.step(FLAGS, FN, 0, TAP_MS + 50), Outcome::pass(None));
        assert_eq!(s.recording, 0);
    }

    #[test]
    fn shift_then_fn_hold_stops_on_fn_release() {
        let mut s = State::new();
        s.step(FLAGS, SHIFT, SHIFT_FLAG, 0);
        s.step(FLAGS, FN, SHIFT_DOWN, 10);
        assert_eq!(
            s.step(FLAGS, FN, SHIFT_FLAG, 2000),
            Outcome::pass(Some(HotkeyEvent::Stopped))
        );
        assert_eq!(s.step(FLAGS, SHIFT, 0, 2010), Outcome::pass(None));
    }

    #[test]
    fn esc_during_translate_hold_cancels_and_release_is_ignored() {
        let mut s = State::new();
        press_fn_shift(&mut s, 0);
        assert_eq!(
            s.step(DOWN, ESC, SHIFT_DOWN, 500),
            Outcome::pass(Some(HotkeyEvent::Cancelled))
        );
        assert_eq!(s.step(FLAGS, SHIFT, FN_FLAG, 600), Outcome::pass(None));
        assert_eq!(s.step(FLAGS, FN, 0, 700), Outcome::pass(None));
        assert_eq!(s.recording, 0);
    }

    #[test]
    fn esc_while_processing_keeps_recording_in_sync() {
        let mut s = State::new();
        press_fn_shift(&mut s, 0);
        s.step(FLAGS, SHIFT, FN_FLAG, 100);
        s.processing = true; // app is reading the selection
        assert_eq!(key(&mut s, DOWN, ESC, 0), Outcome::pass(None));
        assert_eq!(s.recording, mode_num(RecordingMode::Translate));
    }

    #[test]
    fn enter_on_translate_panel_confirms_and_is_swallowed() {
        let mut s = State::new();
        s.panel = Panel::Translate;
        assert_eq!(
            key(&mut s, DOWN, RETURN, 0),
            Outcome {
                event: Some(HotkeyEvent::Confirmed),
                swallow: true,
            }
        );
        assert_eq!(s.panel, Panel::None);
        assert_eq!(key(&mut s, DOWN, RETURN, 0), Outcome::pass(None));
    }

    #[test]
    fn enter_passes_through_on_ask_panel() {
        let mut s = State::new();
        s.panel = Panel::Ask;
        assert_eq!(key(&mut s, DOWN, KEYPAD_ENTER, 0), Outcome::pass(None));
        assert_eq!(s.panel, Panel::Ask);
    }

    #[test]
    fn left_shift_then_fn_starts_translate() {
        let mut s = State::new();
        key(&mut s, FLAGS, SHIFT, SHIFT_FLAG);
        assert_eq!(
            key(&mut s, FLAGS, FN, FN_FLAG | SHIFT_FLAG),
            started(RecordingMode::Translate)
        );
    }

    #[test]
    fn right_shift_then_fn_does_not_translate() {
        let mut s = State::new();
        key(&mut s, FLAGS, RIGHT_SHIFT, SHIFT_FLAG);
        assert_eq!(key(&mut s, FLAGS, FN, FN_FLAG | SHIFT_FLAG), Outcome::pass(None));
    }

    #[test]
    fn esc_cancels_recording() {
        let mut s = State::new();
        fn_down(&mut s);
        fn_up(&mut s);
        assert_eq!(
            key(&mut s, DOWN, ESC, 0),
            Outcome::pass(Some(HotkeyEvent::Cancelled))
        );
        assert_eq!(s.recording, 0);
    }

    #[test]
    fn esc_dismisses_visible_panel_once() {
        let mut s = State::new();
        s.panel = Panel::Translate;
        assert_eq!(
            key(&mut s, DOWN, ESC, 0),
            Outcome::pass(Some(HotkeyEvent::Dismissed))
        );
        assert_eq!(key(&mut s, DOWN, ESC, 0), Outcome::pass(None));
    }

    #[test]
    fn esc_during_fn_hold_suppresses_dictate_on_release() {
        let mut s = State::new();
        fn_down(&mut s);
        key(&mut s, DOWN, ESC, FN_FLAG);
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
    }

    #[test]
    fn processing_ignores_fn() {
        let mut s = State::new();
        s.processing = true;
        assert_eq!(fn_down(&mut s), Outcome::pass(None));
        assert_eq!(fn_up(&mut s), Outcome::pass(None));
    }

    #[test]
    fn former_custom_hotkeys_are_ignored() {
        let mut s = State::new();
        // RightCtrl (modifier) and F5 (regular key) no longer start recording.
        assert_eq!(key(&mut s, FLAGS, 62, 0), Outcome::pass(None));
        assert_eq!(key(&mut s, FLAGS, 62, 0), Outcome::pass(None));
        assert_eq!(key(&mut s, DOWN, 96, 0), Outcome::pass(None));
        assert_eq!(key(&mut s, UP, 96, 0), Outcome::pass(None));
        assert_eq!(s.recording, 0);
    }

    #[test]
    fn recording_failed_resets_state() {
        let mut s = State::new();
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
