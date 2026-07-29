use std::num::NonZeroU32;
use std::sync::Arc;

use image::ImageReader;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::{ActiveEventLoop, OwnedDisplayHandle};
use winit::window::{Window, WindowAttributes, WindowLevel};

const W: u32 = 360;
const H: u32 = 112;
const BG: u32 = 0x00_04_06_0B;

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
    pet: (Vec<u8>, u32, u32),
}

impl Hud {
    pub fn new(event_loop: &ActiveEventLoop, display: OwnedDisplayHandle) -> anyhow::Result<Self> {
        let attrs = WindowAttributes::default()
            .with_title("Rtype HUD")
            .with_inner_size(PhysicalSize::new(W, H))
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_transparent(true)
            .with_visible(false);
        let window = Arc::new(event_loop.create_window(attrs)?);
        if let Some(monitor) = event_loop.primary_monitor() {
            let ms = monitor.size();
            let mp = monitor.position();
            window.set_outer_position(PhysicalPosition::new(
                mp.x + (ms.width as i32 - W as i32) / 2,
                mp.y + ms.height as i32 * 3 / 4 - H as i32 / 2,
            ));
        }
        let context = softbuffer::Context::new(display)
            .map_err(|e| anyhow::anyhow!("softbuffer Context: {e}"))?;
        let mut surface = softbuffer::Surface::new(&context, window.clone())
            .map_err(|e| anyhow::anyhow!("softbuffer Surface: {e}"))?;
        surface
            .resize(NonZeroU32::new(W).unwrap(), NonZeroU32::new(H).unwrap())
            .map_err(|e| anyhow::anyhow!("softbuffer resize: {e}"))?;
        let image = ImageReader::new(std::io::Cursor::new(include_bytes!(
            "../assets/pet/rtype-pet-source.png"
        )))
        .with_guessed_format()?
        .decode()?
        .into_rgba8();
        let (pw, ph) = image.dimensions();
        let mut pet = image.into_raw();
        for px in pet.chunks_exact_mut(4) {
            if px[0] > 210 && px[2] > 150 && px[1] < 90 {
                px[3] = 0;
            }
        }
        Ok(Self {
            surface,
            _context: context,
            window,
            pet: (pet, pw, ph),
        })
    }
    pub fn show(&mut self, state: &HudState, tick: u32, level: f32) {
        self.window.set_visible(true);
        self.render(state, tick, level);
        self.window.request_redraw();
    }
    pub fn hide(&mut self) {
        self.window.set_visible(false);
    }
    pub fn redraw(&mut self, state: &HudState, tick: u32, level: f32) {
        self.render(state, tick, level);
    }
    fn render(&mut self, state: &HudState, tick: u32, level: f32) {
        let mut pixels = vec![BG; (W * H) as usize];
        match state {
            HudState::Recording(_) => {
                draw_pet(&mut pixels, &self.pet, 16, 16, 76, tick);
                draw_tail(&mut pixels, 102, 58, level, tick);
            }
            HudState::Processing => {
                draw_pet(&mut pixels, &self.pet, 16, 18, 72, tick);
                draw_blocks(&mut pixels, tick);
            }
            HudState::Hidden => {}
        }
        let Ok(mut buf) = self.surface.buffer_mut() else {
            return;
        };
        buf.copy_from_slice(&pixels);
        let _ = buf.present();
    }
}

fn draw_pet(out: &mut [u32], pet: &(Vec<u8>, u32, u32), x: i32, y: i32, size: u32, tick: u32) {
    let bob = ((tick as f32 * 0.16).sin() * 2.0) as i32;
    for dy in 0..size {
        for dx in 0..size {
            let sx = dx * pet.1 / size;
            let sy = dy * pet.2 / size;
            let i = ((sy * pet.1 + sx) * 4) as usize;
            if pet.0[i + 3] > 0 {
                blend(
                    out,
                    x + dx as i32,
                    y + dy as i32 + bob,
                    pet.0[i],
                    pet.0[i + 1],
                    pet.0[i + 2],
                    pet.0[i + 3],
                );
            }
        }
    }
}
fn draw_tail(out: &mut [u32], x: i32, cy: i32, level: f32, tick: u32) {
    for i in 0..23 {
        let t = i as f32 / 22.0;
        let wave = (tick as f32 * 0.32 + i as f32 * 0.7).sin().abs();
        let high = (7.0 + wave * 14.0 + (level * 12.0).min(1.0) * 30.0 * (1.0 - t)) as i32;
        let r = (55.0 + 120.0 * t) as u8;
        let b = (255.0 - 30.0 * t) as u8;
        rect(out, x + i * 10, cy - high / 2, 3, high, r, 220, b, 235);
    }
}
fn draw_blocks(out: &mut [u32], tick: u32) {
    let widths = [30, 44, 26, 52, 34];
    let mut x = 108;
    for (i, width) in widths.iter().enumerate() {
        let a = (120.0 + ((tick as f32 * 0.13 - i as f32 * 0.5).sin() + 1.0) * 55.0) as u8;
        rect(out, x, 43, *width, 16, 70 + i as u8 * 22, 210, 255, a);
        x += *width + 7;
    }
    rect(out, 108, 73, 205, 1, 65, 82, 110, 120);
    rect(
        out,
        108,
        73,
        ((tick % 44) * 5).max(7) as i32,
        2,
        88,
        220,
        255,
        230,
    );
}
fn rect(out: &mut [u32], x: i32, y: i32, width: i32, height: i32, r: u8, g: u8, b: u8, a: u8) {
    for yy in y..y + height {
        for xx in x..x + width {
            blend(out, xx, yy, r, g, b, a);
        }
    }
}
fn blend(out: &mut [u32], x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
    if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 {
        return;
    }
    let i = y as usize * W as usize + x as usize;
    let bg = out[i];
    let a = a as u32;
    out[i] = (((r as u32 * a + ((bg >> 16) & 255) * (255 - a)) / 255) << 16)
        | (((g as u32 * a + ((bg >> 8) & 255) * (255 - a)) / 255) << 8)
        | ((b as u32 * a + (bg & 255) * (255 - a)) / 255);
}
