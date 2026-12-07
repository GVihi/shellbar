//! The volume flyout scene, in the same Neon style as the other popups: a header with the
//! percentage, a mute button beside a segmented slider, and a link to the Windows sound settings.

use crate::appbar::Edge;
use crate::geom::Rect;
use crate::gfx::Canvas;
use crate::render_menu;
use crate::theme::{self, mix};
use crate::volume_logic::Volume;

/// Where the controls are, in the flyout's content coordinates. Drawing and hit testing both use
/// this, so what is drawn is what can be clicked.
#[derive(Clone, Copy)]
pub struct Controls {
    pub header: Rect,
    pub mute: Rect,
    pub slider: Rect,
    pub settings: Rect,
}

impl Controls {
    pub fn compute(width: f32, scale: f32) -> Controls {
        let s = scale;
        let left = theme::FLYOUT_PAD * s;
        let right = width - left;
        let mute = Rect::new(left, 34.0 * s, left + 48.0 * s, 62.0 * s);
        Controls {
            header: Rect::new(left, 8.0 * s, right, 28.0 * s),
            mute,
            slider: Rect::new(mute.r + 12.0 * s, mute.t, right, mute.b),
            settings: Rect::new(left, 76.0 * s, right, 104.0 * s),
        }
    }
}

pub struct Scene {
    pub scale: f32,
    pub width: f32,
    pub full_h: f32,
    /// Vertical shift of the whole content while the window grows.
    pub offset: f32,
    pub edge: Edge,
    /// `None` when there is no output device.
    pub volume: Option<Volume>,
    /// The level the slider shows (smoothed).
    pub shown_level: f32,
    /// How lit the mute button, the slider and the settings link are.
    pub mute_glow: f32,
    pub slider_glow: f32,
    pub settings_glow: f32,
}

pub unsafe fn draw(cv: &Canvas<'_>, sc: &Scene) {
    let s = sc.scale;
    cv.clear(theme::BG);
    let panel = Rect::new(0.0, 0.0, sc.width, sc.full_h).shifted(sc.offset);
    render_menu::draw_scanlines(cv, panel);
    render_menu::draw_frame(cv, sc.edge, s, panel);

    let controls = Controls::compute(sc.width, s);
    let muted = sc.volume.is_some_and(|v| v.muted);

    let header = controls.header.shifted(sc.offset);
    let title = if sc.volume.is_some() {
        "VOLUME"
    } else {
        "NO OUTPUT DEVICE"
    };
    cv.text(title, &cv.fonts.tag, header, theme::TEXT_DIM, 1.0);
    if let Some(volume) = sc.volume {
        let color = if muted { theme::MAGENTA } else { theme::CYAN };
        cv.text(
            &format!("{}%", volume.percent()),
            &cv.fonts.value,
            header,
            color,
            1.0,
        );
    }

    let label = if muted { "MUTED" } else { "MUTE" };
    let lit = if muted { 1.0 } else { sc.mute_glow };
    let accent = if muted { theme::MAGENTA } else { theme::CYAN };
    button(cv, controls.mute.shifted(sc.offset), label, accent, lit);

    draw_slider(cv, sc, controls.slider.shifted(sc.offset), muted);

    button(
        cv,
        controls.settings.shifted(sc.offset),
        "SOUND SETTINGS",
        theme::CYAN,
        sc.settings_glow,
    );
}

pub unsafe fn button(
    cv: &Canvas<'_>,
    rect: Rect,
    label: &str,
    accent: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    lit: f32,
) {
    let s = cv.scale;
    let cut = theme::CUT * 0.7 * s;
    if let Some(shape) = cv.chamfer(rect, cut, cut) {
        cv.fill_geo(&shape, mix(theme::TRACK, theme::PANEL_HI, lit), 1.0);
        cv.glow_geo(&shape, accent, 0.5 * lit, s);
        cv.stroke_geo(&shape, mix(theme::BORDER, accent, lit), 1.0, s);
    }
    cv.text(
        label,
        &cv.fonts.tag_center,
        rect,
        mix(theme::TEXT_MID, accent, lit),
        1.0,
    );
}

/// Segments like the bar's gauges, with a bright handle at the current level.
unsafe fn draw_slider(cv: &Canvas<'_>, sc: &Scene, rect: Rect, muted: bool) {
    let s = sc.scale;
    let count = theme::VOLUME_SEGMENTS;
    let gap = 2.0 * s;
    let seg_w = ((rect.r - rect.l) - gap * (count as f32 - 1.0)) / count as f32;
    let middle = (rect.t + rect.b) / 2.0;
    let half = 5.0 * s;
    let color = if muted { theme::TEXT_DIM } else { theme::CYAN };
    let filled = sc.shown_level.clamp(0.0, 1.0) * count as f32;
    for i in 0..count {
        let x = rect.l + i as f32 * (seg_w + gap);
        let seg = Rect::new(x, middle - half, x + seg_w, middle + half);
        cv.fill_rect(seg, theme::TRACK, 1.0);
        let lit = (filled - i as f32).clamp(0.0, 1.0);
        if lit > 0.0 {
            cv.fill_rect(seg, color, lit);
        }
    }

    if sc.volume.is_some() {
        let x = rect.l + (rect.r - rect.l) * sc.shown_level.clamp(0.0, 1.0);
        let reach = half + (3.0 + 2.0 * sc.slider_glow) * s;
        cv.line(
            x,
            middle - reach,
            x,
            middle + reach,
            7.0 * s,
            color,
            0.15 + 0.15 * sc.slider_glow,
        );
        cv.line(
            x,
            middle - reach,
            x,
            middle + reach,
            2.0 * s,
            theme::TEXT,
            1.0,
        );
    }
}
