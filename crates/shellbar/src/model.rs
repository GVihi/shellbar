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
use crate::entry::App;
use crate::geom::Rect;
use crate::network_logic::Status;
use crate::pin_match::window_matches;
use crate::stats::Stats;
use crate::tasks::Task;
use crate::theme;
use crate::volume_logic::Volume;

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
    Volume,
    Network,
    Clock,
    /// A task button, by `Slot::id`. (Not by window: a pinned button has no window while its app
    /// is not running.)
    Slot(u64),
}

/// A pinned app as the model needs it: what to show and launch, and how to recognise its windows.
#[derive(Clone, Debug, PartialEq)]
pub struct PinSpec {
    pub app: App,
    /// The exe the pin launches, in `pin_match::normalize_path` form, when its id is a path.
    pub exe: Option<String>,
}

/// What a click on a button should do.
pub enum SlotAction {
    /// Focus / minimise / restore this window.
    Window(HWND),
    /// A pinned app that is not running: start it.
    Launch(App),
    Nothing,
}

pub struct Slot {
    /// Stable identity of the button (windows come and go, pinned buttons stay).
    pub id: u64,
    /// The window this button shows. Null for a pinned app that is not running.
    pub hwnd: HWND,
    pub title: String,
    pub icon: Option<HICON>,
    /// Set for buttons of pinned apps: they keep their place at the left and stay when the
    /// window closes.
    pub pin: Option<App>,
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
    fn new(id: u64, task: &Task, pin: Option<App>) -> Slot {
        Slot {
            id,
            hwnd: task.hwnd,
            title: task.title.clone(),
            icon: task.icon,
            pin,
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

    /// A button for a pinned app that is not running.
    fn pinned(id: u64, app: &App) -> Slot {
        Slot {
            id,
            hwnd: HWND::default(),
            title: app.name.clone(),
            icon: None,
            pin: Some(app.clone()),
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

    /// Does this button currently show a window?
    pub fn has_window(&self) -> bool {
        !self.hwnd.0.is_null()
    }

    /// A pinned app that is not running: shown as a small icon-only button.
    pub fn is_compact(&self) -> bool {
        self.pin.is_some() && !self.has_window()
    }

    /// The window is gone but the pin stays: back to a plain launcher button.
    fn release_window(&mut self) {
        self.hwnd = HWND::default();
        self.icon = None;
        self.flash = false;
        if let Some(app) = &self.pin {
            self.title.clone_from(&app.name);
        }
    }

    fn take_window(&mut self, task: &Task) {
        self.hwnd = task.hwnd;
        self.title.clone_from(&task.title);
        self.icon = task.icon;
        self.alive = true;
    }
}

/// Where everything sits for a given bar size. Cheap to compute, so it is rebuilt per frame.
pub struct Layout {
    pub scale: f32,
    pub top: f32,
    pub bottom: f32,
    pub menu: Rect,
    pub clock: Rect,
    pub volume: Rect,
    pub network: Rect,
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

        // The volume chip sits next to the clock.
        let volume = Rect::new(
            clock.l - gap - theme::VOLUME_WIDTH * s,
            top,
            clock.l - gap,
            bottom,
        );

        // Then the network chip.
        let network = Rect::new(
            volume.l - gap - theme::NETWORK_WIDTH * s,
            top,
            volume.l - gap,
            bottom,
        );

        // Stat chips sit left of the network chip; build right-to-left, then restore reading order.
        let kinds: &[Chip] = if has_battery {
            &[Chip::Cpu, Chip::Ram, Chip::Bat]
        } else {
            &[Chip::Cpu, Chip::Ram]
        };
        let mut right = network.l - gap;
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
            volume,
            network,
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
    /// The system volume; `None` when there is no output device.
    pub volume: Option<Volume>,
    pub volume_hover: f32,
    pub network: Status,
    pub network_hover: f32,
    pub clock_hover: f32,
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
    /// Source of `Slot::id`.
    next_slot_id: u64,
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
            volume: None,
            volume_hover: 0.0,
            network: Status::default(),
            network_hover: 0.0,
            clock_hover: 0.0,
            cpu: 0.0,
            ram: 0.0,
            bat: 0.0,
            menu_hover: 0.0,
            stats_hover: 0.0,
            time: 0.0,
            intro: 0.0,
            scan: -1.0,
            next_scan: 1.0,
            next_slot_id: 1,
            dirty: true,
        }
    }

    fn new_slot_id(&mut self) -> u64 {
        let id = self.next_slot_id;
        self.next_slot_id += 1;
        id
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi;
        self.dirty = true;
    }

    /// Reconcile the button list with the current set of windows and pinned apps. Returns `true`
    /// if anything visible changed (so the caller knows to animate/redraw).
    pub fn sync(&mut self, tasks: &[Task], foreground: HWND, pins: &[PinSpec]) -> bool {
        let mut changed = self.foreground != foreground;
        self.foreground = foreground;

        // Windows first: update the buttons that have one. A pinned button whose window went
        // away stays as a launcher; any other button shrinks away.
        for slot in &mut self.slots {
            if !slot.has_window() {
                continue;
            }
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
                    if slot.pin.is_some() {
                        slot.release_window();
                        changed = true;
                    } else if slot.alive {
                        slot.alive = false;
                        changed = true;
                    }
                }
            }
            if slot.has_window() && slot.hwnd == foreground && slot.flash {
                slot.flash = false;
                changed = true;
            }
        }

        // Then the pins, which may claim windows that already have a plain button.
        changed |= self.sync_pins(tasks, pins);

        // Every remaining window without a button gets one at the end.
        for task in tasks {
            if !self.slots.iter().any(|slot| slot.hwnd == task.hwnd) {
                let id = self.new_slot_id();
                self.slots.push(Slot::new(id, task, None));
                changed = true;
            }
        }

        if changed {
            self.dirty = true;
        }
        changed
    }

