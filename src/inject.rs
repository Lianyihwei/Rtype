use arboard::Clipboard;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};

pub fn paste(text: &str) -> anyhow::Result<()> {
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
