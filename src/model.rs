//! What the bar *is*, independent of how it is drawn: the list of taskbar buttons (with stable
//! order), hover/focus state, system stats, and every animation value.
//!
//! **Stable order:** `slots` is persistent. A window keeps its slot for as long as it exists,
//! new windows are appended, and closed windows shrink away. Focusing a window never reorders
//! anything (the previous version rebuilt the list from the Z-order on every refresh, which
//! is what shuffled the buttons).

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::HICON;

use crate::anim::{approach, Spring};
use crate::geom::Rect;
use crate::stats::Stats;
use crate::tasks::Task;
use crate::theme;

/// How long the neon sweep along the bar edge takes, and how often it repeats.
const SCAN_SECONDS: f32 = 1.4;
const SCAN_INTERVAL: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chip {
    Cpu,
    Ram,
    Bat,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    None,
    Menu,
    Stats,
    Task(HWND),
}

pub struct Slot {
    pub hwnd: HWND,
    pub title: String,
    pub icon: Option<HICON>,
    pub x: Spring,
    pub w: Spring,
    /// 0 = invisible, 1 = fully shown. Used for fade/slide in and out.
    pub appear: Spring,
    pub hover: f32,
    pub active: f32,
    /// The app asked for attention (taskbar flashing).
    pub flash: bool,
    /// `false` while the button is animating out after its window went away.
    pub alive: bool,
    fresh: bool,
}

impl Slot {
    fn new(task: &Task) -> Slot {
        Slot {
            hwnd: task.hwnd,
            title: task.title.clone(),
            icon: task.icon,
            x: Spring::new(0.0),
            w: Spring::new(0.0),
            appear: Spring::new(0.0),
            hover: 0.0,
            active: 0.0,
            flash: false,
            alive: true,
            fresh: true,
        }
    }
}

/// Where everything sits for a given bar size. Cheap to compute, so it is rebuilt per frame.
pub struct Layout {
    pub scale: f32,
    pub top: f32,
    pub bottom: f32,
    pub menu: Rect,
    pub clock: Rect,
    pub chips: Vec<(Chip, Rect)>,
    pub tasks_left: f32,
    pub tasks_right: f32,
}

impl Layout {
    pub fn compute(width: f32, height: f32, dpi: u32, has_battery: bool) -> Layout {
        let s = dpi as f32 / 96.0;
        let margin = theme::MARGIN_X * s;
        let gap = theme::GAP * s;
        let top = theme::MARGIN_Y * s;
        let bottom = (height - theme::MARGIN_Y * s).max(top);

        let menu = Rect::new(margin, top, margin + theme::MENU_WIDTH * s, bottom);
        let clock = Rect::new(
            width - margin - theme::CLOCK_WIDTH * s,
            top,
            width - margin,
            bottom,
        );

        // Stat chips sit left of the clock; build right-to-left, then restore reading order.
        let kinds: &[Chip] = if has_battery {
            &[Chip::Cpu, Chip::Ram, Chip::Bat]
        } else {
            &[Chip::Cpu, Chip::Ram]
        };
        let mut right = clock.l - gap;
        let mut chips = Vec::with_capacity(kinds.len());
        for &kind in kinds.iter().rev() {
            let rect = Rect::new(right - theme::STAT_WIDTH * s, top, right, bottom);
            chips.push((kind, rect));
            right = rect.l - gap;
        }
        chips.reverse();

        Layout {
            scale: s,
            top,
            bottom,
            menu,
            clock,
            chips,
            tasks_left: menu.r + gap * 2.0,
            tasks_right: right - gap,
        }
    }
}

pub struct Model {
    pub dpi: u32,
    pub slots: Vec<Slot>,
    /// Root-owner window that currently has focus.
    pub foreground: HWND,
    pub hover: Hit,
    pub stats: Stats,
    /// Smoothed copies of the stats, so numbers and gauges glide instead of jumping.
    pub cpu: f32,
    pub ram: f32,
    pub bat: f32,
    pub menu_hover: f32,
    pub stats_hover: f32,
    /// Seconds since start (set by `update`).
    pub time: f32,
    /// Fade-in progress at startup, 0..1.
    pub intro: f32,
    /// Progress of the neon sweep, or -1 when idle.
    pub scan: f32,
    next_scan: f32,
    /// Button targets need recomputing (windows changed, bar resized, DPI changed...).
    pub dirty: bool,
}

impl Model {
    pub fn new(dpi: u32) -> Model {
        Model {
            dpi,
            slots: Vec::new(),
            foreground: HWND::default(),
            hover: Hit::None,
            stats: Stats::default(),
            cpu: 0.0,
            ram: 0.0,
            bat: 0.0,
            menu_hover: 0.0,
            stats_hover: 0.0,
            time: 0.0,
            intro: 0.0,
            scan: -1.0,
            next_scan: 1.0,
            dirty: true,
        }
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi;
        self.dirty = true;
    }

