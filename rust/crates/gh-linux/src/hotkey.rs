//! Global hotkeys over X11: passive key/button grabs on the XWayland root window.
//!
//! Grabs are installed only while the game window has focus, so the game never sees a bound
//! key (the Windows backend's trigger suppression) and other apps keep theirs. XWayland only
//! receives input while an X11 window is focused, so hotkeys cannot fire from Wayland windows.
//!
//! shortcut: with suppression disabled (`hotkey_suppress_conflicts = false`) the key is still
//! swallowed while the game has focus, because a grab cannot pass it on without injecting input
//! (never done towards the game); observe via XInput2 raw events if pass-through is needed.

use crate::hotkey_parse::{KeySpec, Mods, Trigger, parse_trigger};
use gh_core::protocol::format_hotkey_display_name;
use std::collections::{BTreeMap, HashSet};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ButtonIndex, ChangeWindowAttributesAux, ConnectionExt as _, EventMask,
    GrabMode, ModMask, Window,
};
use x11rb::rust_connection::RustConnection;

pub type HotkeyCallback = Arc<dyn Fn() + Send + Sync>;
pub type ShouldSuppressFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Titles of the game window; grabs are active only while it has focus.
const GAME_WINDOW_TITLES: [&str; 2] = ["Genshin Impact", "原神"];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HookHealthSnapshot {
    pub is_running: bool,
    pub install_os_hooks: bool,
    pub kb_hook_active: bool,
    pub mouse_hook_active: bool,
    pub kb_events_seen: u64,
    pub last_kb_event_age_ms: Option<u64>,
    pub kb_rearm_count: u64,
    pub kb_try_read_skips: u64,
    pub dispatch_count: u64,
    pub dispatch_fallback_count: u64,
    pub suppress_triggers: bool,
    pub active_bindings_count: usize,
    pub lock_busy: bool,
}

struct Binding {
    hotkey_str: String,
    callback: HotkeyCallback,
    enabled: bool,
    suppress: Option<bool>,
}

#[derive(Default)]
struct Inner {
    bindings: BTreeMap<String, Binding>,
    order: Vec<String>,
    suppress_triggers: bool,
    running: bool,
}

#[derive(Default)]
struct Stats {
    kb_events: AtomicU64,
    dispatches: AtomicU64,
    kb_grabbed: AtomicBool,
    mouse_grabbed: AtomicBool,
    /// Set when bindings change, so the grab thread re-grabs.
    dirty: AtomicBool,
    stop: AtomicBool,
    last_kb_event: Mutex<Option<Instant>>,
}

pub struct UnifiedHotkeyManager {
    inner: Arc<Mutex<Inner>>,
    stats: Arc<Stats>,
    thread: Mutex<Option<JoinHandle<()>>>,
    install_os_hooks: bool,
}

impl UnifiedHotkeyManager {
    pub fn new(suppress_triggers: bool, should_suppress: Option<ShouldSuppressFn>) -> Self {
        Self::with_os_hooks(suppress_triggers, should_suppress, true)
    }

