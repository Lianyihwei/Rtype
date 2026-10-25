mod audio;
mod config;
mod executor;
mod gemini;
mod hotkey;
mod hud;
mod inject;
mod intent;
mod live_stt;
mod prefs;
mod selection;

use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

const TRANSLATING: &str = "翻譯中…";

// ── macOS Accessibility framework ───────────────────────────────────────────
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

/// 發出 macOS 系統通知（透過 osascript，不需要額外 crate）
fn send_notification(title: &str, message: &str) {
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        message.replace('"', "\\\""),
        title.replace('"', "\\\"")
    );
    let _ = std::process::Command::new("osascript")
        .args(["-e", &script])
        .spawn();
}

// ── 單一程序鎖 ───────────────────────────────────────────────────────────────
#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}
const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;

/// 確保同時只有一個 rtype 程序在跑。鎖檔隨程序結束由作業系統自動釋放。
fn acquire_single_instance_lock() -> anyhow::Result<std::fs::File> {
    use std::os::fd::AsRawFd;

    let home = std::env::var("HOME")?;
    let dir = std::path::PathBuf::from(home).join(".config/rtype");
    std::fs::create_dir_all(&dir)?;
    let lock_path = dir.join("rtype.lock");

    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .open(&lock_path)?;

    let ret = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
    if ret != 0 {
        anyhow::bail!("已有其他 Rtype 程序在執行中");
    }
    Ok(file)
}

/// 檢查 Accessibility 權限；若未授權，發出通知並印出提示
fn check_accessibility() {
    let trusted = unsafe { AXIsProcessTrusted() };
    if !trusted {
        eprintln!("⚠️  Rtype 尚未取得輔助使用（Accessibility）權限，自動貼字可能無法作用。");
        eprintln!("   請至 系統設定 → 隱私權與安全性 → 輔助使用，將 Rtype 加入清單並啟用。");
        send_notification(
            "Rtype — 需要輔助使用權限",
            "請至 系統設定 → 隱私權與安全性 → 輔助使用 開啟 Rtype 的存取權",
        );
    }
}

use hud::{Hud, HudState};
use live_stt::LiveStt;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{
    ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle,
};
use winit::window::WindowId;

#[derive(Debug)]
enum UserEvent {
    MenuEvent(MenuEvent),
    HotkeyStarted(hotkey::RecordingMode),
    HotkeyStopped,
    HotkeyCancelled,
    PanelDismissed,
    TranslateTapped,
    /// Selection read after a Translate tap; None keeps the voice recording.
    TapSelection(u64, Option<String>),
    TranslateReady {
        session_id: u64,
        rev: u64,
        source: String,
        instruction: Option<String>,
        target: gemini::Language,
        result: Result<String, String>,
    },
    TranslateConfirmed,
    LiveText(u64, String),
    TextReady(u64, String),
    AskReady(u64, Option<String>, String, String),
    ActionReady(u64, intent::ActionCommand),
    ApiError(u64, String),
    PasteFinished(Result<(), String>),
    ResetTray(u64),
    OpenPrefs,
    ConfigUpdated(config::Config),
}

struct App {
    config: config::Config,
    http_client: reqwest::Client,
    recording: Option<audio::Recording>,
    recording_mode: hotkey::RecordingMode,
    session_id: u64,
    selection_context: Option<String>,
    selection_task: Option<tokio::task::JoinHandle<Option<String>>>,
    selection_focus: Option<selection::FocusedElement>,
    // Source App element while the Translate panel is open; Enter pastes there.
    panel_focus: Option<selection::FocusedElement>,
    // Bumped per translation request so stale replies are dropped.
    translate_rev: u64,
    // Persistent STT controller — created once in resumed(), lives for app lifetime
    live_stt: Option<LiveStt>,
    rt: tokio::runtime::Runtime,
    tray: Option<TrayIcon>,
    quit_id: MenuId,
    prefs_id: MenuId,
    proxy: EventLoopProxy<UserEvent>,
    hotkey_update: Sender<hotkey::ListenerCommand>,
    queued_config: Option<config::Config>,
    icon_idle: Icon,
    icon_recording: Icon,
    display: OwnedDisplayHandle,
    hud: Option<Hud>,
    hud_state: HudState,
    hud_cursor: (f32, f32),
    animation_tick: u32,
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.tray.is_none() {
            let prefs_item = MenuItem::new("偏好設定…", true, None);
            self.prefs_id = prefs_item.id().clone();
            let quit_item = MenuItem::new("退出 Rtype", true, None);
            self.quit_id = quit_item.id().clone();
            let menu = Menu::new();
            let _ = menu.append(&prefs_item);
            let _ = menu.append(&quit_item);
            if let Ok(tray) = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("Rtype — 按 Fn 開始語音輸入")
                .with_icon(self.icon_idle.clone())
                .build()
            {
                self.tray = Some(tray);
            }
        }