    /// Reconcile the button list with the current set of windows. Returns `true` if anything
    /// visible changed (so the caller knows to animate/redraw).
    pub fn sync(&mut self, tasks: &[Task], foreground: HWND) -> bool {
        let mut changed = self.foreground != foreground;
        self.foreground = foreground;

        for slot in &mut self.slots {
            match tasks.iter().find(|task| task.hwnd == slot.hwnd) {
                Some(task) => {
                    if !slot.alive {
                        slot.alive = true; // the window came back while its button was leaving
                        changed = true;
                    }
                    if slot.title != task.title {
                        slot.title.clone_from(&task.title);
                        changed = true;
                    }
                    if slot.icon != task.icon {
                        slot.icon = task.icon;
                        changed = true;
                    }
                }
                None => {
                    if slot.alive {
                        slot.alive = false;
                        changed = true;
                    }
                }
            }
            if slot.hwnd == foreground && slot.flash {
                slot.flash = false;
                changed = true;
            }
        }

        for task in tasks {
            if !self.slots.iter().any(|slot| slot.hwnd == task.hwnd) {
                self.slots.push(Slot::new(task));
                changed = true;
            }
        }

        if changed {
            self.dirty = true;
        }
        changed
    }

    /// An app started or stopped flashing for attention.
    pub fn set_flash(&mut self, hwnd: HWND, on: bool) {
        for slot in &mut self.slots {
            if slot.hwnd == hwnd && slot.alive {
                slot.flash = on && hwnd != self.foreground;
            }
        }
    }

    /// Work out where every button should be. The springs in each slot then animate towards it.
    fn retarget(&mut self, layout: &Layout) {
        let s = layout.scale;
        let gap = theme::GAP * s;
        let alive = self.slots.iter().filter(|slot| slot.alive).count();

        let width = if alive == 0 {
            0.0
        } else {
            let available =
                (layout.tasks_right - layout.tasks_left - gap * (alive as f32 - 1.0)).max(0.0);
            (available / alive as f32).clamp(theme::TASK_MIN_WIDTH * s, theme::TASK_MAX_WIDTH * s)
        };

        let mut x = layout.tasks_left;
        for slot in &mut self.slots {
            if slot.fresh {
                // A new button appears in place and grows, rather than flying in from the side.
                slot.x.snap(x);
                slot.w.snap(0.0);
                slot.fresh = false;
            }
            slot.x.target = x;
            slot.w.target = if slot.alive { width } else { 0.0 };
            slot.appear.target = if slot.alive { 1.0 } else { 0.0 };
            if slot.alive {
                x += width + gap;
            }
        }
    }

    /// Advance all animations by `dt` seconds. Returns `true` while something is still moving,
    /// i.e. while another frame is needed.
    pub fn update(&mut self, dt: f32, now: f32, layout: &Layout) -> bool {
        if self.dirty {
            self.retarget(layout);
            self.dirty = false;
        }
        self.time = now;
        let mut busy = false;

        busy |= approach(&mut self.intro, 1.0, 3.0, dt);

        for slot in &mut self.slots {
            slot.x.update(dt);
            slot.w.update(dt);
            slot.appear.update(dt);
            busy |= !(slot.x.settled(0.1) && slot.w.settled(0.1) && slot.appear.settled(0.002));

            let hover = if self.hover == Hit::Task(slot.hwnd) {
                1.0
            } else {
                0.0
            };
            busy |= approach(&mut slot.hover, hover, 14.0, dt);

            let active = if slot.alive && slot.hwnd == self.foreground {
                1.0
            } else {
                0.0
            };
            busy |= approach(&mut slot.active, active, 10.0, dt);

            if slot.flash {
                busy = true; // the pulse needs continuous frames
            }
        }
        self.slots
            .retain(|slot| slot.alive || slot.appear.value > 0.01 || slot.w.value > 0.5);

        let menu = if self.hover == Hit::Menu { 1.0 } else { 0.0 };
        let stats = if self.hover == Hit::Stats { 1.0 } else { 0.0 };
        busy |= approach(&mut self.menu_hover, menu, 14.0, dt);
        busy |= approach(&mut self.stats_hover, stats, 14.0, dt);

        let battery = self.stats.battery.map_or(0.0, |b| f32::from(b.percent));
        busy |= approach(&mut self.cpu, self.stats.cpu, 5.0, dt);
        busy |= approach(&mut self.ram, self.stats.ram, 5.0, dt);
        busy |= approach(&mut self.bat, battery, 5.0, dt);

        // Occasional neon sweep along the bar's edge. Idle in between, so no frames are spent.
        if self.scan >= 0.0 {
            self.scan += dt / SCAN_SECONDS;
            if self.scan >= 1.0 {
                self.scan = -1.0;
                self.next_scan = now + SCAN_INTERVAL;
            }
            busy = true;
        } else if now >= self.next_scan {
            self.scan = 0.0;
            busy = true;
        }

        busy
    }

    pub fn slot_rect(&self, slot: &Slot, layout: &Layout) -> Rect {
        Rect::new(
            slot.x.value,
            layout.top,
            slot.x.value + slot.w.value,
            layout.bottom,
        )
    }

    pub fn hit_test(&self, layout: &Layout, x: f32, y: f32) -> Hit {
        if layout.menu.contains(x, y) {
            return Hit::Menu;
        }
        if layout.chips.iter().any(|(_, rect)| rect.contains(x, y)) {
            return Hit::Stats;
        }
        if x >= layout.tasks_left && x < layout.tasks_right {
            for slot in &self.slots {
                if slot.alive
                    && slot.appear.value > 0.4
                    && self.slot_rect(slot, layout).contains(x, y)
                {
                    return Hit::Task(slot.hwnd);
                }
            }
        }
        Hit::None
    }
}
