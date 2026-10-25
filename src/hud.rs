use std::num::NonZeroU32;
use std::sync::Arc;

use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event_loop::{ActiveEventLoop, OwnedDisplayHandle};
use winit::monitor::MonitorHandle;
use winit::window::{Window, WindowAttributes, WindowLevel};

use crate::gemini::Language;
use crate::hotkey::RecordingMode;

// Logical points. Drawing converts them to physical pixels with the window scale.
const HUD_W: u32 = 176;
const HUD_H: u32 = 56;
const PANEL_W: u32 = 700;
const PANEL_H: u32 = 640;
const BG: u32 = 0x00_04_06_0B;
// The capsule's bottom edge sits 72 pt above the monitor bottom; the window adds 8 pt below the pill.
const CAPSULE_BOTTOM: i32 = 64;
const BARS: i32 = 11;
const CLOSE_CX: f32 = PANEL_W as f32 - 20.0;
const CLOSE_CY: f32 = 24.0;
const QUESTION_Y: i32 = 56;
const QUESTION_X: f32 = 36.0;
const TEXT_W: f32 = PANEL_W as f32 - 72.0;
const ANSWER_W: f32 = PANEL_W as f32 - 68.0;
const SELECTED_MAX_CHARS: usize = 84;
const ANSWER_PAD: i32 = 18;
// Translate panel: the language row sits between the title and the text.
const TRANSLATE_TOP: i32 = 92;
const ROW_Y: f32 = 48.0;
const ROW_H: f32 = 28.0;
const CHIP_X0: f32 = 24.0;
const CHIP_GAP: f32 = 8.0;
const COPY_W: f32 = 72.0;
const COPY_X: f32 = PANEL_W as f32 - 24.0 - COPY_W;

#[derive(Clone, PartialEq)]
pub enum HudState {
    Hidden,
    Recording {
        mode: RecordingMode,
        text: String,
    },
    Processing {
        mode: RecordingMode,
    },
    AskResult {
        selected_text: Option<String>,
        question: String,
        answer: String,
    },
    TranslateResult {
        source: String,
        instruction: Option<String>,
        target: Language,
        /// Translation, or a loading/error message when `ready` is false.
        translation: String,
        ready: bool,
        copied: bool,
    },
}

impl HudState {
    pub fn is_panel(&self) -> bool {
        matches!(
            self,
            HudState::AskResult { .. } | HudState::TranslateResult { .. }
        )
    }
}

/// The text blocks shared by the Ask and Translate panels.
struct PanelText<'a> {
    top: i32,
    question: &'a str,
    selected: Option<&'a str>,
    heading: String,
    answer: &'a str,
    markdown: bool,
}

fn panel_text(state: &HudState) -> Option<PanelText<'_>> {
    match state {
        HudState::AskResult {
            selected_text,
            question,
            answer,
        } => Some(PanelText {
            top: QUESTION_Y,
            question,
            selected: selected_text.as_deref(),
            heading: "回答".to_string(),
            answer,
            markdown: true,
        }),
        HudState::TranslateResult {
            source,
            instruction,
            target,
            translation,
            ..
        } => {
            let resolved = target.resolve(source).label();
            // With Auto, a spoken instruction may pick the language itself.
            let heading = match (target, instruction) {
                (Language::Auto, Some(_)) => "譯文 · 依口述指令".to_string(),
                (Language::Auto, None) => format!("譯文 · 自動（{}）", resolved),
                _ => format!("譯文 · {}", resolved),
            };
            Some(PanelText {
                top: TRANSLATE_TOP,
                question: instruction.as_deref().unwrap_or("翻譯選取文字"),
                selected: Some(source),
                heading,
                answer: translation,
                markdown: false,
            })
        }
        _ => None,
    }
}

pub struct Hud {
    surface: softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>,
    _context: softbuffer::Context<OwnedDisplayHandle>,
    pub window: Arc<Window>,
    font_system: FontSystem,
    swash_cache: SwashCache,
    scale: f32,
    size: (u32, u32),
    scroll_offset: f32,
}