        // Item 13 — 啟動時檢查 Accessibility 權限（只需檢查一次）
        if self.tray.is_some() && self.hud.is_none() {
            check_accessibility();
        }

        if self.hud.is_none() {
            match Hud::new(event_loop, self.display.clone()) {
                Ok(h) => self.hud = Some(h),
                Err(e) => eprintln!("HUD 建立失敗: {}", e),
            }
        }

        // Create the persistent STT thread once — NSApplication is ready here
        if self.live_stt.is_none() {
            live_stt::request_authorization();
            let (sample_rate, channels) = get_device_format().unwrap_or((48000, 1));
            match LiveStt::start(self.proxy.clone(), sample_rate, channels) {
                Ok(stt) => self.live_stt = Some(stt),
                Err(e) => eprintln!("STT 初始化失敗: {e}"),
            }
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        if let StartCause::ResumeTimeReached { .. } = cause {
            if matches!(
                self.hud_state,
                HudState::Recording { .. } | HudState::Processing { .. }
            ) {
                self.animation_tick = self.animation_tick.wrapping_add(1);
                let state = self.hud_state.clone();
                let tick = self.animation_tick;
                if let Some(h) = &mut self.hud {
                    h.redraw(
                        &state,
                        tick,
                        self.recording.as_ref().map_or(0.0, audio::Recording::level),
                    );
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if matches!(
            self.hud_state,
            HudState::Recording { .. } | HudState::Processing { .. }
        ) {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(50),
            ));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::HotkeyStarted(mode) => {
                if self.recording.is_none()
                    && !matches!(self.hud_state, HudState::Processing { .. })
                {
                    self.start_recording(mode);
                }
            }

            UserEvent::HotkeyStopped => {
                if let Some(rec) = self.recording.take() {
                    let mode = self.recording_mode;
                    let question = match &self.hud_state {
                        HudState::Recording { text, .. } => text.clone(),
                        _ => String::new(),
                    };
                    let _ = self
                        .hotkey_update
                        .send(hotkey::ListenerCommand::Processing(true));
                    // Signal STT end-of-session (thread stays alive for next session)
                    if let Some(stt) = &self.live_stt {
                        stt.end_session();
                    }

                    self.hud_state = HudState::Processing { mode };
                    self.animation_tick = 0;
                    self.set_tooltip(&format!("Rtype — ⏳ 正在處理：{}", hud::mode_name(mode)));
                    let state = self.hud_state.clone();
                    let tick = self.animation_tick;
                    if let Some(h) = &mut self.hud {
                        h.show(&state, tick, 0.0);
                    }

                    match rec.finish() {
                        Ok(Some(wav)) => {
                            let proxy = self.proxy.clone();
                            let config = self.config.clone();
                            let client = self.http_client.clone();
                            let mode = self.recording_mode;
                            let session_id = self.session_id;
                            self.translate_rev = self.translate_rev.wrapping_add(1);
                            let rev = self.translate_rev;
                            let context = self.selection_context.take();
                            let selection_task = self.selection_task.take();
                            self.rt.spawn(async move {
                                if mode == hotkey::RecordingMode::Ask {
                                    let context = match selection_task {
                                        Some(task) => task.await.unwrap_or(None),
                                        None => context,
                                    };
                                    let selected_text = context.clone();
                                    match gemini::ask(&config, &client, &wav, context).await {
                                        Ok(text) => {
                                            let _ = proxy.send_event(UserEvent::AskReady(
                                                session_id,
                                                selected_text,
                                                question,
                                                text,
                                            ));
                                        }
                                        Err(e) => {
                                            let _ = proxy.send_event(UserEvent::ApiError(
                                                session_id,
                                                e.to_string(),
                                            ));
                                        }
                                    }
                                } else if mode == hotkey::RecordingMode::Translate {
                                    let source = match selection_task {
                                        Some(task) => task.await.unwrap_or(None),
                                        None => None,
                                    };
                                    // Hold with a selection: the voice is an instruction for it.
                                    if let Some(source) = source {
                                        let reply = gemini::translate_with_voice(
                                            &config, &client, &wav, &source,
                                        )
                                        .await;
                                        let (instruction, result) = match reply {
                                            Ok(v) => (v.instruction, Ok(v.translation)),
                                            Err(e) => (None, Err(e.to_string())),
                                        };
                                        let _ = proxy.send_event(UserEvent::TranslateReady {
                                            session_id,
                                            rev,
                                            source,
                                            instruction,
                                            target: gemini::Language::Auto,
                                            result,
                                        });
                                        return;
                                    }
                                    match gemini::translate(&config, &client, &wav).await {
                                        Ok(text) => {
                                            let _ = proxy
                                                .send_event(UserEvent::TextReady(session_id, text));
                                        }
                                        Err(e) => {
                                            let _ = proxy.send_event(UserEvent::ApiError(
                                                session_id,
                                                e.to_string(),
                                            ));
                                        }
                                    }
                                } else if config.jarvis_mode {
                                    match intent::process(&config, &client, &wav).await {
                                        Ok(intent::IntentResult::Text(text)) => {
                                            let _ = proxy
                                                .send_event(UserEvent::TextReady(session_id, text));
                                        }
                                        Ok(intent::IntentResult::Action(cmd)) => {
                                            let _ = proxy.send_event(UserEvent::ActionReady(
                                                session_id, cmd,
                                            ));
                                        }
                                        Err(e) => {
                                            let _ = proxy.send_event(UserEvent::ApiError(
                                                session_id,
                                                e.to_string(),
                                            ));
                                        }
                                    }
                                } else {
                                    match gemini::transcribe(&config, &client, &wav).await {
                                        Ok(text) => {
                                            let _ = proxy
                                                .send_event(UserEvent::TextReady(session_id, text));
                                        }
                                        Err(e) => {
                                            let _ = proxy.send_event(UserEvent::ApiError(
                                                session_id,
                                                e.to_string(),
                                            ));
                                        }
                                    }
                                }
                            });
                        }
                        Ok(None) => {
                            // Silent recording — skip API call
                            eprintln!("靜音偵測：未偵測到聲音，略過轉錄");
                            self.finish_hud();
                        }
                        Err(e) => {
                            eprintln!("錄音完成失敗: {}", e);
                            self.finish_hud();
                        }
                    }
                }
            }

            UserEvent::HotkeyCancelled => {
                if let Some(_rec) = self.recording.take() {
                    if let Some(stt) = &self.live_stt {
                        stt.end_session();
                    }
                    self.finish_hud();
                }
                self.selection_context = None;
                self.selection_task = None;
                self.selection_focus = None;
            }

            UserEvent::PanelDismissed => {
                if self.hud_state.is_panel() {
                    self.close_panel();
                }
            }

            UserEvent::TranslateTapped => {
                if self.recording.is_none()
                    || self.recording_mode != hotkey::RecordingMode::Translate
                {
                    return;
                }
                // Hold the listener until we know whether a selection exists.
                let _ = self
                    .hotkey_update
                    .send(hotkey::ListenerCommand::Processing(true));
                let task = self.selection_task.take();
                let proxy = self.proxy.clone();
                let session_id = self.session_id;
                self.rt.spawn(async move {
                    let source = match task {
                        Some(task) => task.await.unwrap_or(None),
                        None => None,
                    };
                    let _ = proxy.send_event(UserEvent::TapSelection(session_id, source));
                });
            }

            UserEvent::TapSelection(session_id, source) => {
                if session_id != self.session_id || self.recording.is_none() {
                    return;
                }
                let Some(source) = source else {
                    // No selection: keep recording; the next Fn press translates the voice.
                    let _ = self
                        .hotkey_update
                        .send(hotkey::ListenerCommand::Processing(false));
                    return;
                };
                // Dropping the recording stops the microphone without sending audio.
                self.recording = None;
                if let Some(stt) = &self.live_stt {
                    stt.end_session();
                }
                let _ = self
                    .hotkey_update
                    .send(hotkey::ListenerCommand::RecordingDiscarded);
                let focus = self.selection_focus.take();
                self.finish_hud();
                self.panel_focus = focus;
                self.hud_state = HudState::TranslateResult {
                    source,
                    instruction: None,
                    target: gemini::Language::Auto,
                    translation: TRANSLATING.to_string(),
                    ready: false,
                    copied: false,
                };
                self.show_panel(hotkey::Panel::Translate);
                self.request_translation();
            }

            UserEvent::TranslateReady {
                session_id,
                rev,
                source,
                instruction,
                target,
                result,
            } => {
                if session_id != self.session_id || rev != self.translate_rev {
                    return;
                }
                match self.hud_state {
                    // Hold path: the capsule was processing the voice instruction.
                    HudState::Processing { .. } => {
                        let focus = self.selection_focus.take();
                        self.finish_hud();
                        self.panel_focus = focus;
                    }
                    HudState::TranslateResult { .. } => {}
                    // Panel was closed meanwhile.
                    _ => return,
                }
                let (translation, ready) = match result {
                    Ok(text) if !text.is_empty() => (text, true),
                    Ok(_) => ("翻譯結果為空，請重試".to_string(), false),
                    Err(e) => {
                        eprintln!("Gemini 錯誤: {}", e);
                        (format!("翻譯失敗：{}", e), false)
                    }
                };
                self.hud_state = HudState::TranslateResult {
                    source,
                    instruction,
                    target,
                    translation,
                    ready,
                    copied: false,
                };
                self.set_tooltip("Rtype — 翻譯完成；Enter 取代選取、Esc 關閉");
                self.show_panel(hotkey::Panel::Translate);
            }

            UserEvent::TranslateConfirmed => {
                let HudState::TranslateResult {
                    translation,
                    ready: true,
                    ..
                } = &self.hud_state
                else {
                    // The listener dropped its panel flag on Enter; restore it.
                    if matches!(self.hud_state, HudState::TranslateResult { .. }) {
                        let _ = self
                            .hotkey_update
                            .send(hotkey::ListenerCommand::Panel(hotkey::Panel::Translate));
                    }
                    return;
                };
                let text = translation.clone();
                let focus = self.panel_focus.take();
                self.finish_hud();
                if let Some(focus) = &focus {
                    selection::activate_owner(focus);
                }
                let proxy = self.proxy.clone();
                self.rt.spawn(async move {
                    // Give the source App time to come back to the front.
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    inject::paste_in_background(text, move |result| {
                        let _ = proxy.send_event(UserEvent::PasteFinished(
                            result.map_err(|e| e.to_string()),
                        ));
                    });
                });
            }

            UserEvent::LiveText(session_id, text) => {
                if session_id != self.session_id {
                    return;
                }
                if let HudState::Recording { mode, .. } = &self.hud_state {
                    self.hud_state = HudState::Recording { mode: *mode, text };
                    let state = self.hud_state.clone();
                    let tick = self.animation_tick;
                    if let Some(h) = &mut self.hud {
                        h.redraw(
                            &state,
                            tick,
                            self.recording.as_ref().map_or(0.0, audio::Recording::level),
                        );
                    }
                }
            }

            UserEvent::TextReady(session_id, text) => {
                if session_id != self.session_id {
                    return;
                }
                self.finish_hud();
                if !text.is_empty() {
                    let proxy = self.proxy.clone();
                    inject::paste_in_background(text, move |result| {
                        let _ = proxy.send_event(UserEvent::PasteFinished(
                            result.map_err(|e| e.to_string()),
                        ));
                    });
                }
            }

            UserEvent::PasteFinished(result) => {
                if let Err(e) = result {
                    eprintln!("貼上失敗: {}", e);
                }
            }

            UserEvent::AskReady(session_id, selected_text, question, answer) => {
                if session_id != self.session_id {
                    return;
                }
                self.finish_hud();
                self.hud_state = HudState::AskResult {
                    selected_text,
                    question,
                    answer,
                };
                self.set_tooltip("Rtype — Ask Anything 回答已準備；按 Esc 關閉面板");
                self.show_panel(hotkey::Panel::Ask);
            }

            UserEvent::ActionReady(session_id, cmd) => {
                if session_id != self.session_id {
                    return;
                }
                self.finish_hud();
                match executor::run(&cmd) {
                    Ok(desc) => eprintln!("⚡ {}", desc),
                    Err(e) => {
                        eprintln!("執行失敗: {}", e);
                        send_notification("Rtype", &format!("執行失敗：{}", e));
                    }
                }
            }

            UserEvent::ApiError(session_id, e) => {
                if session_id != self.session_id {
                    return;
                }
                eprintln!("Gemini 錯誤: {}", e);
                self.finish_hud();
                self.set_tooltip("Rtype — ❌ 錯誤，請重試");
                // Item 12 — 發出系統通知，讓使用者即使沒看 menu bar 也能得知錯誤
                send_notification("Rtype", "轉錄失敗，請重試");
                let proxy = self.proxy.clone();
                self.rt.spawn(async move {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    let _ = proxy.send_event(UserEvent::ResetTray(session_id));
                });
            }

            UserEvent::ResetTray(session_id) => {
                if session_id == self.session_id
                    && self.recording.is_none()
                    && !matches!(self.hud_state, HudState::Processing { .. })
                {
                    self.reset_tray();
                }
            }

            UserEvent::OpenPrefs => {
                use objc2_foundation::MainThreadMarker;
                if let Some(mtm) = MainThreadMarker::new() {
                    prefs::open(&self.proxy, &self.config, mtm);
                }
            }

            UserEvent::ConfigUpdated(new_cfg) => {
                if self.recording.is_some() || matches!(self.hud_state, HudState::Processing { .. })
                {
                    self.queued_config = Some(new_cfg);
                    eprintln!("設定已儲存，將於本段結束後套用");
                } else {
                    self.config = new_cfg;
                    eprintln!("設定已更新並套用");
                }
            }

            UserEvent::MenuEvent(e) => {
                if e.id == self.prefs_id {
                    let _ = self.proxy.send_event(UserEvent::OpenPrefs);
                } else if e.id == self.quit_id {
                    event_loop.exit();
                }
            }
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        let Some(scale) = self
            .hud
            .as_ref()
            .filter(|h| h.window.id() == window_id)
            .map(|h| h.window.scale_factor() as f32)
        else {
            return;
        };
        match event {
            WindowEvent::RedrawRequested => {
                if let Some(h) = &mut self.hud {
                    let state = self.hud_state.clone();
                    let tick = self.animation_tick;
                    h.redraw(&state, tick, 0.0);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.hud_cursor = (position.x as f32 / scale, position.y as f32 / scale);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.hud_cursor;
                if !self.hud_state.is_panel() {
                    return;
                }
                if hud::is_close_button(x, y) {
                    self.close_panel();
                } else if let HudState::TranslateResult { .. } = self.hud_state {
                    if let Some(lang) = hud::language_at(x, y) {
                        self.change_language(lang);
                    } else if hud::is_copy_button(x, y) {
                        self.copy_translation();
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.hud_state.is_panel() {
                    let dy = match delta {
                        MouseScrollDelta::LineDelta(_, y) => -y * 28.0,
                        MouseScrollDelta::PixelDelta(p) => -(p.y as f32 / scale),
                    };
                    if let Some(h) = &mut self.hud {
                        h.scroll(&self.hud_state, dy);
                    }
                }
            }
            _ => {}
        }
    }
}

impl App {
    fn start_recording(&mut self, mode: hotkey::RecordingMode) {
        self.session_id = self.session_id.wrapping_add(1);
        self.recording_mode = mode;
        self.selection_context = None;
        let _ = self
            .hotkey_update
            .send(hotkey::ListenerCommand::Panel(hotkey::Panel::None));
        self.panel_focus = None;
        let reads_selection = matches!(
            mode,
            hotkey::RecordingMode::Ask | hotkey::RecordingMode::Translate
        );
        self.selection_focus = if reads_selection {
            selection::focused_element()
        } else {
            None
        };
        self.selection_task = if reads_selection {
            // A Translate hold may last a while; the clipboard fallback waits for release.
            let max_wait = if mode == hotkey::RecordingMode::Translate {
                Duration::from_secs(30)
            } else {
                Duration::from_millis(1500)
            };
            let element = self.selection_focus.clone();
            Some(self.rt.spawn_blocking(move || match element {
                Some(element) => {
                    if selection::is_secure(&element) {
                        return None;
                    }
                    selection::selected_text(&element)
                        .or_else(|| selection::copy_selection(max_wait))
                }
                None => selection::copy_selection(max_wait),
            }))
        } else {
            None
        };
        // Tell the persistent STT thread a new session is starting
        if let Some(stt) = &self.live_stt {
            stt.start_session(self.session_id);
        }

        // Build audio callback that forwards samples to the STT thread
        let live_cb: Option<Box<dyn Fn(Vec<f32>) + Send>> = self.live_stt.as_ref().map(|stt| {
            let sender = stt.sender();
            Box::new(move |samples: Vec<f32>| {
                sender.send_samples(samples);
            }) as Box<dyn Fn(Vec<f32>) + Send>
        });

        match audio::Recording::start(live_cb) {
            Ok(rec) => {
                self.recording = Some(rec);
                self.hud_state = HudState::Recording {
                    mode,
                    text: String::new(),
                };
                self.set_icon(&self.icon_recording.clone());
                let mode_label = hud::mode_name(mode);
                self.set_tooltip(&format!("Rtype — 🔴 錄音中：{mode_label}；再按 Fn 結束"));
                let state = self.hud_state.clone();
                let tick = self.animation_tick;
                if let Some(h) = &mut self.hud {
                    h.show(&state, tick, 0.0);
                }
            }
            Err(e) => {
                eprintln!("錄音失敗: {}", e);
                // Cancel the STT session we just opened
                if let Some(stt) = &self.live_stt {
                    stt.end_session();
                }
                self.selection_context = None;
                self.selection_task = None;
                self.selection_focus = None;
                let _ = self
                    .hotkey_update
                    .send(hotkey::ListenerCommand::RecordingFailed);
            }
        }
    }

    fn set_icon(&self, icon: &Icon) {
        if let Some(tray) = &self.tray {
            let _ = tray.set_icon(Some(icon.clone()));
        }
    }

    fn set_tooltip(&self, text: &str) {
        if let Some(tray) = &self.tray {
            let _ = tray.set_tooltip(Some(text));
        }
    }

    fn reset_tray(&self) {
        self.set_icon(&self.icon_idle.clone());
        self.set_tooltip("Rtype — 按 Fn 開始語音輸入");
    }

    fn finish_hud(&mut self) {
        self.selection_context = None;
        self.selection_task = None;
        self.selection_focus = None;
        self.hud_state = HudState::Hidden;
        if let Some(h) = &mut self.hud {
            h.hide();
        }
        self.reset_tray();
        let _ = self
            .hotkey_update
            .send(hotkey::ListenerCommand::Processing(false));
        let _ = self
            .hotkey_update
            .send(hotkey::ListenerCommand::Panel(hotkey::Panel::None));
        self.panel_focus = None;
        if let Some(config) = self.queued_config.take() {
            self.config = config;
            eprintln!("延後設定已套用");
        }
    }

    fn show_panel(&mut self, panel: hotkey::Panel) {
        if let Some(h) = &mut self.hud {
            h.show(&self.hud_state, 0, 0.0);
        }
        let _ = self
            .hotkey_update
            .send(hotkey::ListenerCommand::Panel(panel));
    }

    /// Esc or ×. The Translate panel hands focus back to the source App.
    fn close_panel(&mut self) {
        let focus = self.panel_focus.take();
        self.finish_hud();
        if let Some(focus) = &focus {
            selection::activate_owner(focus);
        }
    }

    /// Translate the panel's source with its current target and instruction.
    fn request_translation(&mut self) {
        let HudState::TranslateResult {
            source,
            instruction,
            target,
            ..
        } = &self.hud_state
        else {
            return;
        };
        self.translate_rev = self.translate_rev.wrapping_add(1);
        let (source, instruction, target) = (source.clone(), instruction.clone(), *target);
        let rev = self.translate_rev;
        let session_id = self.session_id;
        let config = self.config.clone();
        let client = self.http_client.clone();
        let proxy = self.proxy.clone();
        self.rt.spawn(async move {
            let result =
                gemini::translate_text(&config, &client, &source, target, instruction.as_deref())
                    .await
                    .map_err(|e| e.to_string());
            let _ = proxy.send_event(UserEvent::TranslateReady {
                session_id,
                rev,
                source,
                instruction,
                target,
                result,
            });
        });
    }

    fn change_language(&mut self, lang: gemini::Language) {
        let HudState::TranslateResult {
            target,
            translation,
            ready,
            copied,
            ..
        } = &mut self.hud_state
        else {
            return;
        };
        if *target == lang {
            return;
        }
        *target = lang;
        *translation = TRANSLATING.to_string();
        *ready = false;
        *copied = false;
        if let Some(h) = &mut self.hud {
            h.show(&self.hud_state, 0, 0.0);
        }
        self.request_translation();
    }

    fn copy_translation(&mut self) {
        let HudState::TranslateResult {
            translation,
            ready: true,
            copied,
            ..
        } = &mut self.hud_state
        else {
            return;
        };
        let text = translation.clone();
        *copied = true;
        self.rt.spawn_blocking(move || {
            let _lock = inject::CLIPBOARD_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Err(e) = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)) {
                eprintln!("複製失敗: {}", e);
            }
        });
        let state = self.hud_state.clone();
        if let Some(h) = &mut self.hud {
            h.redraw(&state, 0, 0.0);
        }
    }
}

/// Query the default input device's sample rate and channel count without recording.
fn get_device_format() -> Option<(u32, u16)> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let device = host.default_input_device()?;
    let config = device.default_input_config().ok()?;
    Some((config.sample_rate().0, config.channels()))
}

fn load_icon(bytes: &[u8]) -> Icon {
    let img = image::load_from_memory(bytes)
        .expect("圖示載入失敗")
        .into_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).expect("圖示格式錯誤")
}

fn main() -> anyhow::Result<()> {
    let _instance_lock = match acquire_single_instance_lock() {
        Ok(lock) => lock,
        Err(e) => {
            eprintln!("⚠️  {e}");
            send_notification("Rtype", "已在執行中，本次啟動已略過");
            return Ok(());
        }
    };

    let config = config::Config::load()?;

    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    let display = event_loop.owned_display_handle();
    let proxy = event_loop.create_proxy();

    let proxy_menu = proxy.clone();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        let _ = proxy_menu.send_event(UserEvent::MenuEvent(e));
    }));

    let proxy_hk = proxy.clone();
    let hotkey_update = hotkey::start_listener(move |event| {
        let user_event = match event {
            hotkey::HotkeyEvent::Started(mode) => {
                eprintln!("快捷鍵：Started({mode:?})");
                UserEvent::HotkeyStarted(mode)
            }
            hotkey::HotkeyEvent::TranslateTapped => UserEvent::TranslateTapped,
            hotkey::HotkeyEvent::Stopped => UserEvent::HotkeyStopped,
            hotkey::HotkeyEvent::Cancelled => UserEvent::HotkeyCancelled,
            hotkey::HotkeyEvent::Dismissed => UserEvent::PanelDismissed,
            hotkey::HotkeyEvent::Confirmed => UserEvent::TranslateConfirmed,
        };
        let _ = proxy_hk.send_event(user_event);
    });

    let icon_idle = load_icon(include_bytes!("../assets/icon_idle.png"));
    let icon_recording = load_icon(include_bytes!("../assets/icon_recording.png"));

    let mut app = App {
        config,
        http_client: reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?,
        recording: None,
        recording_mode: hotkey::RecordingMode::Dictate,
        session_id: 0,
        selection_context: None,
        selection_task: None,
        selection_focus: None,
        panel_focus: None,
        translate_rev: 0,
        live_stt: None,
        rt: tokio::runtime::Runtime::new()?,
        tray: None,
        quit_id: MenuId::new("placeholder"),
        prefs_id: MenuId::new("placeholder-prefs"),
        proxy,
        hotkey_update,
        queued_config: None,
        icon_idle,
        icon_recording,
        display,
        hud: None,
        hud_state: HudState::Hidden,
        hud_cursor: (0.0, 0.0),
        animation_tick: 0,
    };

    event_loop.run_app(&mut app)?;
    Ok(())
}
