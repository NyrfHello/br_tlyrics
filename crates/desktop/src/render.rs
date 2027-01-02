use std::ffi::CString;
use std::path::PathBuf;
use std::sync::Once;

use cairo::{Context, Format, ImageSurface, LineJoin, Operator};
use pango::{Alignment, EllipsizeMode, FontDescription, WrapMode};

use crate::constants::{BG_COLORS, BgColor, IdleMode, Rgba, StyleMode, TARGET_LANGS, TextMode};

const LYRIC_FONT_FAMILY: &str = "Liberation Sans Narrow, Arial Narrow, Nimbus Sans Narrow, Open Sans Condensed, DejaVu Sans Condensed, Noto Sans CJK KR, Noto Sans CJK JP, Noto Sans CJK SC, Noto Sans CJK TC, Sans";
const MONO_FONT_FAMILY: &str = "Liberation Mono, DejaVu Sans Mono, monospace";

#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcConfigAppFontAddFile(
        config: *mut std::ffi::c_void,
        file: *const std::ffi::c_char,
    ) -> std::ffi::c_int;
}

static FONT_INIT: Once = Once::new();

pub fn register_bundled_font() {
    FONT_INIT.call_once(|| {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            candidates.push(dir.join("LiberationSansNarrow-Regular.ttf"));
            candidates.push(dir.join("../share/brtlyrics/LiberationSansNarrow-Regular.ttf"));
        }
        candidates.push(PathBuf::from("/usr/share/brtlyrics/LiberationSansNarrow-Regular.ttf"));
        candidates.push(PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../public/fonts/LiberationSansNarrow-Regular.ttf"
        )));

        for path in candidates {
            if path.is_file()
                && let Ok(c_path) = CString::new(path.to_string_lossy().as_bytes())
            {
                // SAFETY: NULL config targets the current default Fontconfig configuration,
                // and c_path is a valid NUL-terminated path pointing to an existing font file.
                let ok = unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), c_path.as_ptr()) };
                if ok != 0 {
                    break;
                }
            }
        }
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UiAction {
    ColorNext,
    StyleToggle,
    OffsetReset,
    ModeCycle,
    IdleCycle,
    Prev,
    PlayPause,
    Next,
    LangOpen,
    LangClose,
    LangSelect(usize),
    KeysToggle,
    KeysClose,
    FullscreenToggle,
    OverlayBackdrop,
}

#[derive(Clone, Copy)]
pub struct HitRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub action: UiAction,
}

impl HitRect {
    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

pub struct RenderState<'a> {
    pub logical_w: f64,
    pub logical_h: f64,
    pub scale: f64,
    pub bg_index: usize,
    pub auto_bw: bool,
    pub style: StyleMode,
    pub idle_mode: IdleMode,
    pub text_mode: TextMode,
    pub target_lang: &'a str,
    pub is_demo: bool,
    pub playing: bool,
    pub is_fullscreen: bool,
    pub source_label: &'a str,
    pub track_label: &'a str,
    pub lyric_text: &'a str,
    pub lyric_single: bool,
    pub offset_ms: i64,
    pub quota_warn: bool,
    pub transitioning: bool,
    pub progress: Option<f64>,
    pub hud_alpha: f64,
    pub toast_text: Option<&'a str>,
    pub toast_alpha: f64,
    pub lang_open: bool,
    pub lang_query: &'a str,
    pub lang_filtered: &'a [usize],
    pub lang_active: usize,
    pub lang_scroll: usize,
    pub keys_open: bool,
    pub hover: Option<(f64, f64)>,
}

pub struct Renderer {
    main_surface: Option<ImageSurface>,
    main_size: (i32, i32),
    stage_surface: Option<ImageSurface>,
    stage_size: (i32, i32),
    blur_scratch: Vec<u8>,
    last_stage_key: String,
    pub hits: Vec<HitRect>,
    pub lang_visible_rows: usize,
}

impl Renderer {
    pub fn new() -> Self {
        register_bundled_font();
        Self {
            main_surface: None,
            main_size: (0, 0),
            stage_surface: None,
            stage_size: (0, 0),
            blur_scratch: Vec::new(),
            last_stage_key: String::new(),
            hits: Vec::with_capacity(24),
            lang_visible_rows: 10,
        }
    }

    pub fn hit_test(&self, x: f64, y: f64) -> Option<UiAction> {
        self.hits
            .iter()
            .rev()
            .find(|r| r.contains(x, y))
            .map(|r| r.action)
    }

    fn ensure_main_surface(&mut self, phys_w: i32, phys_h: i32) -> &ImageSurface {
        if self.main_size != (phys_w, phys_h) || self.main_surface.is_none() {
            let s = ImageSurface::create(Format::ARgb32, phys_w, phys_h)
                .expect("failed to create main cairo surface");
            self.main_surface = Some(s);
            self.main_size = (phys_w, phys_h);
        }
        self.main_surface.as_ref().unwrap()
    }

    fn ensure_stage_surface(&mut self, phys_w: i32, phys_h: i32) -> &ImageSurface {
        if self.stage_size != (phys_w, phys_h) || self.stage_surface.is_none() {
            let s = ImageSurface::create(Format::ARgb32, phys_w, phys_h)
                .expect("failed to create stage cairo surface");
            self.stage_surface = Some(s);
            self.stage_size = (phys_w, phys_h);
            self.last_stage_key.clear();
        }
        self.stage_surface.as_ref().unwrap()
    }

