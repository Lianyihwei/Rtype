use std::sync::Mutex;

use arboard::Clipboard;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};

/// Serializes clipboard probes (paste, selection copy) that run off the main
/// thread, so one cannot back up the other's temporary contents.
pub static CLIPBOARD_LOCK: Mutex<()> = Mutex::new(());

/// Paste `text` on a background thread so the winit event loop never waits on
/// the clipboard delays. `on_done` runs on that thread once the clipboard has
/// been restored.
pub fn paste_in_background(
    text: String,
    on_done: impl FnOnce(anyhow::Result<()>) + Send + 'static,
) {
    let spawned = std::thread::Builder::new()
        .name("paste".into())
        .spawn(move || on_done(paste(&text)));
    if let Err(e) = spawned {
        eprintln!("無法建立貼上執行緒: {}", e);
    }
}

fn paste(text: &str) -> anyhow::Result<()> {
    let _lock = CLIPBOARD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut clipboard = Clipboard::new()?;
    let backup = clipboard.get_text().ok();

    // Restore clipboard on any exit path (normal return, early ?, or panic)
    let _guard = ClipboardGuard {
        backup: backup.clone(),
    };

    clipboard.set_text(text)?;
    std::thread::sleep(std::time::Duration::from_millis(50));

    let mut enigo = Enigo::new(&Settings::default())?;
    enigo.key(Key::Meta, Direction::Press)?;
    let click_result = enigo.key(Key::Unicode('v'), Direction::Click);
    enigo.key(Key::Meta, Direction::Release)?;
    click_result?;

    std::thread::sleep(std::time::Duration::from_millis(300));
    Ok(())
    // _guard drops here and restores clipboard
}

struct ClipboardGuard {
    backup: Option<String>,
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        if let Some(prev) = &self.backup {
            if let Ok(mut cb) = Clipboard::new() {
                let _ = cb.set_text(prev.clone());
            }
        }
    }
}