impl Hud {
    pub fn new(event_loop: &ActiveEventLoop, display: OwnedDisplayHandle) -> anyhow::Result<Self> {
        let attrs = WindowAttributes::default()
            .with_title("Rtype")
            .with_inner_size(LogicalSize::new(HUD_W, HUD_H))
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_transparent(true)
            .with_visible(false);
        let window = Arc::new(event_loop.create_window(attrs)?);
        let scale = window.scale_factor() as f32;
        let (pw, ph) = physical_size((HUD_W, HUD_H), scale);
        if let Some(monitor) = event_loop.primary_monitor() {
            window.set_outer_position(placement(&monitor, (pw, ph), scale, false));
        }
        let context = softbuffer::Context::new(display)
            .map_err(|e| anyhow::anyhow!("softbuffer Context: {e}"))?;
        let mut surface = softbuffer::Surface::new(&context, window.clone())
            .map_err(|e| anyhow::anyhow!("softbuffer Surface: {e}"))?;
        surface
            .resize(NonZeroU32::new(pw).unwrap(), NonZeroU32::new(ph).unwrap())
            .map_err(|e| anyhow::anyhow!("softbuffer resize: {e}"))?;
        Ok(Self {
            surface,
            _context: context,
            window,
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
            scale,
            size: (pw, ph),
            scroll_offset: 0.0,
        })
    }

    pub fn show(&mut self, state: &HudState, tick: u32, level: f32) {
        // The window may have moved to a screen with a different scale.
        self.scale = self.window.scale_factor() as f32;
        let size = if state.is_panel() {
            self.scroll_offset = 0.0;
            (PANEL_W, PANEL_H)
        } else {
            (HUD_W, HUD_H)
        };
        self.set_size(size);
        self.render(state, tick, level);
        self.window.set_visible(true);
        self.window.request_redraw();
    }

    pub fn hide(&mut self) {
        self.window.set_visible(false);
        self.set_size((HUD_W, HUD_H));
    }

    pub fn redraw(&mut self, state: &HudState, tick: u32, level: f32) {
        self.render(state, tick, level);
    }

    // `dy` is logical points; positive scrolls the answer down.
    pub fn scroll(&mut self, state: &HudState, dy: f32) {
        let Some(text) = panel_text(state) else {
            return;
        };
        let layout = panel_layout(&mut self.font_system, self.scale, &text);
        let content = content_height(&layout.answer, self.scale) + ANSWER_PAD * 2;
        let max = (content - layout.body_h).max(0) as f32;
        self.scroll_offset = (self.scroll_offset + dy).clamp(0.0, max);
        self.render(state, 0, 0.0);
    }

    // `size` is logical. `self.size` stays physical, matching the softbuffer buffer.
    fn set_size(&mut self, size: (u32, u32)) {
        let physical = physical_size(size, self.scale);
        if self.size == physical {
            return;
        }
        let (w, h) = physical;
        let _ = self
            .surface
            .resize(NonZeroU32::new(w).unwrap(), NonZeroU32::new(h).unwrap());
        let _ = self
            .window
            .request_inner_size(LogicalSize::new(size.0, size.1));
        if let Some(monitor) = self.window.current_monitor() {
            let panel = size == (PANEL_W, PANEL_H);
            self.window
                .set_outer_position(placement(&monitor, physical, self.scale, panel));
        }
        self.size = physical;
    }

