//! The "Neon" scene. Reads the `Model`, draws it through the `Canvas`. No state of its own.
//!
//! Building blocks of the look: near-black background with faint scanlines, chamfered (corner-cut)
//! panels, cyan/magenta/yellow neon accents with a soft glow, monospaced readouts, segmented
//! gauges, and an occasional light sweep along the bar's edge.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::anim::ease_out_cubic;
use crate::appbar::Edge;
use crate::apps;
use crate::geom::Rect;
use crate::gfx::Canvas;
use crate::model::{Chip, Layout, Model, Slot};
use crate::theme::{self, mix};

pub unsafe fn draw(
    cv: &Canvas<'_>,
    model: &Model,
    lay: &Layout,
    edge: Edge,
    width: f32,
    height: f32,
) {
    cv.clear(theme::BG);
    draw_scanlines(cv, width, height);
    draw_edge(cv, model, edge, width, height);
    draw_menu(cv, model, lay);
    draw_tasks(cv, model, lay, height);
    for (chip, rect) in &lay.chips {
        draw_stat(cv, model, *chip, *rect);
    }
    draw_network(cv, model, lay.network);
    draw_volume(cv, model, lay.volume);
    draw_clock(cv, lay.clock, model.clock_hover);
}

/// The network chip: how we are connected. Magenta without internet.
unsafe fn draw_network(cv: &Canvas<'_>, model: &Model, r: Rect) {
    let s = cv.scale;
    let color = if model.network.internet {
        theme::CYAN
    } else {
        theme::MAGENTA
    };
    chip_frame(cv, r, model.network_hover, color);

    let label = Rect::new(r.l, r.t + 3.0 * s, r.r, r.t + 15.0 * s);
    cv.text("NET", &cv.fonts.tag_center, label, theme::TEXT_DIM, 1.0);
    let row = Rect::new(r.l, r.t + 14.0 * s, r.r, r.b - 8.0 * s);
    cv.text(
        model.network.chip_text(),
        &cv.fonts.tag_center,
        row,
        color,
        1.0,
    );
    let y = r.b - 5.5 * s;
    let (x0, x1) = (r.l + 9.0 * s, r.r - 9.0 * s);
    let lit = if model.network.link.is_some() {
        color
    } else {
        theme::TRACK
    };
    cv.line(x0, y, x1, y, 2.0 * s, lit, 1.0);
}

/// The volume chip: percentage and a thin level line. Magenta while muted.
unsafe fn draw_volume(cv: &Canvas<'_>, model: &Model, r: Rect) {
    let s = cv.scale;
    let muted = model.volume.is_some_and(|v| v.muted);
    let color = if muted { theme::MAGENTA } else { theme::CYAN };
    chip_frame(cv, r, model.volume_hover, color);

    let pad = 9.0 * s;
    let label = Rect::new(r.l, r.t + 3.0 * s, r.r, r.t + 15.0 * s);
    let name = if muted { "MUTE" } else { "VOL" };
    cv.text(name, &cv.fonts.tag_center, label, theme::TEXT_DIM, 1.0);
    let value = match model.volume {
        Some(volume) => format!("{}%", volume.percent()),
        None => "--".to_string(),
    };
    let row = Rect::new(r.l + pad, r.t + 14.0 * s, r.r - pad, r.b - 8.0 * s);
    cv.text(&value, &cv.fonts.tag_center, row, color, 1.0);

    let y = r.b - 5.5 * s;
    let (x0, x1) = (r.l + pad, r.r - pad);
    cv.line(x0, y, x1, y, 2.0 * s, theme::TRACK, 1.0);
    if let Some(volume) = model.volume {
        let end = x0 + (x1 - x0) * volume.level.clamp(0.0, 1.0);
        let strength = if muted { 0.4 } else { 1.0 };
        cv.line(x0, y, end, y, 2.0 * s, color, strength);
    }
}

/// Very faint horizontal lines, like a CRT. Cheap and gives the flat background some texture.
unsafe fn draw_scanlines(cv: &Canvas<'_>, width: f32, height: f32) {
    let step = 3.0 * cv.scale;
    let mut y = step;
    while y < height {
        cv.line(0.0, y, width, y, 1.0, theme::CYAN, 0.025);
        y += step;
    }
}

/// The neon strip on the side of the bar that faces the desktop, plus the periodic light sweep.
unsafe fn draw_edge(cv: &Canvas<'_>, model: &Model, edge: Edge, width: f32, height: f32) {
    let s = cv.scale;
    let thickness = 2.0 * s;
    let glow = 5.0 * s;
    let (y0, y1) = match edge {
        Edge::Top => (height - thickness, height),
        Edge::Bottom => (0.0, thickness),
    };
    let (glow_top, glow_bottom) = match edge {
        Edge::Top => (y0 - glow, y1),
        Edge::Bottom => (y0, y1 + glow),
    };

    // At startup the line draws itself from left to right.
    let reveal = width * ease_out_cubic(model.intro);
    cv.fill_edge(
        Rect::new(0.0, glow_top, reveal, glow_bottom),
        0.0,
        width,
        0.13,
    );
    cv.fill_edge(Rect::new(0.0, y0, reveal, y1), 0.0, width, 0.95);

    if model.scan >= 0.0 {
        let center = -120.0 * s + (width + 240.0 * s) * model.scan;
        cv.fill_scan(
            Rect::new(0.0, glow_top, width, glow_bottom),
            center,
            110.0 * s,
            0.30,
        );
        cv.fill_scan(Rect::new(0.0, y0 - s, width, y1 + s), center, 70.0 * s, 1.0);
    }
}

