/// Settings panel — NSAlert with text-field accessory view.
/// Blocks the main thread in a modal loop; winit resumes after dismiss.
use objc2::rc::Retained;
use objc2::{msg_send, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSButton, NSMenu, NSMenuItem, NSPopUpButton, NSSecureTextField, NSTextField, NSView,
};
use objc2_foundation::{MainThreadMarker, NSRect, NSString};
use winit::event_loop::EventLoopProxy;

use crate::config::Config;
use crate::UserEvent;

const HOTKEY_OPTIONS: &[&str] = &[
    "RightCmd",
    "RightCtrl",
    "RightAlt",
    "Fn",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
];

// ── Layout helpers ────────────────────────────────────────────────────────────

// NSRect on 64-bit macOS is always {x, y, width, height} — all f64
fn r(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    unsafe { std::mem::transmute::<[f64; 4], NSRect>([x, y, w, h]) }
}

/// Non-editable label backed by NSTextField.
unsafe fn lbl(text: &str, y: f64, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let f: Retained<NSTextField> =
        msg_send![NSTextField::alloc(mtm), initWithFrame: r(0.0, y, 92.0, 20.0)];
    let _: () = msg_send![&*f, setStringValue: &*NSString::from_str(text)];
    let _: () = msg_send![&*f, setBezeled: false];
    let _: () = msg_send![&*f, setDrawsBackground: false];
    let _: () = msg_send![&*f, setEditable: false];
    let _: () = msg_send![&*f, setSelectable: false];
    f
}

/// Editable NSTextField.
unsafe fn fld(val: &str, ph: &str, y: f64, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let f: Retained<NSTextField> =
        msg_send![NSTextField::alloc(mtm), initWithFrame: r(98.0, y, 302.0, 22.0)];
    let _: () = msg_send![&*f, setStringValue: &*NSString::from_str(val)];
    if !ph.is_empty() {
        let _: () = msg_send![&*f, setPlaceholderString: &*NSString::from_str(ph)];
    }
    f
}

/// Masked NSSecureTextField.
unsafe fn sfld(val: &str, y: f64, mtm: MainThreadMarker) -> Retained<NSSecureTextField> {
    let f: Retained<NSSecureTextField> =
        msg_send![NSSecureTextField::alloc(mtm), initWithFrame: r(98.0, y, 302.0, 22.0)];
    let _: () = msg_send![&*f, setStringValue: &*NSString::from_str(val)];
    f
}

/// Read stringValue from any NSControl subclass.
unsafe fn str_val(obj: &objc2::runtime::AnyObject) -> String {
    let ns: Retained<NSString> = msg_send![obj, stringValue];
    ns.to_string()
}

// ── Edit menu shim ────────────────────────────────────────────────────────────

/// Install a minimal Edit menu on NSApp so Cmd+X/C/V/A work inside NSAlert.
/// LSUIElement apps have no visible menu bar, but the main menu still drives
/// key equivalents through the responder chain.
///
/// We access NSApplication via AnyClass::get to avoid the objc2 0.5/0.6
/// version mismatch in the dependency graph (objc2-speech pulls in 0.5).
unsafe fn install_edit_menu(mtm: MainThreadMarker) {
    use objc2::runtime::{AnyClass, AnyObject};
    use std::ffi::CStr;

    let cls = AnyClass::get(CStr::from_bytes_with_nul(b"NSApplication\0").unwrap()).unwrap();
    let app: *mut AnyObject = msg_send![cls, sharedApplication];

    let main_menu: Retained<NSMenu> = msg_send![NSMenu::alloc(mtm), init];
    let edit_item: Retained<NSMenuItem> = msg_send![NSMenuItem::alloc(mtm), init];
    let edit_menu: Retained<NSMenu> = msg_send![
        NSMenu::alloc(mtm),
        initWithTitle: &*NSString::from_str("Edit")
    ];

    for (title, sel_bytes, key) in [
        ("Undo", &b"undo:\0"[..], "z"),
        ("Cut", &b"cut:\0"[..], "x"),
        ("Copy", &b"copy:\0"[..], "c"),
        ("Paste", &b"paste:\0"[..], "v"),
        ("Select All", &b"selectAll:\0"[..], "a"),
    ] {
        let action = objc2::runtime::Sel::register(CStr::from_bytes_with_nul(sel_bytes).unwrap());
        let item: Retained<NSMenuItem> = msg_send![
            NSMenuItem::alloc(mtm),
            initWithTitle: &*NSString::from_str(title),
            action: action,
            keyEquivalent: &*NSString::from_str(key)
        ];
        let _: () = msg_send![&*edit_menu, addItem: &*item];
    }

    let _: () = msg_send![&*edit_item, setSubmenu: &*edit_menu];
    let _: () = msg_send![&*main_menu, addItem: &*edit_item];
    let _: () = msg_send![app, setMainMenu: &*main_menu];
}

// ── Public entry point ────────────────────────────────────────────────────────

