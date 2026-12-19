//! Hotkey conflict analysis. The Windows advisor checks NVIDIA overlay / registry shortcuts,
//! which do not exist on Linux, so every hotkey is reported conflict-free.

use gh_core::CoreResult;
use gh_core::traits::ConflictAdvisor;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Default)]
pub struct HotkeyConflictAdvisor;

impl HotkeyConflictAdvisor {
    pub fn new() -> Self {
        Self
    }

    pub fn suggest_safe_hotkeys(
        &self,
        _action: Option<&str>,
        _current_bindings: Option<&BTreeMap<String, String>>,
        _count: usize,
    ) -> Vec<Value> {
        Vec::new()
    }

    pub fn analyze_hotkey(
        &self,
        hotkey_str: &str,
        _action: Option<&str>,
        _current_bindings: Option<&BTreeMap<String, String>>,
        _lang: &str,
        _suppress_enabled: bool,
    ) -> Value {
        json!({"ok": true, "hotkey": hotkey_str, "conflicts": [], "severity": "none"})
    }

    pub fn analyze_all(&self, _bindings: &BTreeMap<String, String>, _lang: &str, _suppress: bool) -> Value {
        json!({"ok": true, "results": {}})
    }

    pub fn remap_external_hotkey(
        &self,
        _app_id: &str,
        _shortcut_id: &str,
        _new_hotkey: &str,
        _current_bindings: Option<&BTreeMap<String, String>>,
        _lang: &str,
    ) -> Value {
        json!({"ok": false, "error": "No external hotkey apps to remap on Linux"})
    }

    /// Controller input is not supported on Linux yet, so there is nothing to analyse.
    pub fn analyze_gamepad_bindings(
        _bindings: &BTreeMap<String, String>,
        _lang: &str,
        _glyph_style: gh_core::gamepad::GamepadGlyphStyle,
    ) -> Value {
        json!({})
    }

    pub fn restore_external_hotkey(&self, _app_id: &str, _shortcut_id: &str) -> Value {
        json!({"ok": false, "error": "No external hotkey apps to restore on Linux"})
    }
}

impl ConflictAdvisor for HotkeyConflictAdvisor {
    fn check_conflicts(&self, request: &Value) -> CoreResult<Value> {
        let hotkey = request.get("hotkey").and_then(Value::as_str).unwrap_or("");
        Ok(self.analyze_hotkey(hotkey, None, None, "en", false))
    }
    fn remap_external(&self, _request: &Value) -> CoreResult<Value> {
        Ok(self.remap_external_hotkey("", "", "", None, "en"))
    }
    fn restore_external(&self, _request: &Value) -> CoreResult<Value> {
        Ok(self.restore_external_hotkey("", ""))
    }
}