    fn render(&mut self, state: &HudState, tick: u32, level: f32) {
        let (w, h) = self.size;
        let scale = self.scale;
        let mut pixels = vec![BG; (w * h) as usize];
        match state {
            HudState::Recording { .. } => {
                draw_capsule(&mut pixels, w, h, scale);
                draw_waveform(&mut pixels, w, h, scale, level, tick, false);
            }
            HudState::Processing { .. } => {
                draw_capsule(&mut pixels, w, h, scale);
                draw_waveform(&mut pixels, w, h, scale, 0.15, tick, true);
            }
            HudState::AskResult { .. } | HudState::TranslateResult { .. } => {
                if let Some(text) = panel_text(state) {
                    draw_panel(
                        &mut pixels,
                        w,
                        h,
                        scale,
                        &mut self.font_system,
                        &mut self.swash_cache,
                        &text,
                        self.scroll_offset,
                    );
                }
                if let HudState::TranslateResult { target, copied, .. } = state {
                    draw_translate_controls(
                        &mut pixels,
                        w,
                        h,
                        scale,
                        &mut self.font_system,
                        &mut self.swash_cache,
                        *target,
                        *copied,
                    );
                }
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

// Logical point hit test for the Ask panel close button (28x28 pt box).
pub fn is_close_button(x: f32, y: f32) -> bool {
    (x - CLOSE_CX).abs() <= 14.0 && (y - CLOSE_CY).abs() <= 14.0
}

// Language chips as (x, width) in logical points, in `Language::MENU` order.
fn chip_rects() -> Vec<(f32, f32)> {
    let mut x = CHIP_X0;
    Language::MENU
        .iter()
        .map(|lang| {
            let w = 28.0 + 14.0 * lang.label().chars().count() as f32;
            let rect = (x, w);
            x += w + CHIP_GAP;
            rect
        })
        .collect()
}

fn in_row(y: f32) -> bool {
    (ROW_Y..ROW_Y + ROW_H).contains(&y)
}

/// Logical point hit test for the Translate panel language row.
pub fn language_at(x: f32, y: f32) -> Option<Language> {
    if !in_row(y) {
        return None;
    }
    chip_rects()
        .into_iter()
        .zip(Language::MENU)
        .find(|((cx, cw), _)| (*cx..cx + cw).contains(&x))
        .map(|(_, lang)| lang)
}

/// Logical point hit test for the Translate panel copy button.
pub fn is_copy_button(x: f32, y: f32) -> bool {
    in_row(y) && (COPY_X..COPY_X + COPY_W).contains(&x)
}

pub fn mode_name(mode: RecordingMode) -> &'static str {
    match mode {
        RecordingMode::Dictate => "口述輸入",
        RecordingMode::Translate => "翻譯",
        RecordingMode::Ask => "Ask Anything",
    }
}

fn physical_size(size: (u32, u32), scale: f32) -> (u32, u32) {
    (
        (size.0 as f32 * scale).round() as u32,
        (size.1 as f32 * scale).round() as u32,
    )
}

// Capsule sits at the bottom of the screen, the Ask panel is centered.
fn placement(
    monitor: &MonitorHandle,
    size: (u32, u32),
    scale: f32,
    panel: bool,
) -> PhysicalPosition<i32> {
    let ms = monitor.size();
    let mp = monitor.position();
    let (w, h) = (size.0 as i32, size.1 as i32);
    let y = if panel {
        mp.y + (ms.height as i32 - h) / 2
    } else {
        mp.y + ms.height as i32 - h - px(CAPSULE_BOTTOM, scale)
    };
    PhysicalPosition::new(mp.x + (ms.width as i32 - w) / 2, y)
}

fn px(v: i32, scale: f32) -> i32 {
    (v as f32 * scale).round() as i32
}

fn draw_capsule(out: &mut [u32], w: u32, h: u32, scale: f32) {
    round_rect(out, w, h, scale, 10, 8, 156, 40, 20, 255, 255, 255, 36);
    round_rect(out, w, h, scale, 11, 9, 154, 38, 20, 18, 18, 18, 245);

    draw_disc(out, w, h, scale, 30.0, 28.0, 14.0, 72, 72, 74, 255);
    let c = 3.54;
    draw_line(
        out,
        w,
        h,
        scale,
        30.0 - c,
        28.0 - c,
        30.0 + c,
        28.0 + c,
        2.0,
        255,
        255,
        255,
        255,
    );
    draw_line(
        out,
        w,
        h,
        scale,
        30.0 + c,
        28.0 - c,
        30.0 - c,
        28.0 + c,
        2.0,
        255,
        255,
        255,
        255,
    );

    draw_disc(out, w, h, scale, 146.0, 28.0, 14.0, 245, 245, 245, 255);
    draw_line(
        out, w, h, scale, 141.0, 28.5, 144.5, 32.0, 2.2, 0, 0, 0, 255,
    );
    draw_line(
        out, w, h, scale, 144.5, 32.0, 151.0, 23.5, 2.2, 0, 0, 0, 255,
    );
}

// Hint, language chips and copy button on top of the shared panel.
fn draw_translate_controls(
    out: &mut [u32],
    w: u32,
    h: u32,
    scale: f32,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    target: Language,
    copied: bool,
) {
    let mut hint = text_buffer(
        font_system,
        scale,
        12.0,
        20.0,
        220.0,
        &plain("Enter 取代 · Esc 關閉"),
        None,
    );
    draw_buffer(
        out,
        w,
        h,
        scale,
        font_system,
        swash_cache,
        &mut hint,
        24.0,
        15.0,
        None,
        Color::rgb(140, 140, 140),
    );
    let copy_label = if copied { "已複製" } else { "複製" };
    let buttons = chip_rects()
        .into_iter()
        .zip(Language::MENU.map(|l| (l.label(), l == target)))
        .chain(std::iter::once(((COPY_X, COPY_W), (copy_label, false))));
    for ((x, bw), (label, selected)) in buttons {
        let (fill, text) = if selected {
            ((235, 235, 235), Color::rgb(20, 20, 20))
        } else {
            ((52, 52, 56), Color::rgb(225, 225, 225))
        };
        round_rect(
            out,
            w,
            h,
            scale,
            x as i32,
            ROW_Y as i32,
            bw as i32,
            ROW_H as i32,
            14,
            fill.0,
            fill.1,
            fill.2,
            255,
        );
        let mut buf = text_buffer(
            font_system,
            scale,
            13.0,
            18.0,
            bw,
            &plain(label),
            Some(Align::Center),
        );
        draw_buffer(
            out,
            w,
            h,
            scale,
            font_system,
            swash_cache,
            &mut buf,
            x,
            ROW_Y + 5.0,
            None,
            text,
        );
    }
}

fn draw_panel(
    out: &mut [u32],
    w: u32,
    h: u32,
    scale: f32,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    text: &PanelText,
    scroll: f32,
) {
    round_rect(out, w, h, scale, 0, 0, 700, 640, 14, 255, 255, 255, 31);
    round_rect(out, w, h, scale, 1, 1, 698, 638, 13, 30, 30, 32, 250);

    let mut title = text_buffer(
        font_system,
        scale,
        15.0,
        20.0,
        PANEL_W as f32,
        &[("Rtype".to_string(), true)],
        Some(Align::Center),
    );
    draw_buffer(
        out,
        w,
        h,
        scale,
        font_system,
        swash_cache,
        &mut title,
        0.0,
        14.0,
        None,
        Color::rgb(240, 240, 240),
    );
    let c = 3.89;
    draw_line(
        out,
        w,
        h,
        scale,
        CLOSE_CX - c,
        CLOSE_CY - c,
        CLOSE_CX + c,
        CLOSE_CY + c,
        1.6,
        160,
        160,
        160,
        255,
    );
    draw_line(
        out,
        w,
        h,
        scale,
        CLOSE_CX + c,
        CLOSE_CY - c,
        CLOSE_CX - c,
        CLOSE_CY + c,
        1.6,
        160,
        160,
        160,
        255,
    );

    let mut layout = panel_layout(font_system, scale, text);
    draw_buffer(
        out,
        w,
        h,
        scale,
        font_system,
        swash_cache,
        &mut layout.question,
        QUESTION_X,
        text.top as f32,
        None,
        Color::rgb(225, 225, 225),
    );
    if let Some(selected) = &mut layout.selected {
        let selected_h = content_height(selected, scale);
        rect(
            out,
            w,
            h,
            scale,
            40,
            layout.selected_y,
            1,
            selected_h,
            80,
            80,
            80,
            255,
        );
        draw_buffer(
            out,
            w,
            h,
            scale,
            font_system,
            swash_cache,
            selected,
            52.0,
            layout.selected_y as f32,
            None,
            Color::rgb(150, 150, 150),
        );
    }

    let card_x = 16;
    let card_w = PANEL_W as i32 - 32;
    let card_y = layout.card_y;
    let card_h = PANEL_H as i32 - 16 - card_y;
    round_rect(
        out, w, h, scale, card_x, card_y, card_w, card_h, 12, 255, 255, 255, 20,
    );
    round_rect(
        out,
        w,
        h,
        scale,
        card_x + 1,
        card_y + 1,
        card_w - 2,
        card_h - 2,
        11,
        38,
        38,
        40,
        255,
    );
    let mut heading = text_buffer(
        font_system,
        scale,
        14.0,
        20.0,
        (card_w - 36) as f32,
        &[(text.heading.clone(), true)],
        None,
    );
    draw_buffer(
        out,
        w,
        h,
        scale,
        font_system,
        swash_cache,
        &mut heading,
        (card_x + 18) as f32,
        (card_y + 12) as f32,
        None,
        Color::rgb(230, 230, 230),
    );
    rect(
        out,
        w,
        h,
        scale,
        card_x + 1,
        card_y + 44,
        card_w - 2,
        1,
        255,
        255,
        255,
        20,
    );

    let body_y = card_y + 45;
    let clip = (
        px(card_x, scale),
        px(body_y, scale),
        px(card_x + card_w, scale),
        px(body_y + layout.body_h, scale),
    );
    draw_buffer(
        out,
        w,
        h,
        scale,
        font_system,
        swash_cache,
        &mut layout.answer,
        (card_x + 18) as f32,
        (body_y + ANSWER_PAD) as f32 - scroll,
        Some(clip),
        Color::rgb(236, 236, 236),
    );
}

fn plain(text: &str) -> Vec<(String, bool)> {
    vec![(text.to_string(), false)]
}

// Collapses whitespace and cuts long selections so they fit in two lines.
fn short_selection(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= SELECTED_MAX_CHARS {
        return flat;
    }
    let mut cut: String = flat.chars().take(SELECTED_MAX_CHARS - 1).collect();
    cut.push('…');
    cut
}

// Light Markdown: `#` lines become bold, `- `/`* ` become bullets, `**x**` becomes bold.
fn markdown_spans(answer: &str) -> Vec<(String, bool)> {
    let mut spans = Vec::new();
    let lines: Vec<&str> = answer.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let heading = trimmed.starts_with('#');
        let (lead, body) = if heading {
            ("", trimmed.trim_start_matches('#').trim_start())
        } else if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            ("•  ", rest)
        } else {
            ("", *line)
        };
        if !lead.is_empty() {
            spans.push((lead.to_string(), false));
        }
        for (j, part) in body.split("**").enumerate() {
            let text: String = part.chars().filter(|c| *c != '*' && *c != '`').collect();
            if !text.is_empty() {
                spans.push((text, heading || j % 2 == 1));
            }
        }
        if i + 1 < lines.len() {
            spans.push(("\n".to_string(), false));
        }
    }
    spans
}

struct AskLayout {
    question: Buffer,
    selected: Option<Buffer>,
    selected_y: i32,
    answer: Buffer,
    card_y: i32,
    body_h: i32,
}

fn panel_layout(font_system: &mut FontSystem, scale: f32, text: &PanelText) -> AskLayout {
    let question_buf = text_buffer(
        font_system,
        scale,
        14.0,
        20.0,
        TEXT_W,
        &plain(text.question),
        None,
    );
    let mut y = text.top + content_height(&question_buf, scale);
    let selected_y = y + 8;
    let selected = text.selected.map(|text| {
        text_buffer(
            font_system,
            scale,
            14.0,
            20.0,
            TEXT_W - 16.0,
            &plain(&short_selection(text)),
            None,
        )
    });
    if let Some(buf) = &selected {
        y = selected_y + content_height(buf, scale);
    }
    let card_y = y + 12;
    let card_h = PANEL_H as i32 - 16 - card_y;
    let spans = if text.markdown {
        markdown_spans(text.answer)
    } else {
        plain(text.answer)
    };
    let answer_buf = text_buffer(font_system, scale, 16.0, 28.0, ANSWER_W, &spans, None);
    AskLayout {
        question: question_buf,
        selected,
        selected_y,
        answer: answer_buf,
        card_y,
        body_h: card_h - 45 - 1,
    }
}

// Buffer metrics are logical font size and line height multiplied by the scale.
fn text_buffer(
    font_system: &mut FontSystem,
    scale: f32,
    font_size: f32,
    line_height: f32,
    width: f32,
    spans: &[(String, bool)],
    align: Option<Align>,
) -> Buffer {
    let mut buffer = Buffer::new(
        font_system,
        Metrics::new(font_size * scale, line_height * scale),
    );
    buffer.set_size(Some(width * scale), None);
    let plain_attrs = Attrs::new().family(Family::Name("PingFang TC"));
    let bold_attrs = plain_attrs.clone().weight(Weight::BOLD);
    let runs: Vec<(&str, Attrs)> = spans
        .iter()
        .map(|(text, bold)| {
            let attrs = if *bold {
                bold_attrs.clone()
            } else {
                plain_attrs.clone()
            };
            (text.as_str(), attrs)
        })
        .collect();
    buffer.set_rich_text(runs, &plain_attrs, Shaping::Advanced, align);
    buffer.shape_until_scroll(font_system, false);
    buffer
}

// Logical height of the laid-out text.
fn content_height(buffer: &Buffer, scale: f32) -> i32 {
    let mut height = 0.0f32;
    for run in buffer.layout_runs() {
        height = height.max(run.line_top + run.line_height);
    }
    (height / scale).ceil() as i32
}

// `origin` is logical. `clip` is physical (x0, y0, x1, y1).
fn draw_buffer(
    out: &mut [u32],
    canvas_w: u32,
    canvas_h: u32,
    scale: f32,
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    buffer: &mut Buffer,
    x: f32,
    y: f32,
    clip: Option<(i32, i32, i32, i32)>,
    color: Color,
) {
    let origin_x = (x * scale).round() as i32;
    let origin_y = (y * scale).round() as i32;
    buffer.draw(
        font_system,
        swash_cache,
        color,
        |gx, gy, gw, gh, glyph_color| {
            let (mut x0, mut y0) = (origin_x + gx, origin_y + gy);
            let (mut x1, mut y1) = (x0 + gw as i32, y0 + gh as i32);
            if let Some((cx0, cy0, cx1, cy1)) = clip {
                x0 = x0.max(cx0);
                y0 = y0.max(cy0);
                x1 = x1.min(cx1);
                y1 = y1.min(cy1);
            }
            fill_rect(
                out,
                canvas_w,
                canvas_h,
                x0,
                y0,
                x1 - x0,
                y1 - y0,
                glyph_color.r(),
                glyph_color.g(),
                glyph_color.b(),
                glyph_color.a(),
            );
        },
    );
}

fn draw_waveform(out: &mut [u32], w: u32, h: u32, scale: f32, level: f32, tick: u32, travel: bool) {
    for i in 0..BARS {
        let t = i as f32 / (BARS - 1) as f32;
        let envelope = 1.0 - (t * 2.0 - 1.0).abs() * 0.6;
        // Processing sends a slow wave from left to right; recording wobbles in place.
        let wobble = if travel {
            (i as f32 * 0.6 - tick as f32 * 0.12).sin() * 0.5 + 0.5
        } else {
            (tick as f32 * 0.3 + i as f32 * 0.9).sin().abs()
        };
        let bar_h = (4.0 + (level.clamp(0.0, 1.0) * 14.0 + wobble * 2.5) * envelope).min(18.0);
        let x = 61.75 + i as f32 * 5.0 + 1.25;
        draw_line(
            out,
            w,
            h,
            scale,
            x,
            28.0 - bar_h / 2.0 + 1.25,
            x,
            28.0 + bar_h / 2.0 - 1.25,
            2.5,
            240,
            240,
            240,
            255,
        );
    }
}

fn draw_disc(
    out: &mut [u32],
    w: u32,
    h: u32,
    scale: f32,
    cx: f32,
    cy: f32,
    radius: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    draw_line(out, w, h, scale, cx, cy, cx, cy, radius * 2.0, r, g, b, a);
}

// Anti-aliased thick segment with round ends. Coordinates and thickness are logical.
fn draw_line(
    out: &mut [u32],
    canvas_w: u32,
    canvas_h: u32,
    scale: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let (x0, y0, x1, y1) = (x0 * scale, y0 * scale, x1 * scale, y1 * scale);
    let half = thickness * scale / 2.0;
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len_sq = (dx * dx + dy * dy).max(1e-6);
    let min_x = (x0.min(x1) - half - 1.0).floor() as i32;
    let max_x = (x0.max(x1) + half + 1.0).ceil() as i32;
    let min_y = (y0.min(y1) - half - 1.0).floor() as i32;
    let max_y = (y0.max(y1) + half + 1.0).ceil() as i32;
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
            let t = (((cx - x0) * dx + (cy - y0) * dy) / len_sq).clamp(0.0, 1.0);
            let (qx, qy) = (x0 + dx * t, y0 + dy * t);
            let dist = ((cx - qx).powi(2) + (cy - qy).powi(2)).sqrt();
            // 1 px soft edge around the stroke outline.
            let cover = (half + 0.5 - dist).clamp(0.0, 1.0);
            if cover > 0.0 {
                let alpha = (a as f32 * cover) as u8;
                blend(out, canvas_w, canvas_h, px, py, r, g, b, alpha);
            }
        }
    }
}