pub fn open(proxy: &EventLoopProxy<UserEvent>, config: &Config, mtm: MainThreadMarker) {
    unsafe { open_inner(proxy, config, mtm) }
}

unsafe fn open_inner(proxy: &EventLoopProxy<UserEvent>, config: &Config, mtm: MainThreadMarker) {
    // Alert shell
    let alert: Retained<NSAlert> = msg_send![NSAlert::alloc(mtm), init];
    let _: () = msg_send![&*alert, setMessageText:
        &*NSString::from_str("Rtype 偏好設定")];
    let _: () = msg_send![&*alert, setInformativeText:
        &*NSString::from_str("儲存後套用；錄音或處理中則於完成後生效。Ask Anything 會將可讀取的選取文字與語音一併送至 Gemini，僅供該次回答使用。")];
    let _: () = msg_send![&*alert, addButtonWithTitle: &*NSString::from_str("儲存")];
    let _: () = msg_send![&*alert, addButtonWithTitle: &*NSString::from_str("取消")];

    // Container view (width=400, height=180)
    let container: Retained<NSView> =
        msg_send![NSView::alloc(mtm), initWithFrame: r(0.0, 0.0, 400.0, 180.0)];

    macro_rules! add {
        ($v:expr) => {
            let _: () = msg_send![&*container, addSubview: &*$v];
        };
    }

    add!(lbl("Jarvis 模式：", 154.0, mtm));
    let jarvis_cb: Retained<NSButton> =
        msg_send![NSButton::alloc(mtm), initWithFrame: r(98.0, 150.0, 280.0, 26.0)];
    let _: () = msg_send![&*jarvis_cb, setButtonType: 3u64]; // NSSwitchButton (checkbox)
    let _: () = msg_send![&*jarvis_cb, setTitle: &*NSString::from_str("啟用（AI 自動判斷：輸入文字 或 執行動作）")];
    let _: () = msg_send![&*jarvis_cb, setState: if config.jarvis_mode { 1i64 } else { 0i64 }];
    add!(jarvis_cb);

    add!(lbl("API Key：", 124.0, mtm));
    let api_fld = sfld(&config.api_key, 124.0, mtm);
    add!(api_fld);

    add!(lbl("模型名稱：", 94.0, mtm));
    let model_fld = fld(&config.model, "", 94.0, mtm);
    add!(model_fld);

    // Hotkey — NSPopUpButton (dropdown) instead of free-text field
    add!(lbl("快捷鍵：", 64.0, mtm));
    let hk_popup: Retained<NSPopUpButton> = msg_send![
        NSPopUpButton::alloc(mtm),
        initWithFrame: r(98.0, 60.0, 302.0, 26.0),
        pullsDown: false
    ];
    for opt in HOTKEY_OPTIONS {
        let _: () = msg_send![&*hk_popup, addItemWithTitle: &*NSString::from_str(opt)];
    }
    let _: () = msg_send![&*hk_popup, selectItemWithTitle: &*NSString::from_str(&config.hotkey)];
    add!(hk_popup);

    add!(lbl("翻譯語言：", 34.0, mtm));
    let translate_fld = fld(&config.translate_language, "繁體中文", 32.0, mtm);
    add!(translate_fld);

    add!(lbl("自訂詞典：", 4.0, mtm));
    let vocab_fld = fld(
        &config.vocabulary.join(", "),
        "逗號分隔，如：Rtype, Claude",
        4.0,
        mtm,
    );
    add!(vocab_fld);

    let _: () = msg_send![&*alert, setAccessoryView: &*container];

    // LSUIElement apps have no menu bar, so Cmd+V has no Edit>Paste item to
    // route through. Temporarily install a minimal Edit menu so the key
    // equivalent reaches the text field's field editor.
    install_edit_menu(mtm);

    // Run modal — blocks until button clicked
    // NSAlertFirstButtonReturn = 1000
    let response: isize = msg_send![&*alert, runModal];
    if response != 1000 {
        return;
    }

    // Read values
    let api_key = str_val(api_fld.as_ref());
    let model = str_val(model_fld.as_ref());
    let translate_language = str_val(translate_fld.as_ref());
    let hotkey: Retained<NSString> = msg_send![&*hk_popup, titleOfSelectedItem];
    let hotkey = hotkey.to_string();
    let vocabulary = str_val(vocab_fld.as_ref())
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let jarvis_state: i64 = msg_send![&*jarvis_cb, state];
    let jarvis_mode = jarvis_state == 1;

    let new_cfg = Config {
        api_key,
        model,
        hotkey,
        translate_language,
        vocabulary,
        jarvis_mode,
        prompt: config.prompt.clone(),
    };

    match new_cfg.save() {
        Ok(()) => {
            let _ = proxy.send_event(UserEvent::ConfigUpdated(new_cfg));
        }
        Err(e) => eprintln!("設定儲存失敗: {e}"),
    }
}