unsafe fn draw_menu(cv: &Canvas<'_>, model: &Model, lay: &Layout) {
    let s = lay.scale;
    let hot = model.menu_hover;
    let r = lay.menu;
    if let Some(shape) = cv.chamfer(r, theme::CUT * s, theme::CUT * s) {
        cv.fill_geo(&shape, mix(theme::PANEL, theme::PANEL_HI, hot), 1.0);
        cv.glow_geo(&shape, theme::MAGENTA, 0.35 + 0.65 * hot, s);
        cv.stroke_geo(&shape, theme::MAGENTA, 0.6 + 0.4 * hot, s);
    }
    cv.text(
        ">_",
        &cv.fonts.logo,
        r,
        mix(theme::MAGENTA, theme::TEXT, hot * 0.5),
        1.0,
    );
}

unsafe fn draw_tasks(cv: &Canvas<'_>, model: &Model, lay: &Layout, height: f32) {
    // Buttons that don't fit are clipped instead of spilling over the stat chips.
    cv.push_clip(Rect::new(
        lay.tasks_left - 2.0 * lay.scale,
        0.0,
        lay.tasks_right,
        height,
    ));
    for slot in &model.slots {
        draw_slot(cv, model, lay, slot);
    }
    cv.pop_clip();
}

unsafe fn draw_slot(cv: &Canvas<'_>, model: &Model, lay: &Layout, slot: &Slot) {
    let s = lay.scale;
    let appear = slot.appear.value.clamp(0.0, 1.0);
    let width = slot.w.value;
    if appear < 0.01 || width < 2.0 {
        return;
    }

    // Buttons slide in from slightly below and fade; they do the reverse when leaving.
    let slide = (1.0 - appear) * 8.0 * s;
    let rect = Rect::new(
        slot.x.value,
        lay.top + slide,
        slot.x.value + width,
        lay.bottom + slide,
    );

    let hot = slot.active.max(slot.hover * 0.6);
    let flash = if slot.flash {
        0.5 + 0.5 * (model.time * 7.0).sin()
    } else {
        0.0
    };

    let cut = theme::CUT * s;
    if let Some(shape) = cv.chamfer(rect, cut, cut) {
        cv.fill_geo(&shape, mix(theme::PANEL, theme::PANEL_HI, hot), appear);
        cv.glow_geo(&shape, theme::CYAN, slot.active * appear, s);
        cv.glow_geo(&shape, theme::MAGENTA, flash * appear, s);

        let border = mix(
            mix(
                theme::BORDER,
                theme::CYAN,
                slot.active.max(slot.hover * 0.55),
            ),
            theme::MAGENTA,
            flash,
        );
        cv.stroke_geo(&shape, border, appear, s);
    }

    // Focused window: a bright bar that grows along the bottom edge.
    if slot.active > 0.01 {
        let y = rect.b - 1.5 * s;
        let x0 = rect.l + 6.0 * s;
        let x1 = x0 + (width - cut - 12.0 * s).max(0.0) * slot.active;
        cv.line(x0, y, x1, y, 5.0 * s, theme::CYAN, 0.22 * appear);
        cv.line(x0, y, x1, y, 2.0 * s, theme::CYAN, appear);
    }

    // Icon and title. Narrow buttons show just the icon, centred.
    let pad = 10.0 * s;
    let icon_size = theme::ICON_SIZE * s;
    let show_title = width > 70.0 * s;
    let mut text_left = rect.l + pad;
    // Pinned apps show their app icon (the same one as in the start menu) so the button looks
    // the same whether or not the app is running; it is dimmer while nothing is running.
    let app_icon = slot.pin.is_some();
    if app_icon || slot.icon.is_some() {
        let x = if show_title {
            rect.l + pad
        } else {
            rect.l + (width - icon_size) / 2.0
        };
        let y = rect.t + (rect.h() - icon_size) / 2.0;
        let dest = Rect::new(x, y, x + icon_size, y + icon_size);
        let rest = if slot.is_compact() { 0.55 } else { 0.72 };
        let opacity = appear * (rest + (1.0 - rest) * hot.max(slot.hover));

        let mut drawn = false;
        if let Some(app) = &slot.pin {
            let px = icon_size.round().max(16.0) as u32;
            drawn = cv.app_icon(&app.id, dest, opacity, || unsafe {
                apps::icon_bitmap(app, px)
            });
        }
        // Not loaded yet (or the app has none): fall back to the window's own icon, if any.
        if !drawn {
            if let Some(icon) = slot.icon {
                cv.icon(slot.hwnd, icon, dest, opacity);
            }
        }
        text_left = x + icon_size + 8.0 * s;
    }
    if show_title {
        let text_rect = Rect::new(text_left, rect.t, rect.r - pad - cut * 0.5, rect.b);
        let color = mix(theme::TEXT_MID, theme::TEXT, hot);
        cv.text(&slot.title, &cv.fonts.title, text_rect, color, appear);
    }
}

