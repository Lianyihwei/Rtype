/// Settings panel — NSAlert with text-field accessory view.
/// Blocks the main thread in a modal loop; winit resumes after dismiss.
use objc2::rc::Retained;
use objc2::{msg_send, MainThreadOnly};
use objc2_app_kit::{NSAlert, NSSecureTextField, NSTextField, NSView};
use objc2_foundation::{MainThreadMarker, NSRect, NSString};
use winit::event_loop::EventLoopProxy;

use crate::config::Config;
use crate::UserEvent;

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
        &*NSString::from_str("儲存後立即套用，無需重啟")];
    let _: () = msg_send![&*alert, addButtonWithTitle: &*NSString::from_str("儲存")];
    let _: () = msg_send![&*alert, addButtonWithTitle: &*NSString::from_str("取消")];

    // Container view (width=400, height=120 = 4 rows × 30px)
    let container: Retained<NSView> =
        msg_send![NSView::alloc(mtm), initWithFrame: r(0.0, 0.0, 400.0, 120.0)];

    macro_rules! add {
        ($v:expr) => {
            let _: () = msg_send![&*container, addSubview: &*$v];
        };
    }

    // Row y positions (bottom-up): 4, 34, 64, 94
    add!(lbl("API Key：", 94.0, mtm));
    let api_fld = sfld(&config.api_key, 94.0, mtm);
    add!(api_fld);

    add!(lbl("模型名稱：", 64.0, mtm));
    let model_fld = fld(&config.model, "", 64.0, mtm);
    add!(model_fld);

    add!(lbl("快捷鍵：", 34.0, mtm));
    let hk_fld = fld(&config.hotkey, "RightCmd / F5 / RightCtrl …", 34.0, mtm);
    add!(hk_fld);

    add!(lbl("自訂詞典：", 4.0, mtm));
    let vocab_fld = fld(
        &config.vocabulary.join(", "),
        "逗號分隔，如：Rtype, Claude",
        4.0,
        mtm,
    );
    add!(vocab_fld);

    let _: () = msg_send![&*alert, setAccessoryView: &*container];

    // Run modal — blocks until button clicked
    // NSAlertFirstButtonReturn = 1000
    let response: isize = msg_send![&*alert, runModal];
    if response != 1000 {
        return;
    }

    // Read values
    let api_key = str_val(api_fld.as_ref());
    let model = str_val(model_fld.as_ref());
    let hotkey = {
        let v = str_val(hk_fld.as_ref());
        if v.trim().is_empty() {
            config.hotkey.clone()
        } else {
            v.trim().to_string()
        }
    };
    let vocabulary = str_val(vocab_fld.as_ref())
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();

    let new_cfg = Config {
        api_key,
        model,
        hotkey,
        vocabulary,
        prompt: config.prompt.clone(),
    };

    match new_cfg.save() {
        Ok(()) => {
            let _ = proxy.send_event(UserEvent::ConfigUpdated(new_cfg));
        }
        Err(e) => eprintln!("設定儲存失敗: {e}"),
    }
}
