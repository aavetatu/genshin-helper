//! Hotkey binding registry.
//!
//! shortcut: bindings are stored and reported, but no OS key grab is installed until the
//! XGrabKey (XWayland) backend lands, so callbacks never fire yet. Key names are not validated
//! either; that arrives with the backend, which needs the same key-name parser.

use gh_core::protocol::format_hotkey_display_name;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type HotkeyCallback = Arc<dyn Fn() + Send + Sync>;
pub type ShouldSuppressFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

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
    _callback: HotkeyCallback,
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

pub struct UnifiedHotkeyManager {
    inner: Mutex<Inner>,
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
            inner: Mutex::new(Inner { suppress_triggers, ..Inner::default() }),
            install_os_hooks,
        }
    }

    pub fn register(
        &self,
        name: &str,
        hotkey_str: &str,
        callback: HotkeyCallback,
        enabled: bool,
        suppress_override: Option<bool>,
    ) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !g.bindings.contains_key(name) {
            g.order.push(name.to_owned());
        }
        g.bindings.insert(
            name.to_owned(),
            Binding {
                hotkey_str: hotkey_str.trim().to_ascii_lowercase(),
                _callback: callback,
                enabled,
                suppress: suppress_override,
            },
        );
    }

    pub fn start(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).running = true;
        true
    }

    pub fn stop(&self) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).running = false;
    }

    pub fn rearm_kb_hook_if_stale(&self, _max_idle: Duration) -> bool {
        false
    }

    pub fn health_snapshot(&self) -> HookHealthSnapshot {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        HookHealthSnapshot {
            is_running: g.running,
            install_os_hooks: self.install_os_hooks,
            kb_hook_active: false,
            mouse_hook_active: false,
            kb_events_seen: 0,
            last_kb_event_age_ms: None,
            kb_rearm_count: 0,
            kb_try_read_skips: 0,
            dispatch_count: 0,
            dispatch_fallback_count: 0,
            suppress_triggers: g.suppress_triggers,
            active_bindings_count: g.bindings.values().filter(|b| b.enabled).count(),
            lock_busy: false,
        }
    }

    pub fn set_enabled(&self, name: &str, enabled: bool) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.bindings.get_mut(name).map(|b| b.enabled = enabled).is_some()
    }

    pub fn set_suppress_triggers(&self, enabled: bool) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).suppress_triggers = enabled;
    }

    pub fn set_should_suppress(&self, _callback: Option<ShouldSuppressFn>) {}

    pub fn update_binding(&self, name: &str, new_hotkey_str: &str) -> bool {
        let clean = new_hotkey_str.trim().to_ascii_lowercase();
        if clean.is_empty() {
            return false;
        }
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.bindings.get_mut(name).map(|b| b.hotkey_str = clean).is_some()
    }

    pub fn update_hotkey(&self, new_hotkey_str: &str) -> bool {
        let target = {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.bindings.contains_key("nav_mark") {
                Some("nav_mark".to_owned())
            } else {
                g.order.first().cloned()
            }
        };
        target.is_some_and(|name| self.update_binding(&name, new_hotkey_str))
    }

    pub fn get_display_name(&self, name: &str) -> String {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.bindings
            .get(name)
            .or_else(|| g.order.first().and_then(|n| g.bindings.get(n)))
            .map_or_else(|| "NONE".to_owned(), |b| format_hotkey_display_name(&b.hotkey_str))
    }

    pub fn get_hotkey_str(&self, name: &str) -> String {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.bindings.get(name).map(|b| b.hotkey_str.clone()).unwrap_or_default()
    }

    pub fn is_kb_hook_active(&self) -> bool {
        false
    }

    pub fn is_mouse_hook_active(&self) -> bool {
        false
    }

    pub fn binding_enabled(&self, name: &str) -> Option<bool> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.bindings.get(name).map(|b| b.enabled)
    }

    pub fn binding_suppress(&self, name: &str) -> Option<bool> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.bindings.get(name).map(|b| b.suppress.unwrap_or(g.suppress_triggers))
    }
}