fn round_rect(
    out: &mut [u32],
    canvas_w: u32,
    canvas_h: u32,
    scale: f32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    radius: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let (x0, y0) = (px(x, scale), px(y, scale));
    let width = px(x + width, scale) - x0;
    let height = px(y + height, scale) - y0;
    let (x, y) = (x0, y0);
    let radius = px(radius, scale).min(width / 2).min(height / 2);
    let radius_sq = radius * radius;
    for yy in y..y + height {
        for xx in x..x + width {
            let cx = if xx < x + radius {
                x + radius - 1
            } else if xx >= x + width - radius {
                x + width - radius
            } else {
                xx
            };
            let cy = if yy < y + radius {
                y + radius - 1
            } else if yy >= y + height - radius {
                y + height - radius
            } else {
                yy
            };
            let dx = xx - cx;
            let dy = yy - cy;
            if dx * dx + dy * dy <= radius_sq {
                blend(out, canvas_w, canvas_h, xx, yy, r, g, b, a);
            }
        }
    }
}

fn rect(
    out: &mut [u32],
    canvas_w: u32,
    canvas_h: u32,
    scale: f32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let x0 = px(x, scale);
    let y0 = px(y, scale);
    fill_rect(
        out,
        canvas_w,
        canvas_h,
        x0,
        y0,
        px(x + width, scale) - x0,
        px(y + height, scale) - y0,
        r,
        g,
        b,
        a,
    );
}