    pub fn with_os_hooks(
        suppress_triggers: bool,
        _should_suppress: Option<ShouldSuppressFn>,
        install_os_hooks: bool,
    ) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner { suppress_triggers, ..Inner::default() })),
            stats: Arc::default(),
            thread: Mutex::new(None),
            install_os_hooks,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn changed(&self) {
        self.stats.dirty.store(true, Ordering::Release);
    }

    pub fn register(
        &self,
        name: &str,
        hotkey_str: &str,
        callback: HotkeyCallback,
        enabled: bool,
        suppress_override: Option<bool>,
    ) {
        let mut g = self.lock();
        if !g.bindings.contains_key(name) {
            g.order.push(name.to_owned());
        }
        g.bindings.insert(
            name.to_owned(),
            Binding { hotkey_str: hotkey_str.trim().to_ascii_lowercase(), callback, enabled, suppress: suppress_override },
        );
        drop(g);
        self.changed();
    }

    pub fn start(&self) -> bool {
        self.lock().running = true;
        let mut thread = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        if self.install_os_hooks && thread.as_ref().is_none_or(JoinHandle::is_finished) {
            self.stats.stop.store(false, Ordering::Release);
            self.changed();
            let (inner, stats) = (Arc::clone(&self.inner), Arc::clone(&self.stats));
            *thread = std::thread::Builder::new()
                .name("gh-x11-hotkeys".to_owned())
                .spawn(move || grab_loop(&inner, &stats))
                .ok();
        }
        true
    }

    pub fn stop(&self) {
        self.lock().running = false;
        self.stats.stop.store(true, Ordering::Release);
        if let Some(handle) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }

    pub fn rearm_kb_hook_if_stale(&self, _max_idle: Duration) -> bool {
        false
    }

    pub fn health_snapshot(&self) -> HookHealthSnapshot {
        let g = self.lock();
        let last = *self.stats.last_kb_event.lock().unwrap_or_else(|e| e.into_inner());
        HookHealthSnapshot {
            is_running: g.running,
            install_os_hooks: self.install_os_hooks,
            kb_hook_active: self.stats.kb_grabbed.load(Ordering::Acquire),
            mouse_hook_active: self.stats.mouse_grabbed.load(Ordering::Acquire),
            kb_events_seen: self.stats.kb_events.load(Ordering::Relaxed),
            last_kb_event_age_ms: last.map(|t| t.elapsed().as_millis() as u64),
            kb_rearm_count: 0,
            kb_try_read_skips: 0,
            dispatch_count: self.stats.dispatches.load(Ordering::Relaxed),
            dispatch_fallback_count: 0,
            suppress_triggers: g.suppress_triggers,
            active_bindings_count: g.bindings.values().filter(|b| b.enabled).count(),
            lock_busy: false,
        }
    }

    pub fn set_enabled(&self, name: &str, enabled: bool) -> bool {
        let found = self.lock().bindings.get_mut(name).map(|b| b.enabled = enabled).is_some();
        self.changed();
        found
    }

    pub fn set_suppress_triggers(&self, enabled: bool) {
        self.lock().suppress_triggers = enabled;
    }

    pub fn set_should_suppress(&self, _callback: Option<ShouldSuppressFn>) {}

    /// Rejects hotkeys the parser does not understand, keeping the old binding (as on Windows).
    pub fn update_binding(&self, name: &str, new_hotkey_str: &str) -> bool {
        let clean = new_hotkey_str.trim().to_ascii_lowercase();
        if parse_trigger(&clean).is_none() {
            return false;
        }
        let found = self.lock().bindings.get_mut(name).map(|b| b.hotkey_str = clean).is_some();
        self.changed();
        found
    }

    pub fn update_hotkey(&self, new_hotkey_str: &str) -> bool {
        let target = {
            let g = self.lock();
            if g.bindings.contains_key("nav_mark") {
                Some("nav_mark".to_owned())
            } else {
                g.order.first().cloned()
            }
        };
        target.is_some_and(|name| self.update_binding(&name, new_hotkey_str))
    }

    pub fn get_display_name(&self, name: &str) -> String {
        let g = self.lock();
        g.bindings
            .get(name)
            .or_else(|| g.order.first().and_then(|n| g.bindings.get(n)))
            .map_or_else(|| "NONE".to_owned(), |b| format_hotkey_display_name(&b.hotkey_str))
    }

    pub fn get_hotkey_str(&self, name: &str) -> String {
        self.lock().bindings.get(name).map(|b| b.hotkey_str.clone()).unwrap_or_default()
    }

    pub fn is_kb_hook_active(&self) -> bool {
        self.stats.kb_grabbed.load(Ordering::Acquire)
    }

    pub fn is_mouse_hook_active(&self) -> bool {
        self.stats.mouse_grabbed.load(Ordering::Acquire)
    }

    pub fn binding_enabled(&self, name: &str) -> Option<bool> {
        self.lock().bindings.get(name).map(|b| b.enabled)
    }

    pub fn binding_suppress(&self, name: &str) -> Option<bool> {
        let g = self.lock();
        g.bindings.get(name).map(|b| b.suppress.unwrap_or(g.suppress_triggers))
    }
}

