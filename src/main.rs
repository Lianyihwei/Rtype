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

use std::time::{Duration, Instant};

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
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{
    ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle,
};
use winit::window::WindowId;

#[derive(Debug)]
enum UserEvent {
    MenuEvent(MenuEvent),
    HotkeyPressed,
    HotkeyReleased,
    HotkeyCancelled,
    LiveText(String),
    TextReady(String),
    ActionReady(intent::ActionCommand),
    ApiError(String),
    ResetTray,
    OpenPrefs,
    ConfigUpdated(config::Config),
}

struct App {
    config: config::Config,
    http_client: reqwest::Client,
    recording: Option<audio::Recording>,
    // Persistent STT controller — created once in resumed(), lives for app lifetime
    live_stt: Option<LiveStt>,
    rt: tokio::runtime::Runtime,
    tray: Option<TrayIcon>,
    quit_id: MenuId,
    prefs_id: MenuId,
    proxy: EventLoopProxy<UserEvent>,
    icon_idle: Icon,
    icon_recording: Icon,
    display: OwnedDisplayHandle,
    hud: Option<Hud>,
    hud_state: HudState,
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
                .with_tooltip("Rtype — 按住 RightCmd 錄音")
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
                HudState::Recording(_) | HudState::Processing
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
            HudState::Recording(_) | HudState::Processing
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
            UserEvent::HotkeyPressed => {
                if self.recording.is_none() {
                    self.start_recording();
                }
            }

            UserEvent::HotkeyReleased => {
                if let Some(rec) = self.recording.take() {
                    // Signal STT end-of-session (thread stays alive for next session)
                    if let Some(stt) = &self.live_stt {
                        stt.end_session();
                    }

                    self.hud_state = HudState::Processing;
                    self.animation_tick = 0;
                    self.set_tooltip("Rtype — ⏳ 處理中");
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
                            self.rt.spawn(async move {
                                if config.jarvis_mode {
                                    match intent::process(&config, &client, &wav).await {
                                        Ok(intent::IntentResult::Text(text)) => {
                                            let _ = proxy.send_event(UserEvent::TextReady(text));
                                        }
                                        Ok(intent::IntentResult::Action(cmd)) => {
                                            let _ = proxy.send_event(UserEvent::ActionReady(cmd));
                                        }
                                        Err(e) => {
                                            let _ = proxy
                                                .send_event(UserEvent::ApiError(e.to_string()));
                                        }
                                    }
                                } else {
                                    match gemini::transcribe(&config, &client, &wav).await {
                                        Ok(text) => {
                                            let _ = proxy.send_event(UserEvent::TextReady(text));
                                        }
                                        Err(e) => {
                                            let _ = proxy
                                                .send_event(UserEvent::ApiError(e.to_string()));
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
            }

            UserEvent::LiveText(text) => {
                if matches!(&self.hud_state, HudState::Recording(_)) {
                    self.hud_state = HudState::Recording(text);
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

            UserEvent::TextReady(text) => {
                self.finish_hud();
                if !text.is_empty() {
                    if let Err(e) = inject::paste(&text) {
                        eprintln!("貼上失敗: {}", e);
                    }
                }
            }

            UserEvent::ActionReady(cmd) => {
                self.finish_hud();
                match executor::run(&cmd) {
                    Ok(desc) => eprintln!("⚡ {}", desc),
                    Err(e) => {
                        eprintln!("執行失敗: {}", e);
                        send_notification("Rtype", &format!("執行失敗：{}", e));
                    }
                }
            }

            UserEvent::ApiError(e) => {
                eprintln!("Gemini 錯誤: {}", e);
                self.finish_hud();
                self.set_tooltip("Rtype — ❌ 錯誤，請重試");
                // Item 12 — 發出系統通知，讓使用者即使沒看 menu bar 也能得知錯誤
                send_notification("Rtype", "轉錄失敗，請重試");
                let proxy = self.proxy.clone();
                self.rt.spawn(async move {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    let _ = proxy.send_event(UserEvent::ResetTray);
                });
            }

            UserEvent::ResetTray => {
                if self.recording.is_none() {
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
                self.config = new_cfg;
                eprintln!("設定已更新並套用");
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
        if let WindowEvent::RedrawRequested = event {
            if let Some(h) = &mut self.hud {
                if h.window.id() == window_id {
                    let state = self.hud_state.clone();
                    let tick = self.animation_tick;
                    h.redraw(&state, tick, 0.0);
                }
            }
        }
    }
}

impl App {
    fn start_recording(&mut self) {
        // Tell the persistent STT thread a new session is starting
        if let Some(stt) = &self.live_stt {
            stt.start_session();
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
                self.hud_state = HudState::Recording(String::new());
                self.set_icon(&self.icon_recording.clone());
                self.set_tooltip("Rtype — 🔴 錄音中");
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
        self.set_tooltip("Rtype — 按住 RightCmd 錄音");
    }

    fn finish_hud(&mut self) {
        self.hud_state = HudState::Hidden;
        if let Some(h) = &mut self.hud {
            h.hide();
        }
        self.reset_tray();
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
    hotkey::start_listener(config.hotkey.clone(), move |event| {
        let user_event = match event {
            hotkey::HotkeyEvent::Pressed => UserEvent::HotkeyPressed,
            hotkey::HotkeyEvent::Released => UserEvent::HotkeyReleased,
            hotkey::HotkeyEvent::Cancelled => UserEvent::HotkeyCancelled,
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
        live_stt: None,
        rt: tokio::runtime::Runtime::new()?,
        tray: None,
        quit_id: MenuId::new("placeholder"),
        prefs_id: MenuId::new("placeholder-prefs"),
        proxy,
        icon_idle,
        icon_recording,
        display,
        hud: None,
        hud_state: HudState::Hidden,
        animation_tick: 0,
    };

    event_loop.run_app(&mut app)?;
    Ok(())
}
