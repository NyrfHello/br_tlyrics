mod backend;
mod constants;
mod render;

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use brtlyrics_desktop_media::MediaControl;
use softbuffer::{Context as SbContext, Surface as SbSurface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::platform::x11::WindowAttributesExtX11;
use winit::window::{CursorIcon, Fullscreen, ResizeDirection, Window, WindowAttributes, WindowId};

use crate::backend::{BackendCmd, BackendHandle};
use crate::constants::{
    BG_COLORS, BLACK_INDEX, DEMO_PARAGRAPHS, IdleMode, StyleMode, TARGET_LANGS, TextMode,
    WHITE_INDEX,
};
use brtlyrics_core::live::LiveTracker;
use crate::render::{RenderState, Renderer, UiAction};

const MAX_OFFSET_MS: i64 = 30_000;
const MAX_SAVED_OFFSETS: usize = 200;
const HUD_IDLE_MS: u64 = 3_000;
const FADE_MS: f64 = 180.0;
const TOAST_MS: u64 = 1_250;
const SEEK_THROTTLE_MS: u64 = 250;
const RESIZE_EDGE_PX: f64 = 7.0;

struct DemoState {
    para_idx: usize,
    word_idx: usize,
    playing: bool,
    words: Vec<&'static str>,
    next_word_at: Option<Instant>,
    remaining_ms: u64,
}

impl DemoState {
    fn new() -> Self {
        let mut d = Self {
            para_idx: 0,
            word_idx: 0,
            playing: true,
            words: Vec::new(),
            next_word_at: None,
            remaining_ms: 0,
        };
        d.start_paragraph(Instant::now());
        d
    }

    fn word_delay_ms(word: &str) -> u64 {
        (150 + word.len() as u64 * 32).clamp(200, 460)
    }

    fn start_paragraph(&mut self, now: Instant) -> String {
        self.words = DEMO_PARAGRAPHS[self.para_idx].split_whitespace().collect();
        self.word_idx = 0;
        self.remaining_ms = 0;
        if self.playing {
            self.advance_word(now);
        } else {
            self.word_idx = usize::from(!self.words.is_empty());
            self.next_word_at = None;
        }
        format!("demo::{}", self.para_idx)
    }

    fn advance_word(&mut self, now: Instant) -> Option<String> {
        if self.word_idx < self.words.len() {
            let w = self.words[self.word_idx];
            self.word_idx += 1;
            let mut wait = Self::word_delay_ms(w);
            if self.word_idx == self.words.len() {
                wait += 1300;
            }
            self.remaining_ms = wait;
            self.next_word_at = Some(now + Duration::from_millis(wait));
            return None;
        }
        self.para_idx = (self.para_idx + 1) % DEMO_PARAGRAPHS.len();
        Some(self.start_paragraph(now))
    }

    fn toggle_play(&mut self, now: Instant) {
        self.playing = !self.playing;
        if self.playing {
            let wait = if self.remaining_ms > 0 { self.remaining_ms } else { 0 };
            self.next_word_at = Some(now + Duration::from_millis(wait));
        } else {
            if let Some(end) = self.next_word_at {
                self.remaining_ms = end.saturating_duration_since(now).as_millis() as u64;
            }
            self.next_word_at = None;
        }
    }

    fn jump(&mut self, delta: isize, now: Instant) -> String {
        let len = DEMO_PARAGRAPHS.len() as isize;
        self.para_idx = ((self.para_idx as isize + delta).rem_euclid(len)) as usize;
        self.start_paragraph(now)
    }

    fn current_text(&self) -> String {
        self.words[..self.word_idx].join(" ")
    }
}

struct Toast {
    text: String,
    hide_at: Instant,
    fade_end: Instant,
}

struct App {
    backend: BackendHandle,
    window: Option<Arc<Window>>,
    _sb_ctx: Option<SbContext<Arc<Window>>>,
    sb_surface: Option<SbSurface<Arc<Window>, Arc<Window>>>,
    renderer: Renderer,
    live: LiveTracker,
    demo: DemoState,
    modifiers: ModifiersState,
    cursor_pos: Option<(f64, f64)>,

    bg_index: usize,
    auto_bw: bool,
    style: StyleMode,
    idle_mode: IdleMode,
    text_mode: TextMode,
    target_lang: String,
    sync_offsets: HashMap<String, i64>,
    offset_order: Vec<String>,
    forced_demo: bool,
    was_using_demo: bool,
    last_block_key: Option<String>,
    last_live_playing: bool,
    last_live_text_mode: Option<String>,
    last_live_target_lang: Option<String>,
    last_live_quota: bool,
    last_live_transitioning: bool,
    last_frame_sig: String,

    is_fullscreen: bool,
    hud_shown: bool,
    hud_manual_hidden: bool,
    hud_before_fs: bool,
    hud_manual_before_fs: bool,
    hud_alpha: f64,
    hud_hide_at: Option<Instant>,
    hud_anim_at: Instant,
    cursor_visible: bool,

    toast: Option<Toast>,
    last_seek_at: Instant,

    lang_open: bool,
    lang_query: String,
    lang_filtered: Vec<usize>,
    lang_active: usize,
    lang_scroll: usize,
    lang_wheel_px: f64,
    keys_open: bool,

    dirty: bool,
}

impl App {
    fn new(backend: BackendHandle) -> Self {
        let now = Instant::now();
        let all: Vec<usize> = (0..TARGET_LANGS.len()).collect();
        Self {
            backend,
            window: None,
            _sb_ctx: None,
            sb_surface: None,
            renderer: Renderer::new(),
            live: LiveTracker::new(),
            demo: DemoState::new(),
            modifiers: ModifiersState::empty(),
            cursor_pos: None,

            bg_index: WHITE_INDEX,
            auto_bw: false,
            style: StyleMode::Brat,
            idle_mode: IdleMode::Title,
            text_mode: TextMode::Normal,
            target_lang: "en".to_string(),
            sync_offsets: HashMap::new(),
            offset_order: Vec::new(),
            forced_demo: false,
            was_using_demo: true,
            last_block_key: None,
            last_live_playing: false,
            last_live_text_mode: None,
            last_live_target_lang: None,
            last_live_quota: false,
            last_live_transitioning: false,
            last_frame_sig: String::new(),

            is_fullscreen: false,
            hud_shown: true,
            hud_manual_hidden: false,
            hud_before_fs: true,
            hud_manual_before_fs: false,
            hud_alpha: 1.0,
            hud_hide_at: Some(now + Duration::from_millis(HUD_IDLE_MS)),
            hud_anim_at: now,
            cursor_visible: true,

            toast: None,
            last_seek_at: now - Duration::from_secs(1),

            lang_open: false,
            lang_query: String::new(),
            lang_filtered: all,
            lang_active: 0,
            lang_scroll: 0,
            lang_wheel_px: 0.0,
            keys_open: false,

            dirty: true,
        }
    }

    fn is_using_demo(&self) -> bool {
        self.forced_demo || !self.live.has_player()
    }

    fn current_offset(&self) -> i64 {
        let tid = self.live.current_track_id();
        if tid.is_empty() {
            return 0;
        }
        *self.sync_offsets.get(tid).unwrap_or(&0)
    }

    fn change_offset(&mut self, delta: i64, now: Instant) {
        let tid = self.live.current_track_id().to_string();
        if tid.is_empty() {
            return;
        }
        let next = if delta == 0 {
            0
        } else {
            (self.current_offset() + delta).clamp(-MAX_OFFSET_MS, MAX_OFFSET_MS)
        };
        if next == 0 {
            self.sync_offsets.remove(&tid);
            self.offset_order.retain(|k| k != &tid);
            self.show_toast("sync · reset", TOAST_MS, now);
        } else {
            if !self.sync_offsets.contains_key(&tid) {
                if self.offset_order.len() >= MAX_SAVED_OFFSETS {
                    let old = self.offset_order.remove(0);
                    self.sync_offsets.remove(&old);
                }
                self.offset_order.push(tid.clone());
            }
            self.sync_offsets.insert(tid, next);
            let sign = if next > 0 { "+" } else { "" };
            self.show_toast(&format!("sync · {sign}{next}ms"), TOAST_MS, now);
        }
        self.dirty = true;
    }

    fn swap_white_black(&mut self) {
        if BG_COLORS[self.bg_index].name == "white" {
            self.bg_index = BLACK_INDEX;
        } else {
            self.bg_index = WHITE_INDEX;
        }
        self.dirty = true;
    }

    fn check_auto_bw(&mut self, block_key: Option<&str>) {
        let Some(key) = block_key else {
            return;
        };
        if self.last_block_key.as_deref() == Some(key) {
            return;
        }
        let had_prev = self.last_block_key.is_some();
        self.last_block_key = Some(key.to_string());
        if self.auto_bw && had_prev {
            self.swap_white_black();
        }
    }

    fn show_toast(&mut self, text: &str, hold_ms: u64, now: Instant) {
        if self.hud_manual_hidden || self.is_fullscreen {
            return;
        }
        let hide_at = now + Duration::from_millis(hold_ms);
        self.toast = Some(Toast {
            text: text.to_string(),
            hide_at,
            fade_end: hide_at + Duration::from_millis(FADE_MS as u64),
        });
        self.dirty = true;
    }

    fn set_hud_shown(&mut self, shown: bool, now: Instant) {
        if self.hud_shown != shown {
            self.hud_shown = shown;
            if !shown {
                self.toast = None;
            }
            // Reset fade clock so idle gaps never snap opacity in a single frame.
            self.hud_anim_at = now;
            self.dirty = true;
        }
    }

    fn reveal_hud(&mut self, now: Instant) {
        if self.is_fullscreen || self.hud_manual_hidden {
            return;
        }
        self.set_hud_shown(true, now);
        self.hud_hide_at = if self.lang_open || self.keys_open {
            None
        } else {
            Some(now + Duration::from_millis(HUD_IDLE_MS))
        };
    }

    fn schedule_hud_hide(&mut self, now: Instant) {
        if self.is_fullscreen || self.hud_manual_hidden || self.lang_open || self.keys_open {
            self.hud_hide_at = None;
            return;
        }
        self.hud_hide_at = Some(now + Duration::from_millis(HUD_IDLE_MS));
    }

    fn restore_hud_after_overlay(&mut self, now: Instant) {
        if self.is_fullscreen || self.hud_manual_hidden {
            self.set_hud_shown(false, now);
            self.hud_hide_at = None;
        } else {
            self.set_hud_shown(true, now);
            self.schedule_hud_hide(now);
        }
        self.dirty = true;
    }

    fn sync_backend_mode(&self) {
        let mode = if self.forced_demo {
            TextMode::Normal
        } else {
            self.text_mode
        };
        self.backend.send(BackendCmd::SetMode {
            mode,
            target_lang: self.target_lang.clone(),
        });
    }

    fn filter_langs(&mut self) {
        let q = self.lang_query.trim().to_lowercase();
        if q.is_empty() {
            self.lang_filtered = (0..TARGET_LANGS.len()).collect();
            self.lang_active = TARGET_LANGS
                .iter()
                .position(|(code, _)| *code == self.target_lang)
                .unwrap_or(0);
        } else {
            self.lang_filtered = TARGET_LANGS
                .iter()
                .enumerate()
                .filter(|(_, (code, name))| {
                    name.to_lowercase().contains(&q) || code.to_lowercase().contains(&q)
                })
                .map(|(i, _)| i)
                .collect();
            self.lang_active = 0;
        }
        self.ensure_lang_visible();
        self.dirty = true;
    }

    fn ensure_lang_visible(&mut self) {
        let vis = self.renderer.lang_visible_rows.max(1);
        if self.lang_active < self.lang_scroll {
            self.lang_scroll = self.lang_active;
        } else if self.lang_active >= self.lang_scroll + vis {
            self.lang_scroll = self.lang_active + 1 - vis;
        }
    }

    fn open_lang(&mut self, now: Instant) {
        self.keys_open = false;
        self.lang_open = true;
        self.lang_wheel_px = 0.0;
        self.set_hud_shown(true, now);
        self.hud_hide_at = None;
        self.lang_query.clear();
        self.filter_langs();
        self.dirty = true;
    }

    fn close_lang(&mut self, now: Instant) {
        if !self.lang_open {
            return;
        }
        self.lang_open = false;
        self.restore_hud_after_overlay(now);
    }

    fn select_lang(&mut self, lang_idx: usize, now: Instant) {
        let Some(&(code, _)) = TARGET_LANGS.get(lang_idx) else {
            return;
        };
        self.target_lang = code.to_string();
        self.close_lang(now);
        self.show_toast(&format!("tl · {}", code.to_lowercase()), TOAST_MS, now);
        if !self.is_using_demo() {
            self.text_mode = TextMode::Translation;
            self.last_block_key = None;
            self.sync_backend_mode();
        }
        self.dirty = true;
    }

    fn open_keys(&mut self, now: Instant) {
        self.lang_open = false;
        self.keys_open = true;
        self.set_hud_shown(true, now);
        self.hud_hide_at = None;
        self.dirty = true;
    }

    fn close_keys(&mut self, now: Instant) {
        if !self.keys_open {
            return;
        }
        self.keys_open = false;
        self.restore_hud_after_overlay(now);
    }

    fn step_bg(&mut self, delta: isize, now: Instant) {
        self.auto_bw = false;
        let len = BG_COLORS.len() as isize;
        self.bg_index = ((self.bg_index as isize + delta).rem_euclid(len)) as usize;
        let name = BG_COLORS[self.bg_index].name;
        self.show_toast(&format!("{name} {}/{}", self.bg_index + 1, BG_COLORS.len()), TOAST_MS, now);
    }

    fn toggle_auto_bw(&mut self, now: Instant) {
        self.auto_bw = !self.auto_bw;
        let name = BG_COLORS[self.bg_index].name;
        if self.auto_bw && name != "white" && name != "black" {
            self.bg_index = WHITE_INDEX;
        }
        self.show_toast(if self.auto_bw { "auto b/w · on" } else { "auto b/w · off" }, TOAST_MS, now);
    }

    fn toggle_style(&mut self, now: Instant) {
        self.style = self.style.toggle();
        self.show_toast(&format!("style · {}", self.style.label()), TOAST_MS, now);
    }

    fn cycle_idle(&mut self, now: Instant) {
        self.idle_mode = self.idle_mode.next();
        self.show_toast(&format!("idle · {}", self.idle_mode.label()), TOAST_MS, now);
    }

    fn cycle_mode(&mut self, now: Instant) {
        if self.is_using_demo() {
            return;
        }
        self.text_mode = self.text_mode.next();
        self.last_block_key = None;
        let toast = if self.text_mode == TextMode::Translation {
            format!("mode · {}", self.target_lang.to_lowercase())
        } else {
            format!("mode · {}", self.text_mode.as_str())
        };
        self.show_toast(&toast, TOAST_MS, now);
        self.sync_backend_mode();
    }

    fn toggle_demo(&mut self, now: Instant) {
        self.forced_demo = !self.forced_demo;
        self.show_toast(if self.forced_demo { "demo · on" } else { "demo · off" }, TOAST_MS, now);
        self.sync_demo_transition(now);
        self.sync_backend_mode();
        self.backend.send(BackendCmd::Wake);
    }

    fn sync_demo_transition(&mut self, now: Instant) {
        let using = self.is_using_demo();
        if using != self.was_using_demo {
            self.last_block_key = None;
            if using {
                self.demo.playing = true;
                let bk = self.demo.start_paragraph(now);
                self.check_auto_bw(Some(&bk));
            }
            self.was_using_demo = using;
            self.dirty = true;
        }
    }

    fn toggle_fullscreen(&mut self, now: Instant) {
        let Some(ref win) = self.window else {
            return;
        };
        self.is_fullscreen = !self.is_fullscreen;
        if self.is_fullscreen {
            self.hud_before_fs = self.hud_shown;
            self.hud_manual_before_fs = self.hud_manual_hidden;
            win.set_fullscreen(Some(Fullscreen::Borderless(None)));
            if !self.lang_open && !self.keys_open {
                self.set_hud_shown(false, now);
                self.hud_hide_at = None;
            }
        } else {
            win.set_fullscreen(None);
            self.hud_manual_hidden = self.hud_manual_before_fs;
            self.set_hud_shown(self.lang_open || self.keys_open || self.hud_before_fs, now);
            if self.hud_shown && !self.hud_manual_hidden {
                self.schedule_hud_hide(now);
            }
        }
        self.dirty = true;
    }

    fn toggle_hud(&mut self, now: Instant) {
        let next = !self.hud_shown;
        self.set_hud_shown(next, now);
        self.hud_manual_hidden = !next;
        if self.hud_manual_hidden {
            self.hud_hide_at = None;
        } else {
            self.schedule_hud_hide(now);
        }
        self.dirty = true;
    }

    fn trigger_play(&mut self, now: Instant) {
        if self.is_using_demo() {
            self.demo.toggle_play(now);
            self.dirty = true;
        } else {
            self.backend.send(BackendCmd::Control(MediaControl::Toggle));
        }
    }

    fn trigger_prev(&mut self, now: Instant) {
        if self.is_using_demo() {
            let bk = self.demo.jump(-1, now);
            self.check_auto_bw(Some(&bk));
            self.dirty = true;
        } else {
            self.backend.send(BackendCmd::Control(MediaControl::Prev));
        }
    }

    fn trigger_next(&mut self, now: Instant) {
        if self.is_using_demo() {
            let bk = self.demo.jump(1, now);
            self.check_auto_bw(Some(&bk));
            self.dirty = true;
        } else {
            self.backend.send(BackendCmd::Control(MediaControl::Next));
        }
    }

    fn send_throttled_seek(&mut self, action: MediaControl, now: Instant) {
        if now.saturating_duration_since(self.last_seek_at) < Duration::from_millis(SEEK_THROTTLE_MS) {
            return;
        }
        self.last_seek_at = now;
        self.backend.send(BackendCmd::Control(action));
    }

    fn perform_action(&mut self, action: UiAction, now: Instant) {
        match action {
            UiAction::ColorNext => {
                let delta = if self.modifiers.shift_key() { -1 } else { 1 };
                self.step_bg(delta, now);
            }
            UiAction::StyleToggle => self.toggle_style(now),
            UiAction::OffsetReset => self.change_offset(0, now),
            UiAction::ModeCycle => self.cycle_mode(now),
            UiAction::IdleCycle => self.cycle_idle(now),
            UiAction::Prev => self.trigger_prev(now),
            UiAction::PlayPause => self.trigger_play(now),
            UiAction::Next => self.trigger_next(now),
            UiAction::LangOpen => {
                if !self.lang_open {
                    self.open_lang(now);
                }
            }
            UiAction::LangClose => self.close_lang(now),
            UiAction::LangSelect(idx) => self.select_lang(idx, now),
            UiAction::KeysToggle => {
                if !self.keys_open {
                    self.open_keys(now);
                }
            }
            UiAction::KeysClose => self.close_keys(now),
            UiAction::FullscreenToggle => self.toggle_fullscreen(now),
            UiAction::OverlayBackdrop => {
                if self.lang_open {
                    self.close_lang(now);
                } else if self.keys_open {
                    self.close_keys(now);
                }
            }
        }
        self.reveal_hud(now);
    }

    fn resize_direction(&self, x: f64, y: f64) -> Option<ResizeDirection> {
        if self.is_fullscreen || self.lang_open || self.keys_open {
            return None;
        }
        let win = self.window.as_ref()?;
        let scale = win.scale_factor();
        let size = win.inner_size().to_logical::<f64>(scale);
        let left = x < RESIZE_EDGE_PX;
        let right = x > size.width - RESIZE_EDGE_PX;
        let top = y < RESIZE_EDGE_PX;
        let bottom = y > size.height - RESIZE_EDGE_PX;
        match (left, right, top, bottom) {
            (true, _, true, _) => Some(ResizeDirection::NorthWest),
            (_, true, true, _) => Some(ResizeDirection::NorthEast),
            (true, _, _, true) => Some(ResizeDirection::SouthWest),
            (_, true, _, true) => Some(ResizeDirection::SouthEast),
            (true, _, _, _) => Some(ResizeDirection::West),
            (_, true, _, _) => Some(ResizeDirection::East),
            (_, _, true, _) => Some(ResizeDirection::North),
            (_, _, _, true) => Some(ResizeDirection::South),
            _ => None,
        }
    }

    fn handle_key(&mut self, event: &winit::event::KeyEvent, now: Instant) {
        if event.state != ElementState::Pressed {
            return;
        }
        let ctrl_or_alt_or_super =
            self.modifiers.control_key() || self.modifiers.alt_key() || self.modifiers.super_key();
        if ctrl_or_alt_or_super {
            return;
        }

        if self.lang_open {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => self.close_lang(now),
                Key::Named(NamedKey::ArrowDown) => {
                    if !self.lang_filtered.is_empty() {
                        self.lang_active = (self.lang_active + 1) % self.lang_filtered.len();
                        self.ensure_lang_visible();
                        self.dirty = true;
                    }
                }
                Key::Named(NamedKey::ArrowUp) => {
                    if !self.lang_filtered.is_empty() {
                        let len = self.lang_filtered.len();
                        self.lang_active = (self.lang_active + len - 1) % len;
                        self.ensure_lang_visible();
                        self.dirty = true;
                    }
                }
                Key::Named(NamedKey::Enter) => {
                    if let Some(&idx) = self.lang_filtered.get(self.lang_active) {
                        self.select_lang(idx, now);
                    }
                }
                Key::Named(NamedKey::Backspace) => {
                    if self.lang_query.pop().is_some() {
                        self.filter_langs();
                    }
                }
                Key::Character(s) => {
                    if let Some(txt) = event.text.as_deref().or(Some(s.as_str()))
                        && txt.chars().all(|c| !c.is_control())
                    {
                        self.lang_query.push_str(txt);
                        self.filter_langs();
                    }
                }
                Key::Named(NamedKey::Space) => {
                    self.lang_query.push(' ');
                    self.filter_langs();
                }
                _ => {}
            }
            return;
        }

        if self.keys_open {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => self.close_keys(now),
                Key::Character(s) if (s == "?" || s == "/") && !event.repeat => {
                    self.close_keys(now);
                }
                _ => {}
            }
            return;
        }

        let mut reveal = true;
        let is_demo = self.is_using_demo();
        let shift = self.modifiers.shift_key();

        match (&event.logical_key, event.physical_key) {
            (Key::Character(s), _) if s.eq_ignore_ascii_case("z") => {
                if !event.repeat {
                    self.step_bg(if shift { -1 } else { 1 }, now);
                }
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("b") => {
                if !event.repeat {
                    self.toggle_auto_bw(now);
                }
            }
            (Key::Named(NamedKey::Backspace), _) => {
                if !event.repeat {
                    self.toggle_auto_bw(now);
                }
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("s") => {
                if !event.repeat {
                    self.toggle_style(now);
                }
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("t") => {
                if !event.repeat {
                    self.cycle_idle(now);
                }
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("l") => {
                if !event.repeat {
                    self.cycle_mode(now);
                }
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("g") => {
                if !event.repeat {
                    self.open_lang(now);
                }
                reveal = false;
            }
            (Key::Character(s), _) if s == "?" || s == "/" => {
                if !event.repeat {
                    self.open_keys(now);
                }
                reveal = false;
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("f") => {
                if !event.repeat {
                    self.toggle_fullscreen(now);
                }
                reveal = false;
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("d") => {
                if !event.repeat {
                    self.toggle_demo(now);
                }
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("h") => {
                if !event.repeat {
                    self.toggle_hud(now);
                }
                reveal = false;
            }
            (_, PhysicalKey::Code(KeyCode::BracketLeft)) if !is_demo => {
                self.change_offset(if shift { -25 } else { -100 }, now);
            }
            (_, PhysicalKey::Code(KeyCode::BracketRight)) if !is_demo => {
                self.change_offset(if shift { 25 } else { 100 }, now);
            }
            (Key::Character(s), _) if s == "\\" && !is_demo => {
                self.change_offset(0, now);
            }
            (Key::Named(NamedKey::Space), _) => {
                if !event.repeat {
                    self.trigger_play(now);
                }
            }
            (Key::Named(NamedKey::ArrowRight), _) => {
                if is_demo {
                    let bk = self.demo.jump(1, now);
                    self.check_auto_bw(Some(&bk));
                    self.dirty = true;
                } else if shift {
                    if !event.repeat {
                        self.trigger_next(now);
                    }
                } else {
                    self.send_throttled_seek(MediaControl::Forward, now);
                }
            }
            (Key::Named(NamedKey::ArrowLeft), _) => {
                if is_demo {
                    let bk = self.demo.jump(-1, now);
                    self.check_auto_bw(Some(&bk));
                    self.dirty = true;
                } else if shift {
                    if !event.repeat {
                        self.trigger_prev(now);
                    }
                } else {
                    self.send_throttled_seek(MediaControl::Back, now);
                }
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("r") && is_demo => {
                if !event.repeat {
                    let bk = self.demo.start_paragraph(now);
                    self.check_auto_bw(Some(&bk));
                    self.dirty = true;
                }
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("n") && !is_demo => {
                if !event.repeat {
                    self.trigger_next(now);
                }
            }
            (Key::Character(s), _) if s.eq_ignore_ascii_case("p") && !is_demo => {
                if !event.repeat {
                    self.trigger_prev(now);
                }
            }
            _ => {
                reveal = false;
            }
        }

        if reveal {
            self.reveal_hud(now);
        }
    }

    fn tick(&mut self, now: Instant) -> Option<Instant> {
        let mut wake_at: Option<Instant> = None;
        let mut schedule = |t: Instant| {
            wake_at = Some(wake_at.map_or(t, |cur| cur.min(t)));
        };

        // HUD idle auto-hide.
        if let Some(hide_at) = self.hud_hide_at {
            if now >= hide_at {
                self.hud_hide_at = None;
                if !self.lang_open && !self.keys_open {
                    self.set_hud_shown(false, now);
                }
            } else {
                schedule(hide_at);
            }
        }

        // Smooth HUD opacity fade (capped per tick so a single slow frame cannot snap).
        let target_alpha = if self.hud_shown { 1.0 } else { 0.0 };
        let dt_ms = (now.saturating_duration_since(self.hud_anim_at).as_secs_f64() * 1000.0).min(34.0);
        self.hud_anim_at = now;
        if (self.hud_alpha - target_alpha).abs() > 0.005 {
            let step = (dt_ms / FADE_MS).max(0.0);
            if target_alpha > self.hud_alpha {
                self.hud_alpha = (self.hud_alpha + step).min(1.0);
            } else {
                self.hud_alpha = (self.hud_alpha - step).max(0.0);
            }
            self.dirty = true;
            schedule(now + Duration::from_millis(16));
        } else if self.hud_alpha != target_alpha {
            self.hud_alpha = target_alpha;
            self.dirty = true;
        }

        // Cursor visibility follows HUD visibility.
        let want_cursor = self.hud_shown || self.lang_open || self.keys_open;
        if want_cursor != self.cursor_visible
            && let Some(ref win) = self.window
        {
            win.set_cursor_visible(want_cursor);
            self.cursor_visible = want_cursor;
        }

        // Toast expiration & fade.
        if let Some(ref toast) = self.toast {
            if now >= toast.fade_end {
                self.toast = None;
                self.dirty = true;
            } else if now >= toast.hide_at {
                self.dirty = true;
                schedule(now + Duration::from_millis(16));
            } else {
                schedule(toast.hide_at);
            }
        }

        // Demo playback timer.
        if self.is_using_demo() {
            if let Some(next_at) = self.demo.next_word_at {
                if now >= next_at {
                    let bk = self.demo.advance_word(now);
                    self.check_auto_bw(bk.as_deref());
                    self.dirty = true;
                }
                if let Some(updated) = self.demo.next_word_at {
                    schedule(updated);
                }
            }
        } else if let Some(disp) = self.live.display(now, self.idle_mode, self.current_offset()) {
            self.check_auto_bw(disp.block_key.as_deref());
            let prog_bucket = disp.progress.map_or(0, |p| (p * 1000.0).round() as i32);
            let sig = format!(
                "{}|{}|{}|{}|{}|{:?}|{:?}|{}|{}|{}",
                disp.base_source,
                disp.hud_track,
                disp.text,
                disp.single,
                disp.playing,
                disp.text_mode,
                disp.target_lang,
                disp.quota_finished,
                disp.transitioning,
                if self.hud_alpha > 0.01 { prog_bucket } else { 0 },
            );
            if sig != self.last_frame_sig {
                self.last_frame_sig = sig;
                self.dirty = true;
            }
            if let Some(wait_ms) = disp.next_change_ms {
                schedule(now + Duration::from_millis(wait_ms.clamp(16, 1000)));
            } else if disp.playing {
                schedule(now + Duration::from_millis(250));
            }
        }

        wake_at
    }

    fn draw(&mut self, now: Instant) {
        let Some(win) = self.window.as_ref().map(Arc::clone) else {
            return;
        };
        let size = win.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let scale = win.scale_factor();
        let logical = size.to_logical::<f64>(scale);
        let (Some(nw), Some(nh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };

        let is_demo = self.is_using_demo();
        let offset_ms = if is_demo { 0 } else { self.current_offset() };
        let (source_label, track_label, lyric_text, lyric_single, progress) = if is_demo {
            let demo_track = if self.forced_demo { "" } else { "no player running" };
            self.last_live_playing = self.demo.playing;
            self.last_live_text_mode = None;
            self.last_live_target_lang = None;
            self.last_live_quota = false;
            self.last_live_transitioning = false;
            (
                "demo".to_string(),
                demo_track.to_string(),
                self.demo.current_text(),
                false,
                None,
            )
        } else if let Some(disp) = self.live.display(now, self.idle_mode, offset_ms) {
            self.last_live_playing = disp.playing;
            self.last_live_text_mode = disp.text_mode;
            self.last_live_target_lang = disp.target_lang;
            self.last_live_quota = disp.quota_finished;
            self.last_live_transitioning = disp.transitioning;
            (
                disp.base_source,
                disp.hud_track,
                disp.text,
                disp.single,
                disp.progress,
            )
        } else {
            ("demo".to_string(), "connecting".to_string(), self.demo.current_text(), false, None)
        };

        let mode_matches = !is_demo
            && self.last_live_text_mode.as_deref() == Some(self.text_mode.as_str())
            && (self.text_mode != TextMode::Translation
                || self.last_live_target_lang.as_deref() == Some(self.target_lang.to_lowercase().as_str()));
        let quota_warn = mode_matches && self.last_live_quota;
        let transitioning = !is_demo
            && (self.last_live_transitioning
                || (self.text_mode != TextMode::Normal
                    && self.last_live_text_mode.is_some()
                    && !mode_matches));

        let (toast_text, toast_alpha) = if self.hud_alpha > 0.01 {
            match &self.toast {
                Some(t) if now < t.hide_at => (Some(t.text.as_str()), self.hud_alpha),
                Some(t) if now < t.fade_end => {
                    let left = t.fade_end.saturating_duration_since(now).as_secs_f64() * 1000.0;
                    (Some(t.text.as_str()), (left / FADE_MS).clamp(0.0, 1.0) * self.hud_alpha)
                }
                _ => (None, 0.0),
            }
        } else {
            (None, 0.0)
        };

        let Some(ref mut surface) = self.sb_surface else {
            return;
        };
        if surface.resize(nw, nh).is_err() {
            return;
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };

        let rs = RenderState {
            logical_w: logical.width,
            logical_h: logical.height,
            scale,
            bg_index: self.bg_index,
            auto_bw: self.auto_bw,
            style: self.style,
            idle_mode: self.idle_mode,
            text_mode: self.text_mode,
            target_lang: &self.target_lang,
            is_demo,
            playing: self.last_live_playing,
            is_fullscreen: self.is_fullscreen,
            source_label: &source_label,
            track_label: &track_label,
            lyric_text: &lyric_text,
            lyric_single,
            offset_ms,
            quota_warn,
            transitioning,
            progress,
            hud_alpha: self.hud_alpha,
            toast_text,
            toast_alpha,
            lang_open: self.lang_open,
            lang_query: &self.lang_query,
            lang_filtered: &self.lang_filtered,
            lang_active: self.lang_active,
            lang_scroll: self.lang_scroll,
            keys_open: self.keys_open,
            hover: self.cursor_pos,
        };

        self.renderer.render(&rs, size.width as i32, size.height as i32, &mut buf);
        let _ = buf.present();
        self.dirty = false;
    }
}

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = WindowAttributes::default()
            .with_title("br#tlyrics")
            .with_inner_size(LogicalSize::new(900.0, 760.0))
            .with_min_inner_size(LogicalSize::new(360.0, 360.0))
            .with_decorations(false);
        let attrs = WindowAttributesExtWayland::with_name(attrs, "brtlyrics", "brtlyrics");
        let attrs = WindowAttributesExtX11::with_name(attrs, "brtlyrics", "brtlyrics");

        let win = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create window"),
        );
        let ctx = SbContext::new(Arc::clone(&win)).expect("failed to create softbuffer context");
        let surface =
            SbSurface::new(&ctx, Arc::clone(&win)).expect("failed to create softbuffer surface");
        self._sb_ctx = Some(ctx);
        self.sb_surface = Some(surface);
        self.window = Some(win);
        self.dirty = true;
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: ()) {
        if let Some(snap) = self.backend.take_snapshot() {
            let now = Instant::now();
            self.live.apply_snapshot(snap);
            self.sync_demo_transition(now);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let now = Instant::now();
        match event {
            WindowEvent::CloseRequested => {
                self.backend.send(BackendCmd::Shutdown);
                event_loop.exit();
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(ref win) = self.window {
                    let wm_fs = win.fullscreen().is_some();
                    if wm_fs != self.is_fullscreen {
                        self.is_fullscreen = wm_fs;
                        if wm_fs {
                            self.hud_before_fs = self.hud_shown;
                            self.hud_manual_before_fs = self.hud_manual_hidden;
                            if !self.lang_open && !self.keys_open {
                                self.set_hud_shown(false, now);
                                self.hud_hide_at = None;
                            }
                        } else {
                            self.hud_manual_hidden = self.hud_manual_before_fs;
                            self.set_hud_shown(self.lang_open || self.keys_open || self.hud_before_fs, now);
                            if self.hud_shown && !self.hud_manual_hidden {
                                self.schedule_hud_hide(now);
                            }
                        }
                    }
                }
                self.dirty = true;
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.handle_key(&event, now);
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                let lp = position.to_logical::<f64>(scale);
                self.cursor_pos = Some((lp.x, lp.y));
                let dir = self.resize_direction(lp.x, lp.y);
                let icon = match dir {
                    Some(ResizeDirection::North | ResizeDirection::South) => CursorIcon::NsResize,
                    Some(ResizeDirection::East | ResizeDirection::West) => CursorIcon::EwResize,
                    Some(ResizeDirection::NorthWest | ResizeDirection::SouthEast) => CursorIcon::NwseResize,
                    Some(ResizeDirection::NorthEast | ResizeDirection::SouthWest) => CursorIcon::NeswResize,
                    None if self.renderer.hit_test(lp.x, lp.y).is_some() => CursorIcon::Pointer,
                    None => CursorIcon::Default,
                };
                if let Some(ref win) = self.window {
                    win.set_cursor(icon);
                }
                self.reveal_hud(now);
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor_pos = None;
                self.dirty = true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                self.reveal_hud(now);
                if let Some((x, y)) = self.cursor_pos {
                    if let Some(action) = self.renderer.hit_test(x, y) {
                        self.perform_action(action, now);
                    } else if let Some(dir) = self.resize_direction(x, y) {
                        if let Some(ref win) = self.window {
                            let _ = win.drag_resize_window(dir);
                        }
                    } else if !self.is_fullscreen
                        && !self.lang_open
                        && !self.keys_open
                        && let Some(ref win) = self.window
                    {
                        let _ = win.drag_window();
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.lang_open && !self.lang_filtered.is_empty() {
                    let lines = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y.round() as isize,
                        MouseScrollDelta::PixelDelta(p) => {
                            self.lang_wheel_px += p.y;
                            let step = (self.lang_wheel_px / 28.0).trunc() as isize;
                            self.lang_wheel_px -= step as f64 * 28.0;
                            step
                        }
                    };
                    if lines != 0 {
                        let max_scroll = self
                            .lang_filtered
                            .len()
                            .saturating_sub(self.renderer.lang_visible_rows.max(1));
                        let next = (self.lang_scroll as isize - lines).clamp(0, max_scroll as isize);
                        self.lang_scroll = next as usize;
                        self.dirty = true;
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                self.draw(now);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let wake_at = self.tick(now);
        if self.dirty
            && let Some(ref win) = self.window
        {
            win.request_redraw();
        }
        if let Some(t) = wake_at {
            event_loop.set_control_flow(ControlFlow::WaitUntil(t));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn main() {
    let event_loop = EventLoop::new().expect("failed to create event loop");
    let proxy = event_loop.create_proxy();
    let backend = BackendHandle::spawn(proxy);
    let mut app = App::new(backend);
    event_loop.run_app(&mut app).expect("event loop failed");
}