/// Green-free traffic light: cyan while fine, yellow when busy, magenta when critical.
fn load_color(percent: f32) -> D2D1_COLOR_F {
    if percent < 50.0 {
        theme::CYAN
    } else if percent < 80.0 {
        mix(theme::CYAN, theme::YELLOW, (percent - 50.0) / 30.0)
    } else {
        mix(theme::YELLOW, theme::MAGENTA, (percent - 80.0) / 20.0)
    }
}

unsafe fn chip_frame(cv: &Canvas<'_>, r: Rect, hot: f32, accent: D2D1_COLOR_F) {
    let s = cv.scale;
    let cut = theme::CUT * s * 0.8;
    if let Some(shape) = cv.chamfer(r, cut, cut) {
        cv.fill_geo(&shape, mix(theme::PANEL, theme::PANEL_HI, hot * 0.8), 1.0);
        cv.glow_geo(&shape, accent, hot * 0.6, s);
        cv.stroke_geo(&shape, mix(theme::BORDER, accent, hot * 0.7), 1.0, s);
    }
}

unsafe fn draw_stat(cv: &Canvas<'_>, model: &Model, chip: Chip, r: Rect) {
    let s = cv.scale;
    let (label, level) = match chip {
        Chip::Cpu => ("CPU", model.cpu),
        Chip::Ram => ("RAM", model.ram),
        Chip::Bat => {
            let charging = model.stats.battery.map_or(false, |b| b.charging);
            (if charging { "CHG" } else { "BAT" }, model.bat)
        }
    };
    // For battery, a LOW level is the alarming one.
    let color = match chip {
        Chip::Bat => load_color(100.0 - level),
        _ => load_color(level),
    };

    chip_frame(cv, r, model.stats_hover, color);

    let pad = 9.0 * s;
    let row = Rect::new(r.l + pad, r.t + 2.0 * s, r.r - pad, r.t + 21.0 * s);
    cv.text(label, &cv.fonts.tag, row, theme::TEXT_DIM, 1.0);
    cv.text(&format!("{:.0}%", level), &cv.fonts.value, row, color, 1.0);

    // Segmented gauge; the partially lit segment fades in, so it fills smoothly.
    let count = theme::SEGMENT_COUNT;
    let gap = 1.5 * s;
    let left = r.l + pad;
    let right = r.r - pad;
    let bottom = r.b - 8.0 * s;
    let top = bottom - 3.0 * s;
    let seg_w = ((right - left) - gap * (count as f32 - 1.0)) / count as f32;
    let filled = level.clamp(0.0, 100.0) / 100.0 * count as f32;
    for i in 0..count {
        let x = left + i as f32 * (seg_w + gap);
        let seg = Rect::new(x, top, x + seg_w, bottom);
        cv.fill_rect(seg, theme::TRACK, 1.0);
        let lit = (filled - i as f32).clamp(0.0, 1.0);
        if lit > 0.0 {
            cv.fill_rect(seg, color, lit);
        }
    }
}

unsafe fn draw_clock(cv: &Canvas<'_>, r: Rect, hover: f32) {
    const DAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
    let s = cv.scale;
    let now = GetLocalTime();

    chip_frame(cv, r, hover, theme::CYAN);

    let time = format!("{:02}:{:02}", now.wHour, now.wMinute);
    let date = format!(
        "{} {:02}.{:02}",
        DAYS[(now.wDayOfWeek % 7) as usize],
        now.wDay,
        now.wMonth
    );
    cv.text(
        &time,
        &cv.fonts.time,
        Rect::new(r.l, r.t + 1.0 * s, r.r, r.t + 22.0 * s),
        theme::TEXT,
        1.0,
    );
    cv.text(
        &date,
        &cv.fonts.tag_center,
        Rect::new(r.l, r.b - 17.0 * s, r.r, r.b - 7.0 * s),
        theme::TEXT_DIM,
        1.0,
    );

    // Seconds as a thin progress line along the bottom of the chip.
    let y = r.b - 4.5 * s;
    let x0 = r.l + 10.0 * s;
    let x1 = r.r - 10.0 * s;
    cv.line(x0, y, x1, y, 1.5 * s, theme::TRACK, 1.0);
    let progress = now.wSecond as f32 / 59.0;
    let end = x0 + (x1 - x0) * progress.clamp(0.0, 1.0);
    cv.line(x0, y, end, y, 4.0 * s, theme::MAGENTA, 0.2);
    cv.line(x0, y, end, y, 1.5 * s, theme::MAGENTA, 1.0);
}