    /// Make the pinned buttons match `pins`: one per pin, at the left, in pin order, each showing
    /// its app's window when it has one. Returns `true` if anything changed.
    fn sync_pins(&mut self, tasks: &[Task], pins: &[PinSpec]) -> bool {
        let mut changed = false;

        // Unpinned: the button becomes a plain window button, or goes away if nothing runs.
        for slot in &mut self.slots {
            let Some(app) = &slot.pin else {
                continue;
            };
            if !pins.iter().any(|pin| pin.app.id == app.id) {
                slot.pin = None;
                if !slot.has_window() {
                    slot.alive = false;
                }
                changed = true;
            }
        }

        for spec in pins {
            let existing = self
                .slots
                .iter()
                .position(|slot| slot.pin.as_ref().is_some_and(|app| app.id == spec.app.id));
            let window = self.window_for_pin(spec, tasks);

            match (existing, window) {
                // A pinned app that has no window yet and now has one: its button adopts it.
                (Some(index), Some(task)) if !self.slots[index].has_window() => {
                    self.adopt_window(index, task);
                    changed = true;
                }
                (Some(_), _) => {}
                // Newly pinned while already running: the window's button becomes the pin.
                (None, Some(task)) => {
                    match self.slots.iter().position(|slot| slot.hwnd == task.hwnd) {
                        Some(index) => {
                            self.slots[index].pin = Some(spec.app.clone());
                            self.slots[index].alive = true;
                        }
                        None => {
                            let id = self.new_slot_id();
                            self.slots.push(Slot::new(id, task, Some(spec.app.clone())));
                        }
                    }
                    changed = true;
                }
                // Newly pinned and not running: a launcher button.
                (None, None) => {
                    let id = self.new_slot_id();
                    self.slots.push(Slot::pinned(id, &spec.app));
                    changed = true;
                }
            }
        }

        if changed {
            // Pinned buttons first, in pin order; everything else keeps its relative order.
            self.slots.sort_by_key(|slot| {
                slot.pin
                    .as_ref()
                    .and_then(|app| pins.iter().position(|pin| pin.app.id == app.id))
                    .unwrap_or(usize::MAX)
            });
        }
        changed
    }

