use std::sync::Mutex;

use arboard::Clipboard;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardType, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSData};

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

    // Restore clipboard on any exit path (normal return, early ?, or panic)
    let _guard = ClipboardGuard {
        backup: PasteboardSnapshot::take(),
    };

    let mut clipboard = Clipboard::new()?;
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

/// Every pasteboard item with all of its types and raw data, so images,
/// files and rich text survive the paste, not just plain text.
struct PasteboardSnapshot {
    items: Vec<Vec<(Retained<NSPasteboardType>, Retained<NSData>)>>,
}

impl PasteboardSnapshot {
    fn take() -> Self {
        autoreleasepool(|_| {
            let pasteboard = NSPasteboard::generalPasteboard();
            let items = pasteboard
                .pasteboardItems()
                .map(|items| {
                    items
                        .iter()
                        .map(|item| {
                            item.types()
                                .iter()
                                .filter_map(|ty| item.dataForType(&ty).map(|data| (ty, data)))
                                .collect::<Vec<_>>()
                        })
                        .filter(|entries| !entries.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            Self { items }
        })
    }

    fn restore(&self) {
        autoreleasepool(|_| {
            let pasteboard = NSPasteboard::generalPasteboard();
            pasteboard.clearContents();
            if self.items.is_empty() {
                return;
            }
            let objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = self
                .items
                .iter()
                .map(|entries| {
                    let item = NSPasteboardItem::new();
                    for (ty, data) in entries {
                        item.setData_forType(data, ty);
                    }
                    ProtocolObject::from_retained(item)
                })
                .collect();
            pasteboard.writeObjects(&NSArray::from_retained_slice(&objects));
        });
    }
}

struct ClipboardGuard {
    backup: PasteboardSnapshot,
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        self.backup.restore();
    }
}