impl Drop for UnifiedHotkeyManager {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A grab as installed: what to match on and which binding it fires.
#[derive(Clone, PartialEq, Eq)]
struct Grab {
    name: String,
    key: Grabbed,
    mods: u16,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Grabbed {
    Key(u8),
    Button(u8),
}

/// Layout facts needed to turn triggers into X grabs.
struct Keymap {
    min_keycode: u8,
    per_keycode: usize,
    keysyms: Vec<u32>,
    alt_mask: u16,
    /// Lock-type modifiers (Caps Lock, Num Lock) that must not stop a hotkey from matching.
    ignored_masks: [u16; 4],
}

impl Keymap {
    fn load(conn: &RustConnection) -> Option<Self> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = conn.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
        let mods = conn.get_modifier_mapping().ok()?.reply().ok()?;
        let mut km = Self {
            min_keycode: min,
            per_keycode: usize::from(map.keysyms_per_keycode),
            keysyms: map.keysyms,
            alt_mask: u16::from(ModMask::M1),
            ignored_masks: [0; 4],
        };
        let per_mod = usize::from(mods.keycodes_per_modifier());
        let mask_of = |sym: u32| -> Option<u16> {
            mods.keycodes.chunks(per_mod.max(1)).position(|codes| {
                codes.iter().any(|&code| code != 0 && km.syms_of(code).contains(&sym))
            }).map(|i| 1 << i)
        };
        let alt = mask_of(0xffe9).or_else(|| mask_of(0xffea)).unwrap_or(km.alt_mask);
        let num = mask_of(0xff7f).unwrap_or(u16::from(ModMask::M2));
        let caps = u16::from(ModMask::LOCK);
        km.alt_mask = alt;
        km.ignored_masks = [0, caps, num, caps | num];
        Some(km)
    }

    fn syms_of(&self, keycode: u8) -> &[u32] {
        let start = usize::from(keycode.saturating_sub(self.min_keycode)) * self.per_keycode;
        self.keysyms.get(start..start + self.per_keycode).unwrap_or(&[])
    }

    /// First keycode producing `sym` without AltGr (the first two columns: plain and Shift).
    fn keycode_for(&self, sym: u32) -> Option<u8> {
        (0..self.keysyms.len() / self.per_keycode.max(1)).find_map(|i| {
            let code = self.min_keycode.checked_add(u8::try_from(i).ok()?)?;
            self.syms_of(code).iter().take(2).any(|&s| s == sym).then_some(code)
        })
    }

    fn mods_mask(&self, mods: Mods) -> u16 {
        let mut mask = 0;
        if mods.shift {
            mask |= u16::from(ModMask::SHIFT);
        }
        if mods.ctrl {
            mask |= u16::from(ModMask::CONTROL);
        }
        if mods.alt {
            mask |= self.alt_mask;
        }
        mask
    }

    fn relevant_mask(&self) -> u16 {
        u16::from(ModMask::SHIFT) | u16::from(ModMask::CONTROL) | self.alt_mask
    }

    fn grab_for(&self, name: &str, trigger: Trigger) -> Option<Grab> {
        let key = match trigger.key {
            KeySpec::Sym(sym) => Grabbed::Key(self.keycode_for(sym)?),
            KeySpec::Keycode(code) => Grabbed::Key(code),
            KeySpec::Button(button) => Grabbed::Button(button),
        };
        Some(Grab { name: name.to_owned(), key, mods: self.mods_mask(trigger.mods) })
    }
}

struct Atoms {
    active_window: Atom,
    net_wm_name: Atom,
    utf8_string: Atom,
}

fn grab_loop(inner: &Mutex<Inner>, stats: &Stats) {
    let Ok((conn, screen)) = x11rb::connect(None) else {
        tracing::warn!("[Hotkeys] No X11 display (XWayland); global hotkeys are unavailable");
        return;
    };
    let Some(root) = conn.setup().roots.get(screen).map(|s| s.root) else { return };
    let atom = |name: &[u8]| conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom);
    let (Some(active_window), Some(net_wm_name), Some(utf8_string), Some(mut keymap)) = (
        atom(b"_NET_ACTIVE_WINDOW"),
        atom(b"_NET_WM_NAME"),
        atom(b"UTF8_STRING"),
        Keymap::load(&conn),
    ) else {
        return;
    };
    let atoms = Atoms { active_window, net_wm_name, utf8_string };
    let aux = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    let _ = conn.change_window_attributes(root, &aux).map(|c| c.check());