    pub fn render(&mut self, state: &RenderState<'_>, phys_w: i32, phys_h: i32, out_buf: &mut [u32]) {
        self.hits.clear();

        let theme = &BG_COLORS[state.bg_index];
        let w = state.logical_w;
        let h = state.logical_h;
        let scale = state.scale.max(0.5);

        // 1. Render blurred lyric stage into cached tight offscreen surface only when text/size/theme/style changes.
        let main_pad_top = 48.0;
        let main_pad_bottom = 56.0;
        let box_size = (w * 0.86).min(h * 0.70).clamp(80.0, 660.0);
        let box_pad = 20.0;
        let inner_w = (box_size - box_pad * 2.0).max(40.0);
        let inner_h = (box_size - box_pad * 2.0).max(40.0);
        let box_x = (w - box_size) * 0.5;
        let avail_h = (h - main_pad_top - main_pad_bottom).max(box_size);
        let box_y = main_pad_top + (avail_h - box_size) * 0.5;
        let bleed = if state.style == StyleMode::Outline { 16.0 } else { 8.0 };
        let stage_log_w = inner_w + bleed * 2.0;
        let stage_log_h = inner_h + bleed * 2.0;
        let stage_px_w = (stage_log_w * scale).ceil().max(4.0) as i32;
        let stage_px_h = (stage_log_h * scale).ceil().max(4.0) as i32;

        let display_text = state.lyric_text.trim().to_lowercase();
        let stage_key = format!(
            "{}|{}|{}|{}|{}|{}|{:.2}|{}",
            display_text,
            state.lyric_single,
            state.bg_index,
            state.style.label(),
            stage_px_w,
            stage_px_h,
            scale,
            if state.style == StyleMode::Outline { 1 } else { 0 }
        );

        let _ = self.ensure_stage_surface(stage_px_w, stage_px_h);
        if stage_key != self.last_stage_key {
            self.last_stage_key = stage_key;
            // Take ownership so Cairo refcount stays 1 when calling ImageSurface::data().
            let mut surface = self.stage_surface.take().unwrap();
            let cr = Context::new(&surface).expect("cairo context");
            cr.save().unwrap();
            cr.set_operator(Operator::Clear);
            cr.paint().unwrap();
            cr.restore().unwrap();

            if !display_text.is_empty() {
                cr.scale(scale, scale);
                let layout = pangocairo::functions::create_layout(&cr);
                layout.set_wrap(WrapMode::Word);
                layout.set_spacing(0);
                layout.set_alignment(if state.lyric_single {
                    Alignment::Center
                } else {
                    Alignment::Left
                });
                let layout_bleed = if state.style == StyleMode::Outline { 6.0 } else { 2.0 };
                let fit_w = (inner_w - layout_bleed * 2.0).max(16.0);
                let fit_h = (inner_h - layout_bleed * 2.0).max(16.0);
                let best_px = find_best_font_size(&layout, &display_text, fit_w, fit_h);

                let mut fd = FontDescription::from_string(LYRIC_FONT_FAMILY);
                fd.set_absolute_size(best_px * pango::SCALE as f64);
                layout.set_font_description(Some(&fd));
                layout.set_width((fit_w * pango::SCALE as f64) as i32);
                layout.set_text(&display_text);

                let (_ink, log) = layout.pixel_extents();
                let draw_x = bleed + layout_bleed;
                let draw_y = bleed + layout_bleed + ((fit_h - log.height() as f64) * 0.5).max(0.0);
                cr.move_to(draw_x, draw_y);

                if state.style == StyleMode::Outline {
                    pangocairo::functions::layout_path(&cr, &layout);
                    set_color(&cr, theme.outline);
                    cr.set_line_width((best_px * 0.24).max(1.5));
                    cr.set_line_join(LineJoin::Round);
                    cr.stroke_preserve().unwrap();
                    set_color(&cr, theme.ink);
                    cr.fill().unwrap();
                } else {
                    set_color(&cr, theme.ink);
                    pangocairo::functions::show_layout(&cr, &layout);
                }
                drop(cr);
                surface.flush();

                let radius = ((if state.style == StyleMode::Outline { 0.95 } else { 1.3 }) * scale)
                    .round()
                    .max(0.0) as usize;
                if radius > 0 {
                    let stride = surface.stride() as usize;
                    let mut data = surface.data().expect("surface data");
                    box_blur_argb(&mut data, stage_px_w as usize, stage_px_h as usize, stride, radius, &mut self.blur_scratch);
                }
            } else {
                drop(cr);
                surface.flush();
            }
            self.stage_surface = Some(surface);
        }

        // 2. Paint main scene (take ownership so refcount stays 1 for ImageSurface::data()).
        let _ = self.ensure_main_surface(phys_w, phys_h);
        let mut main_surface = self.main_surface.take().unwrap();
        let cr = Context::new(&main_surface).expect("main cairo context");
        cr.save().unwrap();
        set_color(&cr, theme.bg);
        cr.paint().unwrap();
        cr.scale(scale, scale);

        if let Some(ref stage) = self.stage_surface
            && !display_text.is_empty()
        {
            cr.save().unwrap();
            let ox = box_x + box_pad - bleed;
            let oy = box_y + box_pad - bleed;
            cr.scale(1.0 / scale, 1.0 / scale);
            cr.set_source_surface(stage, ox * scale, oy * scale).unwrap();
            cr.paint().unwrap();
            cr.restore().unwrap();
        }

        // 3. Draw HUD (top track pill, bottom status & action docks, 2px progress bar).
        if state.hud_alpha > 0.01 {
            let interactive = state.hud_alpha > 0.3 && !state.lang_open && !state.keys_open;
            self.draw_hud(&cr, state, theme, interactive);
        }

        // 4. Draw transient toast centered above bottom dock.
        if let Some(msg) = state.toast_text
            && state.toast_alpha > 0.01
        {
            self.draw_toast(&cr, w, h, msg, theme, state.toast_alpha);
        }

        // 5. Draw modal overlays (language picker / shortcuts).
        if state.lang_open {
            self.draw_lang_overlay(&cr, state, theme);
        } else if state.keys_open {
            self.draw_keys_overlay(&cr, state, theme);
        }

        cr.restore().unwrap();
        drop(cr);
        main_surface.flush();

        // 6. Copy Cairo ARgb32 pixels directly into softbuffer (both 0xAARRGGBB on little-endian Linux).
        let stride = main_surface.stride() as usize;
        {
            let data = main_surface.data().expect("main surface data");
            let pw = phys_w as usize;
            let ph = phys_h as usize;
            for row in 0..ph {
                let src_row = &data[row * stride..row * stride + pw * 4];
                let dst_row = &mut out_buf[row * pw..(row + 1) * pw];
                for (dst, px) in dst_row.iter_mut().zip(src_row.as_chunks::<4>().0) {
                    *dst = u32::from_ne_bytes([px[0], px[1], px[2], 0]);
                }
            }
        }
        self.main_surface = Some(main_surface);
    }