// Takes physical pixel coordinates.
fn fill_rect(
    out: &mut [u32],
    canvas_w: u32,
    canvas_h: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    for yy in y..y + height {
        for xx in x..x + width {
            blend(out, canvas_w, canvas_h, xx, yy, r, g, b, a);
        }
    }
}

fn blend(
    out: &mut [u32],
    canvas_w: u32,
    canvas_h: u32,
    x: i32,
    y: i32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    if x < 0
        || y < 0
        || x >= canvas_w as i32
        || y >= canvas_h as i32
        || y as usize * canvas_w as usize + x as usize >= out.len()
    {
        return;
    }
    let i = y as usize * canvas_w as usize + x as usize;
    let bg = out[i];
    let a = a as u32;
    out[i] = (((r as u32 * a + ((bg >> 16) & 255) * (255 - a)) / 255) << 16)
        | (((g as u32 * a + ((bg >> 8) & 255) * (255 - a)) / 255) << 8)
        | ((b as u32 * a + (bg & 255) * (255 - a)) / 255);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_row_hit_test_follows_menu_order() {
        let y = ROW_Y + 10.0;
        assert_eq!(language_at(CHIP_X0 + 1.0, y), Some(Language::Auto));
        // 自動 56 pt + 8 pt gap, then 繁體中文 84 pt.
        assert_eq!(language_at(90.0, y), Some(Language::TraditionalChinese));
        assert_eq!(language_at(CHIP_X0 + 60.0, y), None); // gap
        let (last_x, last_w) = *chip_rects().last().unwrap();
        assert_eq!(
            language_at(last_x + last_w - 1.0, y),
            Some(Language::SimplifiedChinese)
        );
        assert_eq!(language_at(CHIP_X0 + 1.0, ROW_Y - 1.0), None);
    }

    #[test]
    fn copy_button_does_not_overlap_language_row() {
        let (last_x, last_w) = *chip_rects().last().unwrap();
        assert!(last_x + last_w < COPY_X);
        assert!(is_copy_button(COPY_X + 1.0, ROW_Y + 1.0));
        assert!(!is_copy_button(COPY_X + 1.0, ROW_Y + ROW_H + 1.0));
        assert!(!is_close_button(COPY_X + COPY_W / 2.0, ROW_Y + ROW_H / 2.0));
    }

    #[test]
    fn translate_heading_shows_resolved_auto_target() {
        let state = HudState::TranslateResult {
            source: "你好".into(),
            instruction: None,
            target: Language::Auto,
            translation: String::new(),
            ready: false,
            copied: false,
        };
        let text = panel_text(&state).unwrap();
        assert_eq!(text.heading, "譯文 · 自動（英文）");
        assert_eq!(text.question, "翻譯選取文字");
        assert!(!text.markdown);
    }
}