    // Callbacks run off the X thread so a slow action never delays input handling.
    let (dispatch_tx, dispatch_rx) = mpsc::channel::<HotkeyCallback>();
    let dispatcher = std::thread::Builder::new()
        .name("gh-hotkey-dispatch".to_owned())
        .spawn(move || dispatch_rx.into_iter().for_each(|cb| cb()));

    let mut grabs: Vec<Grab> = Vec::new();
    let mut game_focused = is_game_focused(&conn, root, &atoms);
    let mut held: HashSet<Grabbed> = HashSet::new();
    let mut pending: Option<Event> = None;
    while !stats.stop.load(Ordering::Acquire) {
        if stats.dirty.swap(false, Ordering::AcqRel) || grabs.is_empty() == game_focused {
            let wanted = if game_focused { wanted_grabs(inner, &keymap) } else { Vec::new() };
            if wanted != grabs {
                set_grabs(&conn, root, &keymap, &grabs, &wanted, stats);
                grabs = wanted;
            }
        }
        while let Some(event) = pending.take().or_else(|| conn.poll_for_event().ok().flatten()) {
            match event {
                Event::PropertyNotify(e) if e.window == root && e.atom == atoms.active_window => {
                    game_focused = is_game_focused(&conn, root, &atoms);
                    held.clear();
                }
                Event::MappingNotify(_) => {
                    if let Some(km) = Keymap::load(&conn) {
                        keymap = km;
                    }
                    stats.dirty.store(true, Ordering::Release);
                }
                Event::KeyPress(e) => {
                    stats.kb_events.fetch_add(1, Ordering::Relaxed);
                    *stats.last_kb_event.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
                    let key = Grabbed::Key(e.detail);
                    // Held keys auto-repeat; fire once per physical press.
                    if held.insert(key) {
                        fire(inner, stats, &grabs, key, u16::from(e.state) & keymap.relevant_mask(), &dispatch_tx);
                    }
                }
                Event::KeyRelease(e) => {
                    // X auto-repeat sends release+press with the same timestamp: not a real release.
                    let next = conn.poll_for_event().ok().flatten();
                    let repeat = matches!(&next, Some(Event::KeyPress(n)) if n.detail == e.detail && n.time == e.time);
                    if repeat {
                        continue;
                    }
                    held.remove(&Grabbed::Key(e.detail));
                    pending = next;
                }
                Event::ButtonPress(e) => {
                    let button = Grabbed::Button(e.detail);
                    fire(inner, stats, &grabs, button, u16::from(e.state) & keymap.relevant_mask(), &dispatch_tx);
                }
                _ => {}
            }
        }
        let _ = conn.flush();
        wait_readable(&conn, 100);
    }
    set_grabs(&conn, root, &keymap, &grabs, &[], stats);
    let _ = conn.flush();
    drop(dispatch_tx);
    if let Ok(handle) = dispatcher {
        let _ = handle.join();
    }
}

fn fire(inner: &Mutex<Inner>, stats: &Stats, grabs: &[Grab], key: Grabbed, mods: u16, tx: &Sender<HotkeyCallback>) {
    let Some(grab) = grabs.iter().find(|g| g.key == key && g.mods == mods) else { return };
    let callback = {
        let g = inner.lock().unwrap_or_else(|e| e.into_inner());
        g.bindings.get(&grab.name).filter(|b| b.enabled).map(|b| Arc::clone(&b.callback))
    };
    if let Some(cb) = callback {
        stats.dispatches.fetch_add(1, Ordering::Relaxed);
        let _ = tx.send(cb);
    }
}

fn wanted_grabs(inner: &Mutex<Inner>, keymap: &Keymap) -> Vec<Grab> {
    let g = inner.lock().unwrap_or_else(|e| e.into_inner());
    g.order
        .iter()
        .filter_map(|name| {
            let b = g.bindings.get(name).filter(|b| b.enabled)?;
            keymap.grab_for(name, parse_trigger(&b.hotkey_str)?)
        })
        .collect()
}

