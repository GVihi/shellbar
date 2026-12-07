//! The network flyout scene, in the same Neon style as the other popups: what we are connected
//! to, the Wi-Fi networks in range, and a link to the Windows network settings.

use crate::appbar::Edge;
use crate::geom::Rect;
use crate::gfx::Canvas;
use crate::network::Unavailable;
use crate::network_logic::{self, Status, Wifi};
use crate::render_menu;
use crate::theme::{self, mix};

/// Where the parts are, in content coordinates. Drawing and hit testing both use this.
#[derive(Clone, Copy)]
pub struct Areas {
    pub header: Rect,
    pub list: Rect,
    pub button: Rect,
}

impl Areas {
    pub fn compute(width: f32, scale: f32) -> Areas {
        let s = scale;
        let left = theme::FLYOUT_PAD * s;
        let right = width - left;
        let top = theme::NETWORK_HEADER * s;
        let list = Rect::new(
            left,
            top,
            right,
            top + theme::NETWORK_ROWS as f32 * theme::NETWORK_ROW * s,
        );
        Areas {
            header: Rect::new(left, 8.0 * s, right, top - 6.0 * s),
            list,
            button: Rect::new(left, list.b + 10.0 * s, right, list.b + 38.0 * s),
        }
    }

    pub fn height(scale: f32) -> f32 {
        Areas::compute(100.0, scale).button.b + 12.0 * scale
    }
}

pub struct Scene<'a> {
    pub scale: f32,
    pub width: f32,
    pub full_h: f32,
    pub offset: f32,
    pub edge: Edge,
    pub status: &'a Status,
    pub networks: &'a Result<Vec<Wifi>, Unavailable>,
    pub scroll: f32,
    /// The highlighted row (hovered or chosen with the keys).
    pub focus: Option<usize>,
    /// The network being connected to, and whether that has taken too long.
    pub pending: Option<(&'a str, bool)>,
    pub button_glow: f32,
}

pub unsafe fn draw(cv: &Canvas<'_>, sc: &Scene<'_>) {
    let s = sc.scale;
    cv.clear(theme::BG);
    let panel = Rect::new(0.0, 0.0, sc.width, sc.full_h).shifted(sc.offset);
    render_menu::draw_scanlines(cv, panel);
    render_menu::draw_frame(cv, sc.edge, s, panel);

    let areas = Areas::compute(sc.width, s);
    let header = areas.header.shifted(sc.offset);
    let line = Rect::new(header.l, header.t, header.r, header.t + 16.0 * s);
    let accent = if sc.status.internet {
        theme::CYAN
    } else {
        theme::MAGENTA
    };
    cv.text(sc.status.summary(), &cv.fonts.tag, line, accent, 1.0);
    if sc.status.link.is_some() {
        let name = Rect::new(header.l, line.b + 2.0 * s, header.r, header.b);
        cv.text(&sc.status.name, &cv.fonts.title, name, theme::TEXT, 1.0);
    }
    let y = header.b + 3.0 * s;
    cv.line(header.l, y, header.r, y, s, theme::BORDER, 1.0);
    cv.line(
        header.l,
        y,
        header.l + 36.0 * s,
        y,
        1.5 * s,
        theme::CYAN,
        1.0,
    );

    let list = areas.list.shifted(sc.offset);
    match sc.networks {
        Ok(networks) if !networks.is_empty() => draw_rows(cv, sc, list, networks),
        other => {
            let message = match other {
                Ok(_) => "NO NETWORKS FOUND",
                Err(Unavailable::NoAdapter) => "NO WI-FI ADAPTER",
                Err(Unavailable::NeedsLocation) => "LOCATION ACCESS NEEDED FOR WI-FI",
                Err(Unavailable::Failed) => "COULD NOT LIST NETWORKS",
            };
            cv.text(message, &cv.fonts.tag_center, list, theme::TEXT_DIM, 1.0);
        }
    }

    let label = if matches!(sc.networks, Err(Unavailable::NeedsLocation)) {
        "LOCATION SETTINGS"
    } else {
        "NETWORK SETTINGS"
    };
    let button = areas.button.shifted(sc.offset);
    let cut = theme::CUT * 0.7 * s;
    if let Some(shape) = cv.chamfer(button, cut, cut) {
        let lit = sc.button_glow;
        cv.fill_geo(&shape, mix(theme::TRACK, theme::PANEL_HI, lit), 1.0);
        cv.glow_geo(&shape, theme::CYAN, 0.5 * lit, s);
        cv.stroke_geo(&shape, mix(theme::BORDER, theme::CYAN, lit), 1.0, s);
    }
    cv.text(
        label,
        &cv.fonts.tag_center,
        button,
        mix(theme::TEXT_MID, theme::CYAN, sc.button_glow),
        1.0,
    );
}

unsafe fn draw_rows(cv: &Canvas<'_>, sc: &Scene<'_>, list: Rect, networks: &[Wifi]) {
    let s = sc.scale;
    let row_h = theme::NETWORK_ROW * s;
    cv.push_clip(list);
    for (index, network) in networks.iter().enumerate() {
        let top = list.t + index as f32 * row_h - sc.scroll;
        let row = Rect::new(list.l, top, list.r, top + row_h);
        if row.b < list.t || row.t > list.b {
            continue;
        }
        let focused = sc.focus == Some(index);
        if focused {
            let bar = Rect::new(row.l, row.t + s, row.r, row.b - s);
            render_menu::draw_highlight_bar(cv, bar, theme::CYAN, 1.0);
        }
        draw_signal(cv, row, network, s);

        let (tag, color) = match sc.pending {
            Some((name, false)) if name == network.name => ("CONNECTING", theme::YELLOW),
            Some((name, true)) if name == network.name => ("FAILED", theme::MAGENTA),
            _ if network.connected => ("CONNECTED", theme::CYAN),
            _ if network.profile.is_some() => ("SAVED", theme::TEXT_DIM),
            _ if network.secured => ("LOCKED", theme::TEXT_DIM),
            _ => ("OPEN", theme::TEXT_DIM),
        };
        let name = Rect::new(row.l + 36.0 * s, row.t, row.r - 78.0 * s, row.b);
        let text = if focused || network.connected {
            theme::TEXT
        } else {
            theme::TEXT_MID
        };
        cv.text(&network.name, &cv.fonts.title, name, text, 1.0);
        let tag_area = Rect::new(row.r - 76.0 * s, row.t, row.r - 4.0 * s, row.b);
        cv.text(tag, &cv.fonts.tag_center, tag_area, color, 1.0);
    }
    cv.pop_clip();
}

/// Four rising bars.
unsafe fn draw_signal(cv: &Canvas<'_>, row: Rect, network: &Wifi, s: f32) {
    let lit = network_logic::bars(network.signal);
    let base = (row.t + row.b) / 2.0 + 7.0 * s;
    for bar in 0..4 {
        let x = row.l + 9.0 * s + bar as f32 * 5.0 * s;
        let height = (5.0 + 3.0 * bar as f32) * s;
        let color = if bar < lit {
            theme::CYAN
        } else {
            theme::BORDER
        };
        cv.fill_rect(Rect::new(x, base - height, x + 3.0 * s, base), color, 1.0);
    }
}
