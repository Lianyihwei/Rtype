use std::num::NonZeroU32;
use std::sync::Arc;

use cosmic_text::{Attrs, Buffer, Color, FontSystem, Metrics, Shaping, SwashCache};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::{ActiveEventLoop, OwnedDisplayHandle};
use winit::window::{Window, WindowAttributes, WindowLevel};

const W: u32 = 520;
const H: u32 = 72;
const BG: u32 = 0x00_1A_1A_1A;

#[derive(Clone, PartialEq)]
pub enum HudState {
    Hidden,
    Recording(String),
    Processing,
}

pub struct Hud {
    surface: softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>,
    _context: softbuffer::Context<OwnedDisplayHandle>,
    pub window: Arc<Window>,
    font_system: FontSystem,
    swash_cache: SwashCache,
}

impl Hud {
    pub fn new(
        event_loop: &ActiveEventLoop,
        display: OwnedDisplayHandle,
    ) -> anyhow::Result<Self> {
        let attrs = WindowAttributes::default()
            .with_title("Rtype HUD")
            .with_inner_size(PhysicalSize::new(W, H))
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_transparent(false)
            .with_visible(false);

        let window = Arc::new(event_loop.create_window(attrs)?);

        if let Some(monitor) = event_loop.primary_monitor() {
            let ms = monitor.size();
            let mp = monitor.position();
            let x = mp.x + (ms.width as i32 - W as i32) / 2;
            let y = mp.y + ms.height as i32 - H as i32 - 80;
            window.set_outer_position(PhysicalPosition::new(x, y));
        }

        let context = softbuffer::Context::new(display)
            .map_err(|e| anyhow::anyhow!("softbuffer Context: {e}"))?;
        let mut surface = softbuffer::Surface::new(&context, window.clone())
            .map_err(|e| anyhow::anyhow!("softbuffer Surface: {e}"))?;
        surface
            .resize(NonZeroU32::new(W).unwrap(), NonZeroU32::new(H).unwrap())
            .map_err(|e| anyhow::anyhow!("softbuffer resize: {e}"))?;

        Ok(Hud {
            surface,
            _context: context,
            window,
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
        })
    }

    pub fn show(&mut self, state: &HudState, tick: u32) {
        self.window.set_visible(true);
        self.render(state, tick);
        self.window.request_redraw();
    }

    pub fn hide(&mut self) {
        self.window.set_visible(false);
    }

    pub fn redraw(&mut self, state: &HudState, tick: u32) {
        self.render(state, tick);
    }

    fn render(&mut self, state: &HudState, tick: u32) {
        let size = self.window.inner_size();
        let w = size.width.max(1);
        let h = size.height.max(1);

        // Render into pixel buffer first (no surface borrow during text rendering)
        let mut pixels = vec![BG; (w * h) as usize];
        match state {
            HudState::Hidden => {}
            HudState::Recording(text) => {
                let label = if text.is_empty() {
                    "🔴 請說話...".to_string()
                } else {
                    format!("🔴 {}", text)
                };
                self.draw_text(&mut pixels, w, h, &label);
            }
            HudState::Processing => {
                self.draw_text(&mut pixels, w, h, "⏳ 處理中");
                draw_loading_dots(&mut pixels, w, h, tick);
            }
        }

        // Copy to surface
        let Some(nzw) = NonZeroU32::new(w) else { return };
        let Some(nzh) = NonZeroU32::new(h) else { return };
        let _ = self.surface.resize(nzw, nzh);
        let Ok(mut buf) = self.surface.buffer_mut() else { return };
        buf.copy_from_slice(&pixels);
        let _ = buf.present();
    }

    fn draw_text(&mut self, pixels: &mut Vec<u32>, w: u32, h: u32, text: &str) {
        let pad = 16.0f32;
        let content_w = w as f32 - pad * 2.0;
        let font_size = 18.0f32;
        let line_h = 26.0f32;

        let mut buffer = Buffer::new(&mut self.font_system, Metrics::new(font_size, line_h));
        buffer.set_size(Some(content_w), Some(h as f32));
        buffer.set_text(text, &Attrs::new(), Shaping::Advanced, None);

        // Vertically center single-line text
        let text_top = ((h as f32 - line_h) / 2.0).round() as i32;
        let x_offset = pad as i32;

        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            Color::rgb(255, 255, 255),
            |x, y, rw, rh, color| {
                blend_rect(pixels, w, h, x + x_offset, y + text_top, rw, rh, color);
            },
        );
    }
}

fn draw_loading_dots(pixels: &mut Vec<u32>, w: u32, h: u32, tick: u32) {
    // 3 bouncing dots, rightmost quarter of the bar
    let dot_r = 5i32;
    let gap = 14i32;
    let total_w = 3 * (dot_r * 2) + 2 * gap;
    let start_x = (w as i32 * 3 / 4) - total_w / 2;
    let cy = h as i32 / 2;
    let active = (tick / 4) % 3; // cycle every 4 ticks (~480ms at 120ms/tick)

    for i in 0..3i32 {
        let cx = start_x + i * (dot_r * 2 + gap) + dot_r;
        let color = if i == active as i32 {
            0x00_FF_FF_FF // bright white
        } else {
            0x00_44_44_44 // dim
        };
        draw_circle(pixels, w, h, cx, cy, dot_r, color);
    }
}

fn blend_rect(
    pixels: &mut Vec<u32>,
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    rw: u32,
    rh: u32,
    color: Color,
) {
    let a = color.a() as u32;
    if a == 0 {
        return;
    }
    for dy in 0..rh as i32 {
        for dx in 0..rw as i32 {
            let px = x + dx;
            let py = y + dy;
            if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                continue;
            }
            let idx = py as usize * w as usize + px as usize;
            if idx >= pixels.len() {
                continue;
            }
            let bg = pixels[idx];
            let bg_r = (bg >> 16) & 0xff;
            let bg_g = (bg >> 8) & 0xff;
            let bg_b = bg & 0xff;
            let r = (color.r() as u32 * a + bg_r * (255 - a)) / 255;
            let g = (color.g() as u32 * a + bg_g * (255 - a)) / 255;
            let b = (color.b() as u32 * a + bg_b * (255 - a)) / 255;
            pixels[idx] = (r << 16) | (g << 8) | b;
        }
    }
}

fn draw_circle(pixels: &mut Vec<u32>, w: u32, h: u32, cx: i32, cy: i32, r: i32, color: u32) {
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r * r {
                let x = cx + dx;
                let y = cy + dy;
                if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
                    pixels[y as usize * w as usize + x as usize] = color;
                }
            }
        }
    }
}