fn set_grabs(conn: &RustConnection, root: Window, keymap: &Keymap, old: &[Grab], new: &[Grab], stats: &Stats) {
    for g in old.iter().filter(|g| !new.contains(g)) {
        for extra in keymap.ignored_masks {
            let mods = ModMask::from(g.mods | extra);
            let _ = match g.key {
                Grabbed::Key(code) => conn.ungrab_key(code, root, mods).map(drop),
                Grabbed::Button(b) => conn.ungrab_button(ButtonIndex::from(b), root, mods).map(drop),
            };
        }
    }
    for g in new.iter().filter(|g| !old.contains(g)) {
        let mut ok = true;
        for extra in keymap.ignored_masks {
            let mods = ModMask::from(g.mods | extra);
            let cookie = match g.key {
                Grabbed::Key(code) => conn.grab_key(false, root, mods, code, GrabMode::ASYNC, GrabMode::ASYNC),
                Grabbed::Button(b) => conn.grab_button(
                    false,
                    root,
                    EventMask::BUTTON_PRESS,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    x11rb::NONE,
                    x11rb::NONE,
                    ButtonIndex::from(b),
                    mods,
                ),
            };
            ok &= cookie.is_ok_and(|c| c.check().is_ok());
        }
        if !ok {
            tracing::warn!("[Hotkeys] '{}' is grabbed by another X11 client; it will not fire", g.name);
        }
    }
    stats.kb_grabbed.store(new.iter().any(|g| matches!(g.key, Grabbed::Key(_))), Ordering::Release);
    stats.mouse_grabbed.store(new.iter().any(|g| matches!(g.key, Grabbed::Button(_))), Ordering::Release);
}

fn is_game_focused(conn: &RustConnection, root: Window, atoms: &Atoms) -> bool {
    let window_prop = |w: Window, prop: Atom, ty: Atom| {
        conn.get_property(false, w, prop, ty, 0, 1024).ok()?.reply().ok()
    };
    let Some(active) = window_prop(root, atoms.active_window, AtomEnum::WINDOW.into())
        .and_then(|r| r.value32().and_then(|mut v| v.next()))
        .filter(|&w| w != x11rb::NONE)
    else {
        return false;
    };
    let title = window_prop(active, atoms.net_wm_name, atoms.utf8_string)
        .filter(|r| !r.value.is_empty())
        .or_else(|| window_prop(active, AtomEnum::WM_NAME.into(), AtomEnum::ANY.into()))
        .map(|r| String::from_utf8_lossy(&r.value).trim().to_owned())
        .unwrap_or_default();
    crate::x11::title_matches(&title, &GAME_WINDOW_TITLES)
}

/// Sleeps until the X socket has data or `timeout_ms` passes (also the stop/re-grab latency).
fn wait_readable(conn: &RustConnection, timeout_ms: i32) {
    let mut fds = [libc::pollfd { fd: conn.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 }];
    // SAFETY: `fds` is a valid one-element pollfd array for the duration of the call.
    unsafe { libc::poll(fds.as_mut_ptr(), 1, timeout_ms) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs an X display: `cargo test -p gh-linux live_keymap -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_keymap_resolves_default_hotkeys() {
        let (conn, _) = x11rb::connect(None).expect("X display");
        let km = Keymap::load(&conn).expect("keymap");
        println!("alt mask {:#x}, ignored {:?}", km.alt_mask, km.ignored_masks);
        for hk in ["alt+f", "alt+t", "alt+h", "alt+n", "alt+e", "alt+f3", "alt+x", "alt+f2", "alt+`",
                   "alt+f5", "alt+f6", "alt+f7", "alt+v", "alt+b", "alt+q", "mouse4", "f9"] {
            let grab = km.grab_for(hk, parse_trigger(hk).unwrap()).unwrap_or_else(|| panic!("{hk} unresolved"));
            let key = match grab.key {
                Grabbed::Key(code) => format!("keycode {code} -> {:x?}", &km.syms_of(code)[..2]),
                Grabbed::Button(b) => format!("button {b}"),
            };
            println!("{hk:8} {key} mods {:#x}", grab.mods);
        }
    }
}