    fn draw_hud(&mut self, cr: &Context, state: &RenderState<'_>, theme: &BgColor, interactive: bool) {
        let w = state.logical_w;
        let h = state.logical_h;
        let a = state.hud_alpha;
        let slide = (1.0 - a) * 4.0;
        let margin_x = if w <= 480.0 { 12.0 } else { 18.0 };
        let margin_y = if w <= 480.0 { 12.0 } else { 16.0 };

        let border = theme.hud_ink.with_alpha(0.16 * a);
        let pill_bg = theme.hud_bg.with_alpha(a);
        let ink = theme.hud_ink.with_alpha(a);
        let hover_bg = theme.hud_ink.with_alpha(0.12 * a);

        // Top-left track pill.
        if !state.track_label.is_empty() {
            let max_tw = (w * 0.78).min(460.0);
            let layout = mono_layout(cr, 11.5, false);
            layout.set_text(state.track_label);
            layout.set_ellipsize(EllipsizeMode::End);
            layout.set_width(((max_tw - 22.0).max(40.0) * pango::SCALE as f64) as i32);
            let (_, log) = layout.pixel_extents();
            let pw = (log.width() as f64 + 22.0).min(max_tw);
            let ph = 26.0;
            let px = margin_x;
            let py = margin_y - slide;
            rounded_rect(cr, px, py, pw, ph, ph * 0.5);
            set_color(cr, pill_bg);
            cr.fill_preserve().unwrap();
            set_color(cr, border);
            cr.set_line_width(1.0);
            cr.stroke().unwrap();
            set_color(cr, ink);
            cr.move_to(px + 11.0, py + (ph - log.height() as f64) * 0.5);
            pangocairo::functions::show_layout(cr, &layout);
        }

        // Bottom dock geometry.
        let compact = w <= 720.0;
        let narrow = w <= 480.0;
        let dock_h = 34.0;
        let chip_h = 26.0;
        let dock_y = h - margin_y - dock_h + slide;

        // Right action dock (measure lang_btn_w first and include all inter-button gaps).
        let show_transport_ends = !narrow;
        let lang_code = state.target_lang.to_lowercase();
        let lang_btn_w = (measure_mono(cr, 11.5, true, &lang_code) + 16.0).max(30.0);
        let right_w = if show_transport_ends {
            // pad(4) + prev(26)+gap(2) + play(26)+gap(2) + next(26)+gap(2) + sep(7) + lang+gap(2) + ?(26)+gap(2) + full(26) + pad(4)
            4.0 + 28.0 + 28.0 + 28.0 + 7.0 + lang_btn_w + 2.0 + 28.0 + 26.0 + 4.0
        } else {
            // pad(4) + play(26)+gap(2) + sep(7) + lang+gap(2) + ?(26)+gap(2) + full(26) + pad(4)
            4.0 + 28.0 + 7.0 + lang_btn_w + 2.0 + 28.0 + 26.0 + 4.0
        };
        let right_x = w - margin_x - right_w;
        rounded_rect(cr, right_x, dock_y, right_w, dock_h, dock_h * 0.5);
        set_color(cr, pill_bg);
        cr.fill_preserve().unwrap();
        set_color(cr, border);
        cr.set_line_width(1.0);
        cr.stroke().unwrap();

        let mut cx = right_x + 4.0;
        let cy = dock_y + 4.0;
        if show_transport_ends {
            self.draw_icon_btn(cr, cx, cy, 26.0, state.hover, hover_bg, ink, UiAction::Prev, interactive, draw_prev_icon);
            cx += 28.0;
        }
        let play_icon = if state.playing { draw_pause_icon } else { draw_play_icon };
        self.draw_icon_btn(cr, cx, cy, 26.0, state.hover, hover_bg, ink, UiAction::PlayPause, interactive, play_icon);
        cx += 28.0;
        if show_transport_ends {
            self.draw_icon_btn(cr, cx, cy, 26.0, state.hover, hover_bg, ink, UiAction::Next, interactive, draw_next_icon);
            cx += 28.0;
        }
        // Separator.
        set_color(cr, theme.hud_ink.with_alpha(0.18 * a));
        cr.rectangle(cx + 2.0, dock_y + 10.0, 1.0, 14.0);
        cr.fill().unwrap();
        cx += 7.0;

        self.draw_text_chip(cr, cx, cy, lang_btn_w, chip_h, &lang_code, true, false, state.hover, hover_bg, ink, UiAction::LangOpen, interactive, None);
        cx += lang_btn_w + 2.0;
        self.draw_text_chip(cr, cx, cy, 26.0, chip_h, "?", true, false, state.hover, hover_bg, ink, UiAction::KeysToggle, interactive, None);
        cx += 28.0;
        let full_icon = if state.is_fullscreen { draw_compress_icon } else { draw_expand_icon };
        self.draw_icon_btn(cr, cx, cy, 26.0, state.hover, hover_bg, ink, UiAction::FullscreenToggle, interactive, full_icon);

        // Left status dock.
        let max_left_w = (right_x - margin_x - 8.0).max(80.0);
        let color_text = if state.auto_bw {
            format!("{} · auto", theme.name)
        } else {
            format!("{} {}/{}", theme.name, state.bg_index + 1, BG_COLORS.len())
        };
        let color_w = if narrow {
            26.0
        } else {
            9.0 + 6.0 + measure_mono(cr, 11.5, false, &color_text) + 18.0
        };
        let style_w = if compact {
            0.0
        } else {
            measure_mono(cr, 11.5, false, state.style.label()) + 18.0
        };
        let mode_label = if state.is_demo {
            String::new()
        } else if state.transitioning {
            match state.text_mode {
                TextMode::Translation => format!("{}...", state.target_lang.to_lowercase()),
                TextMode::Romaji => "romaji...".to_string(),
                TextMode::Normal => "normal...".to_string(),
            }
        } else if state.text_mode == TextMode::Translation {
            if state.quota_warn {
                format!("{} !", state.target_lang.to_lowercase())
            } else {
                state.target_lang.to_lowercase()
            }
        } else if state.text_mode == TextMode::Romaji {
            if state.quota_warn {
                "romaji !".to_string()
            } else {
                "romaji".to_string()
            }
        } else {
            "normal".to_string()
        };
        let offset_label = if !state.is_demo && state.offset_ms != 0 {
            let sign = if state.offset_ms > 0 { "+" } else { "" };
            format!("{sign}{}ms", state.offset_ms)
        } else {
            String::new()
        };
        let offset_w = if offset_label.is_empty() {
            0.0
        } else {
            measure_mono(cr, 11.5, false, &offset_label) + 18.0
        };
        let mode_w = if state.is_demo {
            0.0
        } else {
            measure_mono(cr, 11.5, false, &mode_label) + 18.0
        };
        let idle_w = if state.is_demo || compact {
            0.0
        } else {
            measure_mono(cr, 11.5, false, state.idle_mode.label()) + 18.0
        };
        let raw_src_w = measure_mono(cr, 11.5, false, state.source_label) + 14.0;
        let fixed_w = 8.0 + color_w + style_w + 7.0 + offset_w + mode_w + idle_w + 8.0;
        let src_w = raw_src_w.min((max_left_w - fixed_w).max(0.0));
        let left_w = (fixed_w + src_w).min(max_left_w);

        rounded_rect(cr, margin_x, dock_y, left_w, dock_h, dock_h * 0.5);
        set_color(cr, pill_bg);
        cr.fill_preserve().unwrap();
        set_color(cr, border);
        cr.set_line_width(1.0);
        cr.stroke().unwrap();

        let mut lx = margin_x + 4.0;
        // Color chip with swatch.
        let is_color_hover = interactive
            && state.hover.is_some_and(|(hx, hy)| hx >= lx && hx <= lx + color_w && hy >= cy && hy <= cy + chip_h);
        if is_color_hover {
            rounded_rect(cr, lx, cy, color_w, chip_h, chip_h * 0.5);
            set_color(cr, hover_bg);
            cr.fill().unwrap();
        }
        let swatch_x = if narrow { lx + color_w * 0.5 } else { lx + 13.5 };
        let swatch_y = cy + chip_h * 0.5;
        cr.arc(swatch_x, swatch_y, 4.5, 0.0, std::f64::consts::TAU);
        set_color(cr, theme.bg.with_alpha(a));
        cr.fill_preserve().unwrap();
        set_color(cr, ink);
        cr.set_line_width(1.5);
        cr.stroke().unwrap();
        if !narrow {
            draw_mono_text(cr, lx + 24.0, cy, chip_h, 11.5, false, &color_text, ink);
        }
        if interactive {
            self.hits.push(HitRect { x: lx, y: cy, w: color_w, h: chip_h, action: UiAction::ColorNext });
        }
        lx += color_w + 2.0;

        if !compact {
            self.draw_text_chip(cr, lx, cy, style_w, chip_h, state.style.label(), false, false, state.hover, hover_bg, ink, UiAction::StyleToggle, interactive, None);
            lx += style_w + 2.0;
        }
        // Separator.
        set_color(cr, theme.hud_ink.with_alpha(0.18 * a));
        cr.rectangle(lx + 1.0, dock_y + 10.0, 1.0, 14.0);
        cr.fill().unwrap();
        lx += 5.0;

        if src_w > 18.0 {
            let layout = mono_layout(cr, 11.5, false);
            layout.set_text(state.source_label);
            layout.set_ellipsize(EllipsizeMode::End);
            layout.set_width(((src_w - 14.0).max(8.0) * pango::SCALE as f64) as i32);
            let (_, log) = layout.pixel_extents();
            set_color(cr, theme.hud_ink.with_alpha(0.78 * a));
            cr.move_to(lx + 7.0, cy + (chip_h - log.height() as f64) * 0.5);
            pangocairo::functions::show_layout(cr, &layout);
            lx += src_w + 2.0;
        }

        if !offset_label.is_empty() && lx + offset_w <= margin_x + left_w - 4.0 {
            let accent = Some(theme.hud_ink.with_alpha(0.11 * a));
            self.draw_text_chip(cr, lx, cy, offset_w, chip_h, &offset_label, false, false, state.hover, hover_bg, ink, UiAction::OffsetReset, interactive, accent);
            lx += offset_w + 2.0;
        }
        if !state.is_demo && lx + mode_w <= margin_x + left_w - 2.0 {
            self.draw_text_chip(cr, lx, cy, mode_w, chip_h, &mode_label, false, state.quota_warn, state.hover, hover_bg, ink, UiAction::ModeCycle, interactive, None);
            lx += mode_w + 2.0;
        }
        if !state.is_demo && !compact && lx + idle_w <= margin_x + left_w - 2.0 {
            self.draw_text_chip(cr, lx, cy, idle_w, chip_h, state.idle_mode.label(), false, false, state.hover, hover_bg, ink, UiAction::IdleCycle, interactive, None);
        }

        // Bottom 2px progress hairline.
        if let Some(ratio) = state.progress {
            set_color(cr, theme.hud_ink.with_alpha(0.12 * a));
            cr.rectangle(0.0, h - 2.0, w, 2.0);
            cr.fill().unwrap();
            set_color(cr, theme.hud_ink.with_alpha(0.55 * a));
            cr.rectangle(0.0, h - 2.0, w * ratio.clamp(0.0, 1.0), 2.0);
            cr.fill().unwrap();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_chip(
        &mut self,
        cr: &Context,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        label: &str,
        bold: bool,
        warn: bool,
        hover: Option<(f64, f64)>,
        hover_bg: Rgba,
        ink: Rgba,
        action: UiAction,
        interactive: bool,
        base_bg: Option<Rgba>,
    ) {
        let is_hover = interactive && hover.is_some_and(|(hx, hy)| hx >= x && hx <= x + w && hy >= y && hy <= y + h);
        if is_hover {
            rounded_rect(cr, x, y, w, h, h * 0.5);
            set_color(cr, hover_bg);
            cr.fill().unwrap();
        } else if let Some(bg) = base_bg {
            rounded_rect(cr, x, y, w, h, h * 0.5);
            set_color(cr, bg);
            cr.fill().unwrap();
        }
        let layout = mono_layout(cr, 11.5, bold);
        layout.set_text(label);
        let (_, log) = layout.pixel_extents();
        let tx = x + (w - log.width() as f64) * 0.5;
        set_color(cr, ink);
        cr.move_to(tx, y + (h - log.height() as f64) * 0.5);
        pangocairo::functions::show_layout(cr, &layout);
        if warn {
            cr.arc(x + w - 5.0, y + 6.0, 2.2, 0.0, std::f64::consts::TAU);
            cr.fill().unwrap();
        }
        if interactive {
            self.hits.push(HitRect { x, y, w, h, action });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_icon_btn(
        &mut self,
        cr: &Context,
        x: f64,
        y: f64,
        size: f64,
        hover: Option<(f64, f64)>,
        hover_bg: Rgba,
        ink: Rgba,
        action: UiAction,
        interactive: bool,
        draw_fn: fn(&Context, f64, f64),
    ) {
        let is_hover = interactive && hover.is_some_and(|(hx, hy)| hx >= x && hx <= x + size && hy >= y && hy <= y + size);
        if is_hover {
            rounded_rect(cr, x, y, size, size, size * 0.5);
            set_color(cr, hover_bg);
            cr.fill().unwrap();
        }
        set_color(cr, ink);
        draw_fn(cr, x + (size - 14.0) * 0.5, y + (size - 14.0) * 0.5);
        if interactive {
            self.hits.push(HitRect { x, y, w: size, h: size, action });
        }
    }

    fn draw_toast(&self, cr: &Context, w: f64, h: f64, msg: &str, theme: &BgColor, alpha: f64) {
        let tw = measure_mono(cr, 11.5, false, msg) + 26.0;
        let th = 28.0;
        let tx = (w - tw) * 0.5;
        let ty = h - 64.0 - th + (1.0 - alpha) * 6.0;
        rounded_rect(cr, tx, ty, tw, th, th * 0.5);
        set_color(cr, theme.hud_bg.with_alpha(alpha));
        cr.fill_preserve().unwrap();
        set_color(cr, theme.hud_ink.with_alpha(0.18 * alpha));
        cr.set_line_width(1.0);
        cr.stroke().unwrap();
        draw_mono_text(cr, tx + 13.0, ty, th, 11.5, false, msg, theme.hud_ink.with_alpha(alpha));
    }

    fn draw_lang_overlay(&mut self, cr: &Context, state: &RenderState<'_>, theme: &BgColor) {
        let w = state.logical_w;
        let h = state.logical_h;
        set_color(cr, Rgba::from_rgba(0, 0, 0, 0.28));
        cr.rectangle(0.0, 0.0, w, h);
        cr.fill().unwrap();
        self.hits.push(HitRect { x: 0.0, y: 0.0, w, h, action: UiAction::OverlayBackdrop });

        let pw = (w * 0.92).clamp(260.0, 370.0);
        let ph = (h * 0.80).clamp(220.0, 500.0);
        let px = (w - pw) * 0.5;
        let py = (h - ph) * 0.5;

        rounded_rect(cr, px, py, pw, ph, 16.0);
        set_color(cr, theme.bg);
        cr.fill_preserve().unwrap();
        set_color(cr, theme.hud_ink.with_alpha(0.28));
        cr.set_line_width(1.0);
        cr.stroke().unwrap();
        // Block clicks inside panel from hitting backdrop.
        self.hits.push(HitRect { x: px, y: py, w: pw, h: ph, action: UiAction::LangOpen });

        let count_str = if state.lang_query.trim().is_empty() {
            format!("translation language {}", TARGET_LANGS.len())
        } else {
            format!(
                "translation language {}/{}",
                state.lang_filtered.len(),
                TARGET_LANGS.len()
            )
        };
        draw_mono_text(cr, px + 16.0, py + 12.0, 22.0, 12.0, true, &count_str, theme.hud_ink);
        self.draw_kbd_btn(cr, px + pw - 46.0, py + 12.0, 30.0, 20.0, "esc", theme, state.hover, UiAction::LangClose);

        // Search input box.
        let sx = px + 16.0;
        let sy = py + 44.0;
        let sw = pw - 32.0;
        let sh = 34.0;
        rounded_rect(cr, sx, sy, sw, sh, 10.0);
        set_color(cr, theme.hud_bg);
        cr.fill_preserve().unwrap();
        set_color(cr, theme.hud_ink);
        cr.set_line_width(1.0);
        cr.stroke().unwrap();

        let (search_text, search_color) = if state.lang_query.is_empty() {
            ("search language or code...", theme.hud_ink.with_alpha(0.55))
        } else {
            (state.lang_query, theme.ink)
        };
        draw_mono_text(cr, sx + 11.0, sy, sh, 12.5, false, search_text, search_color);

        // Filtered rows.
        let list_x = px + 16.0;
        let list_y = sy + sh + 12.0;
        let list_w = pw - 32.0;
        let list_h = (py + ph - 16.0 - list_y).max(32.0);
        let row_h = 28.0;
        let visible_rows = (list_h / row_h).floor().max(1.0) as usize;
        self.lang_visible_rows = visible_rows;

        if state.lang_filtered.is_empty() {
            draw_mono_text(cr, list_x + 10.0, list_y + 12.0, row_h, 12.0, false, "no matching language", theme.hud_ink.with_alpha(0.7));
            return;
        }

        let start = state.lang_scroll.min(state.lang_filtered.len().saturating_sub(visible_rows));
        for (slot, &idx) in state.lang_filtered.iter().skip(start).take(visible_rows).enumerate() {
            let ry = list_y + slot as f64 * row_h;
            let (code, name) = TARGET_LANGS[idx];
            let is_active = start + slot == state.lang_active;
            let is_selected = code == state.target_lang;
            let is_hover = state.hover.is_some_and(|(hx, hy)| hx >= list_x && hx <= list_x + list_w && hy >= ry && hy <= ry + row_h);
            if is_active || is_hover {
                rounded_rect(cr, list_x, ry, list_w, row_h - 2.0, 8.0);
                set_color(cr, theme.hud_bg);
                cr.fill().unwrap();
            }
            let name_lc = name.to_lowercase();
            let code_lc = code.to_lowercase();
            draw_mono_text(cr, list_x + 10.0, ry, row_h - 2.0, 12.0, is_selected, &name_lc, theme.ink);
            let cw = measure_mono(cr, 11.5, false, &code_lc);
            draw_mono_text(cr, list_x + list_w - 10.0 - cw, ry, row_h - 2.0, 11.5, false, &code_lc, theme.hud_ink.with_alpha(0.7));
            self.hits.push(HitRect { x: list_x, y: ry, w: list_w, h: row_h, action: UiAction::LangSelect(idx) });
        }
    }

    fn draw_keys_overlay(&mut self, cr: &Context, state: &RenderState<'_>, theme: &BgColor) {
        let w = state.logical_w;
        let h = state.logical_h;
        set_color(cr, Rgba::from_rgba(0, 0, 0, 0.28));
        cr.rectangle(0.0, 0.0, w, h);
        cr.fill().unwrap();
        self.hits.push(HitRect { x: 0.0, y: 0.0, w, h, action: UiAction::OverlayBackdrop });

        let groups: [(&str, &[(&str, &str)]); 3] = [
            (
                "PLAYBACK",
                &[
                    ("space", "play / pause"),
                    ("← →", "seek ±5s"),
                    ("n / p", "next / prev"),
                    ("⇧← ⇧→", "prev / next"),
                    ("[ ]", "sync ±100ms"),
                    ("⇧[ ⇧]", "sync ±25ms"),
                    ("\\", "reset sync"),
                ],
            ),
            (
                "LYRICS",
                &[
                    ("l", "normal / romaji / tl"),
                    ("g", "target language"),
                    ("t", "idle title / ... / ♫"),
                    ("d", "demo mode"),
                    ("r", "replay (demo)"),
                ],
            ),
            (
                "VIEW",
                &[
                    ("z / ⇧z", "background color"),
                    ("b / bksp", "auto b/w swap"),
                    ("s", "brat / outline"),
                    ("f", "fullscreen"),
                    ("h", "hide / show hud"),
                    ("? / /", "shortcuts"),
                ],
            ),
        ];

        let cols = if w >= 580.0 { 3 } else { 1 };
        let pw = if cols == 3 { 620.0f64.min(w * 0.94) } else { 320.0f64.min(w * 0.92) };
        let row_h = if cols == 3 { 22.0 } else { 18.0 };
        let max_rows = if cols == 3 { 7 } else { 18 };
        let ph = (58.0 + max_rows as f64 * row_h + if cols == 3 { 36.0 } else { 76.0 }).min(h * 0.88);
        let px = (w - pw) * 0.5;
        let py = (h - ph) * 0.5;

        rounded_rect(cr, px, py, pw, ph, 16.0);
        set_color(cr, theme.bg);
        cr.fill_preserve().unwrap();
        set_color(cr, theme.hud_ink.with_alpha(0.28));
        cr.set_line_width(1.0);
        cr.stroke().unwrap();
        self.hits.push(HitRect { x: px, y: py, w: pw, h: ph, action: UiAction::KeysToggle });

        draw_mono_text(cr, px + 16.0, py + 12.0, 22.0, 12.0, true, "keyboard shortcuts", theme.hud_ink);
        self.draw_kbd_btn(cr, px + pw - 46.0, py + 12.0, 30.0, 20.0, "esc", theme, state.hover, UiAction::KeysClose);

        cr.save().unwrap();
        cr.rectangle(px + 12.0, py + 40.0, pw - 24.0, ph - 52.0);
        cr.clip();

        if cols == 3 {
            let col_gap = 18.0;
            let col_w = (pw - 32.0 - col_gap * 2.0) / 3.0;
            for (gi, (title, rows)) in groups.iter().enumerate() {
                let gx = px + 16.0 + gi as f64 * (col_w + col_gap);
                let mut gy = py + 48.0;
                draw_mono_text(cr, gx, gy, 18.0, 10.5, false, title, theme.hud_ink.with_alpha(0.55));
                gy += 20.0;
                set_color(cr, theme.hud_ink.with_alpha(0.14));
                cr.rectangle(gx, gy - 2.0, col_w, 1.0);
                cr.fill().unwrap();
                gy += 6.0;
                for (k, desc) in *rows {
                    draw_kbd_pill(cr, gx, gy + 2.0, k, theme);
                    let dw = measure_mono(cr, 10.5, false, desc);
                    draw_mono_text(cr, gx + col_w - dw, gy, row_h, 10.5, false, desc, theme.hud_ink.with_alpha(0.85));
                    gy += row_h;
                }
            }
        } else {
            let col_w = pw - 32.0;
            let gx = px + 16.0;
            let mut gy = py + 42.0;
            for (title, rows) in groups {
                if gy > py + ph - 20.0 {
                    break;
                }
                draw_mono_text(cr, gx, gy, 15.0, 10.0, false, title, theme.hud_ink.with_alpha(0.55));
                gy += 16.0;
                for (k, desc) in rows {
                    if gy > py + ph - 16.0 {
                        break;
                    }
                    draw_kbd_pill(cr, gx, gy + 1.0, k, theme);
                    let dw = measure_mono(cr, 10.0, false, desc);
                    draw_mono_text(cr, gx + col_w - dw, gy, row_h, 10.0, false, desc, theme.hud_ink.with_alpha(0.85));
                    gy += row_h;
                }
                gy += 6.0;
            }
        }
        cr.restore().unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_kbd_btn(
        &mut self,
        cr: &Context,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        label: &str,
        theme: &BgColor,
        hover: Option<(f64, f64)>,
        action: UiAction,
    ) {
        let is_hover = hover.is_some_and(|(hx, hy)| hx >= x && hx <= x + w && hy >= y && hy <= y + h);
        rounded_rect(cr, x, y, w, h, 4.0);
        set_color(cr, theme.hud_ink.with_alpha(if is_hover { 0.16 } else { 0.07 }));
        cr.fill_preserve().unwrap();
        set_color(cr, theme.hud_ink.with_alpha(0.45));
        cr.set_line_width(1.0);
        cr.stroke().unwrap();
        let lw = measure_mono(cr, 10.5, false, label);
        draw_mono_text(cr, x + (w - lw) * 0.5, y, h, 10.5, false, label, theme.hud_ink);
        self.hits.push(HitRect { x, y, w, h, action });
    }
}

fn find_best_font_size(layout: &pango::Layout, text: &str, max_w: f64, max_h: f64) -> f64 {
    let min_px = 10i32;
    let max_px = (max_w * 0.36).floor().max(min_px as f64) as i32;
    let mut lo = min_px;
    let mut hi = max_px;
    let mut best = min_px;

    let mut fd = FontDescription::from_string(LYRIC_FONT_FAMILY);
    let non_cjk_tokens: Vec<&str> = text
        .split_whitespace()
        .filter(|t| !has_cjk_char(t))
        .collect();

    while lo <= hi {
        let mid = (lo + hi) / 2;
        fd.set_absolute_size(mid as f64 * pango::SCALE as f64);
        layout.set_font_description(Some(&fd));

        // Ensure no single non-CJK word exceeds max_w (prevents mid-word breaking).
        layout.set_width(-1);
        let mut word_fits = true;
        for tok in &non_cjk_tokens {
            layout.set_text(tok);
            let (_, log) = layout.pixel_extents();
            if log.width() as f64 > max_w {
                word_fits = false;
                break;
            }
        }

        if word_fits {
            layout.set_width((max_w * pango::SCALE as f64) as i32);
            layout.set_text(text);
            let (_, log) = layout.pixel_extents();
            if log.width() as f64 <= max_w && log.height() as f64 <= max_h {
                best = mid;
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        } else {
            hi = mid - 1;
        }
    }
    best as f64
}

fn has_cjk_char(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c as u32,
            0x3005 | 0x3040..=0x30ff | 0x3400..=0x9fff | 0xff65..=0xff9f
        )
    })
}

fn set_color(cr: &Context, c: Rgba) {
    cr.set_source_rgba(c.r, c.g, c.b, c.a);
}

fn mono_layout(cr: &Context, size_px: f64, bold: bool) -> pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    let mut fd = FontDescription::from_string(MONO_FONT_FAMILY);
    fd.set_absolute_size(size_px * pango::SCALE as f64);
    if bold {
        fd.set_weight(pango::Weight::Bold);
    }
    layout.set_font_description(Some(&fd));
    layout
}

fn measure_mono(cr: &Context, size_px: f64, bold: bool, text: &str) -> f64 {
    let layout = mono_layout(cr, size_px, bold);
    layout.set_text(text);
    let (_, log) = layout.pixel_extents();
    log.width() as f64
}

#[allow(clippy::too_many_arguments)]
fn draw_mono_text(
    cr: &Context,
    x: f64,
    y: f64,
    box_h: f64,
    size_px: f64,
    bold: bool,
    text: &str,
    color: Rgba,
) {
    let layout = mono_layout(cr, size_px, bold);
    layout.set_text(text);
    let (_, log) = layout.pixel_extents();
    set_color(cr, color);
    cr.move_to(x, y + (box_h - log.height() as f64) * 0.5);
    pangocairo::functions::show_layout(cr, &layout);
}

fn draw_kbd_pill(cr: &Context, x: f64, y: f64, label: &str, theme: &BgColor) {
    let lw = measure_mono(cr, 10.0, false, label);
    let pw = lw + 10.0;
    let ph = 16.0;
    rounded_rect(cr, x, y, pw, ph, 4.0);
    set_color(cr, theme.hud_ink.with_alpha(0.07));
    cr.fill_preserve().unwrap();
    set_color(cr, theme.hud_ink.with_alpha(0.45));
    cr.set_line_width(1.0);
    cr.stroke().unwrap();
    draw_mono_text(cr, x + 5.0, y, ph, 10.0, false, label, theme.hud_ink);
}

fn rounded_rect(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
    cr.close_path();
}

fn draw_prev_icon(cr: &Context, ox: f64, oy: f64) {
    let s = 14.0 / 16.0;
    cr.rectangle(ox + 3.0 * s, oy + 3.0 * s, 1.5 * s, 10.0 * s);
    cr.move_to(ox + 5.5 * s, oy + 8.0 * s);
    cr.line_to(ox + 13.0 * s, oy + 3.0 * s);
    cr.line_to(ox + 13.0 * s, oy + 13.0 * s);
    cr.close_path();
    cr.fill().unwrap();
}

fn draw_next_icon(cr: &Context, ox: f64, oy: f64) {
    let s = 14.0 / 16.0;
    cr.rectangle(ox + 11.5 * s, oy + 3.0 * s, 1.5 * s, 10.0 * s);
    cr.move_to(ox + 3.0 * s, oy + 3.0 * s);
    cr.line_to(ox + 10.5 * s, oy + 8.0 * s);
    cr.line_to(ox + 3.0 * s, oy + 13.0 * s);
    cr.close_path();
    cr.fill().unwrap();
}

fn draw_play_icon(cr: &Context, ox: f64, oy: f64) {
    let s = 14.0 / 16.0;
    cr.move_to(ox + 4.5 * s, oy + 2.5 * s);
    cr.line_to(ox + 13.5 * s, oy + 8.0 * s);
    cr.line_to(ox + 4.5 * s, oy + 13.5 * s);
    cr.close_path();
    cr.fill().unwrap();
}

fn draw_pause_icon(cr: &Context, ox: f64, oy: f64) {
    let s = 14.0 / 16.0;
    cr.rectangle(ox + 4.0 * s, oy + 3.0 * s, 3.0 * s, 10.0 * s);
    cr.rectangle(ox + 9.0 * s, oy + 3.0 * s, 3.0 * s, 10.0 * s);
    cr.fill().unwrap();
}

fn draw_expand_icon(cr: &Context, ox: f64, oy: f64) {
    let s = 14.0 / 16.0;
    cr.set_line_width(1.4);
    cr.move_to(ox + 2.5 * s, oy + 6.0 * s);
    cr.line_to(ox + 2.5 * s, oy + 2.5 * s);
    cr.line_to(ox + 6.0 * s, oy + 2.5 * s);
    cr.move_to(ox + 10.0 * s, oy + 2.5 * s);
    cr.line_to(ox + 13.5 * s, oy + 2.5 * s);
    cr.line_to(ox + 13.5 * s, oy + 6.0 * s);
    cr.move_to(ox + 2.5 * s, oy + 10.0 * s);
    cr.line_to(ox + 2.5 * s, oy + 13.5 * s);
    cr.line_to(ox + 6.0 * s, oy + 13.5 * s);
    cr.move_to(ox + 10.0 * s, oy + 13.5 * s);
    cr.line_to(ox + 13.5 * s, oy + 13.5 * s);
    cr.line_to(ox + 13.5 * s, oy + 10.0 * s);
    cr.stroke().unwrap();
}

fn draw_compress_icon(cr: &Context, ox: f64, oy: f64) {
    let s = 14.0 / 16.0;
    cr.set_line_width(1.4);
    cr.move_to(ox + 2.5 * s, oy + 5.5 * s);
    cr.line_to(ox + 5.5 * s, oy + 5.5 * s);
    cr.line_to(ox + 5.5 * s, oy + 2.5 * s);
    cr.move_to(ox + 10.5 * s, oy + 2.5 * s);
    cr.line_to(ox + 10.5 * s, oy + 5.5 * s);
    cr.line_to(ox + 13.5 * s, oy + 5.5 * s);
    cr.move_to(ox + 2.5 * s, oy + 10.5 * s);
    cr.line_to(ox + 5.5 * s, oy + 10.5 * s);
    cr.line_to(ox + 5.5 * s, oy + 13.5 * s);
    cr.move_to(ox + 10.5 * s, oy + 13.5 * s);
    cr.line_to(ox + 10.5 * s, oy + 10.5 * s);
    cr.line_to(ox + 13.5 * s, oy + 10.5 * s);
    cr.stroke().unwrap();
}

// 3-pass separable box blur approximating a Gaussian blur on premultiplied ARgb32 pixels.
fn box_blur_argb(data: &mut [u8], w: usize, h: usize, stride: usize, r: usize, scratch: &mut Vec<u8>) {
    if w == 0 || h == 0 || r == 0 {
        return;
    }
    let needed = h * stride;
    if scratch.len() < needed {
        scratch.resize(needed, 0);
    }
    let buf = &mut scratch[..needed];
    let diam = (r * 2 + 1) as u32;

    for _ in 0..3 {
        // Horizontal pass: data -> buf.
        for y in 0..h {
            let row = y * stride;
            let mut sum = [0u32; 4];
            for ch in 0..4 {
                sum[ch] = data[row + ch] as u32 * (r as u32 + 1);
            }
            for x in 1..=r {
                let cx = x.min(w - 1);
                for ch in 0..4 {
                    sum[ch] += data[row + cx * 4 + ch] as u32;
                }
            }
            for x in 0..w {
                for ch in 0..4 {
                    buf[row + x * 4 + ch] = (sum[ch] / diam) as u8;
                }
                let add_x = (x + r + 1).min(w - 1);
                let sub_x = x.saturating_sub(r);
                for ch in 0..4 {
                    sum[ch] = sum[ch] + data[row + add_x * 4 + ch] as u32
                        - data[row + sub_x * 4 + ch] as u32;
                }
            }
        }
        // Vertical pass: buf -> data.
        for x in 0..w {
            let col = x * 4;
            let mut sum = [0u32; 4];
            for ch in 0..4 {
                sum[ch] = buf[col + ch] as u32 * (r as u32 + 1);
            }
            for y in 1..=r {
                let cy = y.min(h - 1);
                for ch in 0..4 {
                    sum[ch] += buf[cy * stride + col + ch] as u32;
                }
            }
            for y in 0..h {
                for ch in 0..4 {
                    data[y * stride + col + ch] = (sum[ch] / diam) as u8;
                }
                let add_y = (y + r + 1).min(h - 1);
                let sub_y = y.saturating_sub(r);
                for ch in 0..4 {
                    sum[ch] = sum[ch] + buf[add_y * stride + col + ch] as u32
                        - buf[sub_y * stride + col + ch] as u32;
                }
            }
        }
    }
}
