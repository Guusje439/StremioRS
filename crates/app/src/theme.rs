//! System theme + accent color detection for WinUI 3.
//!
//! The effective light/dark mode is decided in `ui::render_state` from the user's
//! `ThemePreference` (System/Light/Dark) combined with the system mode tracked here.
//! Custom palette colors are mapped through `ui::map_color`, which reads `is_light()`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::UI::ViewManagement::{UIColorType, UISettings};

const FALLBACK_ACCENT: u32 = 0xFF_7B_5B_F5; // Stremio purple

static SYSTEM_LIGHT: AtomicBool = AtomicBool::new(false);
static EFFECTIVE_LIGHT: AtomicBool = AtomicBool::new(false);
static ACCENT: AtomicU32 = AtomicU32::new(FALLBACK_ACCENT);
static REV: AtomicU32 = AtomicU32::new(1);

pub fn system_is_light() -> bool {
    SYSTEM_LIGHT.load(Ordering::SeqCst)
}

pub fn is_light() -> bool {
    EFFECTIVE_LIGHT.load(Ordering::SeqCst)
}

pub fn accent() -> u32 {
    ACCENT.load(Ordering::SeqCst)
}

pub fn accent_with_alpha(alpha: u32) -> u32 {
    (alpha << 24) | (accent() & 0x00FF_FFFF)
}

/// Monotonic counter bumped whenever the system mode/accent or the effective mode
/// changes. `render_state` compares it against its last-applied value to know when
/// brushes must be rebuilt.
pub fn rev() -> u32 {
    REV.load(Ordering::SeqCst)
}

pub fn set_effective_light(light: bool) {
    if EFFECTIVE_LIGHT.swap(light, Ordering::SeqCst) != light {
        REV.fetch_add(1, Ordering::SeqCst);
    }
}

fn color_to_u32(c: windows::UI::Color) -> u32 {
    ((c.A as u32) << 24) | ((c.R as u32) << 16) | ((c.G as u32) << 8) | (c.B as u32)
}

/// Re-reads the Windows system theme and accent color. Foreground is near-white in
/// dark mode and near-black in light mode, so its luminance identifies the mode.
/// Bumps `rev()` when anything changed so the UI rebuilds its brushes.
pub fn refresh_from_system() {
    let Ok(settings) = UISettings::new() else {
        return;
    };
    let mut changed = false;
    if let Ok(fg) = settings.GetColorValue(UIColorType::Foreground) {
        let luminance = 0.299 * fg.R as f64 + 0.587 * fg.G as f64 + 0.114 * fg.B as f64;
        let light = luminance < 128.0;
        if SYSTEM_LIGHT.swap(light, Ordering::SeqCst) != light {
            changed = true;
        }
    }
    if let Ok(accent) = settings.GetColorValue(UIColorType::Accent) {
        let value = color_to_u32(accent) | 0xFF00_0000;
        if ACCENT.swap(value, Ordering::SeqCst) != value {
            changed = true;
        }
    }
    if changed {
        REV.fetch_add(1, Ordering::SeqCst);
    }
}

pub fn ui_settings() -> Option<UISettings> {
    UISettings::new().ok()
}