    /// The window a pin should show: the first (topmost) window that matches it and is not
    /// already shown by another pinned button.
    fn window_for_pin<'a>(&self, spec: &PinSpec, tasks: &'a [Task]) -> Option<&'a Task> {
        tasks.iter().find(|task| {
            window_matches(
                &spec.app.id,
                spec.exe.as_deref(),
                task.aumid.as_deref(),
                task.exe.as_deref(),
            ) && !self
                .slots
                .iter()
                .any(|slot| slot.pin.is_some() && slot.hwnd == task.hwnd)
        })
    }

    /// Show `task` on the pinned button `index`. If a plain button already showed that window,
    /// it is dropped: the pinned one takes over.
    fn adopt_window(&mut self, index: usize, task: &Task) {
        let mut index = index;
        if let Some(other) = self.slots.iter().position(|slot| slot.hwnd == task.hwnd) {
            self.slots.remove(other);
            if other < index {
                index -= 1;
            }
        }
        self.slots[index].take_window(task);
    }

    /// An app started or stopped flashing for attention.
    pub fn set_flash(&mut self, hwnd: HWND, on: bool) {
        if hwnd.0.is_null() {
            return;
        }
        for slot in &mut self.slots {
            if slot.hwnd == hwnd && slot.alive {
                slot.flash = on && hwnd != self.foreground;
            }
        }
    }

    /// What clicking the button with this id should do.
    pub fn slot_action(&self, id: u64) -> SlotAction {
        let Some(slot) = self.slots.iter().find(|slot| slot.id == id && slot.alive) else {
            return SlotAction::Nothing;
        };
        if slot.has_window() {
            SlotAction::Window(slot.hwnd)
        } else if let Some(app) = &slot.pin {
            SlotAction::Launch(app.clone())
        } else {
            SlotAction::Nothing
        }
    }

    /// Work out where every button should be. The springs in each slot then animate towards it.
    fn retarget(&mut self, layout: &Layout) {
        let s = layout.scale;
        let gap = theme::GAP * s;
        // Pinned apps that are not running are small icon-only buttons; every other button
        // shares what is left, so a pinned button grows into a full one when its app starts.
        let compact_width = theme::PINNED_WIDTH * s;
        let alive = self.slots.iter().filter(|slot| slot.alive).count();
        let compact = self
            .slots
            .iter()
            .filter(|slot| slot.alive && slot.is_compact())
            .count();
        let full = alive - compact;

        let width = if full == 0 {
            0.0
        } else {
            let available = (layout.tasks_right
                - layout.tasks_left
                - gap * (alive as f32 - 1.0)
                - compact_width * compact as f32)
                .max(0.0);
            (available / full as f32).clamp(theme::TASK_MIN_WIDTH * s, theme::TASK_MAX_WIDTH * s)
        };

        let mut x = layout.tasks_left;
        for slot in &mut self.slots {
            if slot.fresh {
                // A new button appears in place and grows, rather than flying in from the side.
                slot.x.snap(x);
                slot.w.snap(0.0);
                slot.fresh = false;
            }
            let target = if !slot.alive {
                0.0
            } else if slot.is_compact() {
                compact_width
            } else {
                width
            };
            slot.x.target = x;
            slot.w.target = target;
            slot.appear.target = if slot.alive { 1.0 } else { 0.0 };
            if slot.alive {
                x += target + gap;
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

            let hover = if self.hover == Hit::Slot(slot.id) {
                1.0
            } else {
                0.0
            };
            busy |= approach(&mut slot.hover, hover, 14.0, dt);

            let active = if slot.alive && slot.has_window() && slot.hwnd == self.foreground {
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
        let volume = if self.hover == Hit::Volume { 1.0 } else { 0.0 };
        busy |= approach(&mut self.volume_hover, volume, 14.0, dt);
        let network = if self.hover == Hit::Network { 1.0 } else { 0.0 };
        busy |= approach(&mut self.network_hover, network, 14.0, dt);
        let clock = if self.hover == Hit::Clock { 1.0 } else { 0.0 };
        busy |= approach(&mut self.clock_hover, clock, 14.0, dt);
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
        if layout.clock.contains(x, y) {
            return Hit::Clock;
        }
        if layout.volume.contains(x, y) {
            return Hit::Volume;
        }
        if layout.network.contains(x, y) {
            return Hit::Network;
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
                    return Hit::Slot(slot.id);
                }
            }
        }
        Hit::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hwnd(n: usize) -> HWND {
        HWND(n as *mut std::ffi::c_void)
    }

    fn task(n: usize, title: &str, aumid: &str) -> Task {
        Task {
            hwnd: hwnd(n),
            title: title.to_string(),
            icon: None,
            aumid: Some(aumid.to_string()),
            exe: None,
        }
    }

    fn pin(id: &str, name: &str) -> PinSpec {
        PinSpec {
            app: App {
                name: name.to_string(),
                id: id.to_string(),
            },
            exe: None,
        }
    }

    /// (pin id or "-", has window, alive) for every slot, in display order.
    fn shape(model: &Model) -> Vec<(String, bool, bool)> {
        model
            .slots
            .iter()
            .map(|slot| {
                (
                    slot.pin
                        .as_ref()
                        .map_or("-".to_string(), |app| app.id.clone()),
                    slot.has_window(),
                    slot.alive,
                )
            })
            .collect()
    }

    fn row(id: &str, window: bool, alive: bool) -> (String, bool, bool) {
        (id.to_string(), window, alive)
    }

    #[test]
    fn pinned_app_without_window_gets_a_compact_launcher() {
        let mut model = Model::new(96);
        assert!(model.sync(&[], HWND::default(), &[pin("a", "App A")]));
        assert_eq!(shape(&model), [row("a", false, true)]);
        assert!(model.slots[0].is_compact());
        assert_eq!(model.slots[0].title, "App A");
    }

    #[test]
    fn pinned_launcher_adopts_its_window_when_the_app_starts() {
        let mut model = Model::new(96);
        let pins = [pin("a", "App A")];
        model.sync(&[], HWND::default(), &pins);
        let id = model.slots[0].id;

        model.sync(&[task(1, "Doc", "a")], HWND::default(), &pins);
        assert_eq!(shape(&model), [row("a", true, true)]);
        assert_eq!(model.slots[0].id, id, "the button keeps its identity");
        assert_eq!(model.slots[0].title, "Doc");
        assert!(!model.slots[0].is_compact());
    }

    #[test]
    fn closing_the_window_keeps_the_pin_but_not_a_plain_button() {
        let mut model = Model::new(96);
        let pins = [pin("a", "App A")];
        let open = [task(1, "Doc", "a"), task(2, "Other", "zzz")];
        model.sync(&open, HWND::default(), &pins);
        assert_eq!(shape(&model), [row("a", true, true), row("-", true, true)]);

        model.sync(&[], HWND::default(), &pins);
        assert_eq!(
            shape(&model),
            [row("a", false, true), row("-", true, false)]
        );
        assert_eq!(model.slots[0].title, "App A");
        assert!(model.slots[0].is_compact());
    }

    #[test]
    fn pinning_a_running_app_converts_its_button_and_moves_it_first() {
        let mut model = Model::new(96);
        let open = [task(1, "One", "x"), task(2, "Two", "b")];
        model.sync(&open, HWND::default(), &[]);
        assert_eq!(shape(&model), [row("-", true, true), row("-", true, true)]);
        let two = model.slots[1].id;

        model.sync(&open, HWND::default(), &[pin("b", "App B")]);
        assert_eq!(shape(&model), [row("b", true, true), row("-", true, true)]);
        assert_eq!(model.slots[0].id, two, "converted, not duplicated");
    }

    #[test]
    fn pinned_buttons_follow_pin_order_before_plain_ones() {
        let mut model = Model::new(96);
        let open = [task(1, "Plain", "x")];
        let pins = [pin("a", "A"), pin("b", "B")];
        model.sync(&open, HWND::default(), &pins);
        assert_eq!(
            shape(&model),
            [
                row("a", false, true),
                row("b", false, true),
                row("-", true, true)
            ]
        );
    }

    #[test]
    fn unpinning_keeps_a_running_button_and_drops_a_launcher() {
        let mut model = Model::new(96);
        let pins = [pin("a", "A"), pin("b", "B")];
        model.sync(&[task(1, "Doc", "a")], HWND::default(), &pins);
        assert_eq!(shape(&model), [row("a", true, true), row("b", false, true)]);

        model.sync(&[task(1, "Doc", "a")], HWND::default(), &[]);
        assert_eq!(
            shape(&model),
            [row("-", true, true), row("-", false, false)]
        );
    }

    #[test]
    fn a_second_window_of_a_pinned_app_gets_a_plain_button() {
        let mut model = Model::new(96);
        let pins = [pin("a", "A")];
        let open = [task(1, "First", "a"), task(2, "Second", "a")];
        model.sync(&open, HWND::default(), &pins);
        assert_eq!(shape(&model), [row("a", true, true), row("-", true, true)]);
        assert_eq!(
            model.slots[0].hwnd,
            hwnd(1),
            "topmost window goes to the pin"
        );
    }

    #[test]
    fn pin_takes_over_another_window_of_its_app_when_its_own_closes() {
        let mut model = Model::new(96);
        let pins = [pin("a", "A")];
        model.sync(
            &[task(1, "First", "a"), task(2, "Second", "a")],
            HWND::default(),
            &pins,
        );

        model.sync(&[task(2, "Second", "a")], HWND::default(), &pins);
        assert_eq!(shape(&model), [row("a", true, true)]);
        assert_eq!(model.slots[0].hwnd, hwnd(2));
    }

    #[test]
    fn click_actions() {
        let mut model = Model::new(96);
        let pins = [pin("a", "A"), pin("b", "B")];
        model.sync(&[task(1, "Doc", "a")], HWND::default(), &pins);

        let running = model.slots[0].id;
        let launcher = model.slots[1].id;
        assert!(matches!(
            model.slot_action(running),
            SlotAction::Window(h) if h == hwnd(1)
        ));
        assert!(matches!(
            model.slot_action(launcher),
            SlotAction::Launch(app) if app.id == "b"
        ));
        assert!(matches!(model.slot_action(9999), SlotAction::Nothing));
    }

    #[test]
    fn a_launcher_is_never_the_focused_button() {
        let mut model = Model::new(96);
        model.sync(&[], HWND::default(), &[pin("a", "A")]);
        let layout = Layout::compute(1200.0, 44.0, 96, false);
        for _ in 0..30 {
            model.update(0.016, 0.0, &layout);
        }
        assert!(model.slots[0].active < 0.001);
    }

    #[test]
    fn a_launcher_stays_small_and_running_buttons_share_the_rest() {
        let mut model = Model::new(96);
        let pins = [pin("a", "A")];
        model.sync(&[task(1, "Doc", "x")], HWND::default(), &pins);
        let layout = Layout::compute(1200.0, 44.0, 96, false);
        for _ in 0..300 {
            model.update(0.016, 0.0, &layout);
        }
        assert!((model.slots[0].w.value - theme::PINNED_WIDTH).abs() < 0.5);
        assert!((model.slots[1].w.value - theme::TASK_MAX_WIDTH).abs() < 0.5);
    }
}
