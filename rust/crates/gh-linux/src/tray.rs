//! System tray icon as a StatusNotifierItem (shown by waybar, KDE, GNOME with the AppIndicator
//! extension, ...). Same icons, tooltips and menu labels as the Windows tray, minus the
//! borderless launcher and app updates, which do not exist on Linux.
//!
//! The tray runs on its own thread with a small tokio runtime; setters only queue updates, so
//! they are safe to call from any thread or async context.

use gh_core::i18n::t_lang;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrayState {
    Connected,
    Idle,
    Paused,
    Offline,
}

impl TrayState {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "connected" => Self::Connected,
            "paused" => Self::Paused,
            "offline" => Self::Offline,
            _ => Self::Idle,
        }
    }

    const fn tooltip_key(self) -> &'static str {
        match self {
            Self::Connected => "tray.tooltip.connected",
            Self::Idle => "tray.tooltip.idle",
            Self::Paused => "tray.tooltip.paused",
            Self::Offline => "tray.tooltip.offline",
        }
    }

    fn icon(self) -> ksni::Icon {
        static ICONS: LazyLock<[ksni::Icon; 4]> = LazyLock::new(|| {
            [
                decode_ico(include_bytes!("../../../../assets/icons/tray_connected.ico")),
                decode_ico(include_bytes!("../../../../assets/icons/tray_default.ico")),
                decode_ico(include_bytes!("../../../../assets/icons/tray_paused.ico")),
                decode_ico(include_bytes!("../../../../assets/icons/tray_disconnected.ico")),
            ]
        });
        ICONS[self as usize].clone()
    }
}

/// Largest frame of an `.ico` as the ARGB32 (network byte order) pixmap SNI expects.
fn decode_ico(bytes: &[u8]) -> ksni::Icon {
    let Ok(img) = image::load_from_memory_with_format(bytes, image::ImageFormat::Ico) else {
        return ksni::Icon { width: 0, height: 0, data: Vec::new() };
    };
    let rgba = img.into_rgba8();
    let (width, height) = rgba.dimensions();
    let mut data = rgba.into_raw();
    for px in data.as_chunks_mut::<4>().0 {
        px.rotate_right(1);
    }
    ksni::Icon { width: width as i32, height: height as i32, data }
}

pub type TrayCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Default, Clone)]
pub struct TrayCallbacks {
    pub on_toggle_engine: Option<TrayCallback>,
    pub on_open_map: Option<TrayCallback>,
    pub on_open_diagnostics: Option<TrayCallback>,
    pub on_open_config_dir: Option<TrayCallback>,
    pub on_quit: Option<TrayCallback>,
    pub on_launch_borderless: Option<TrayCallback>,
    pub on_open_support: Option<TrayCallback>,
    pub on_check_update: Option<TrayCallback>,
    pub on_stop_session_rec: Option<TrayCallback>,
}

/// Runs a menu callback on its own thread, like the Windows tray (some block, e.g. stopping a recording).
fn dispatch(cb: Option<&TrayCallback>) {
    if let Some(func) = cb.cloned() {
        let _ = std::thread::Builder::new()
            .name("GH_TrayCallback".to_owned())
            .spawn(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| func()));
            });
    }
}

struct GhTray {
    callbacks: TrayCallbacks,
    state: TrayState,
    engine_active: bool,
    lang: Option<String>,
    session_rec: bool,
}

impl GhTray {
    fn t(&self, key: &str) -> String {
        t_lang(key, self.lang.as_deref(), &[])
    }

    fn item(&self, key: &str, pick: fn(&TrayCallbacks) -> Option<&TrayCallback>) -> ksni::MenuItem<Self> {
        ksni::menu::StandardItem {
            label: self.t(key),
            activate: Box::new(move |tray: &mut Self| dispatch(pick(&tray.callbacks))),
            ..Default::default()
        }
        .into()
    }
}

impl ksni::Tray for GhTray {
    fn id(&self) -> String {
        "genshin-helper".into()
    }

    fn title(&self) -> String {
        "Genshin Helper".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.state.icon()]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: self.t(self.state.tooltip_key()), ..Default::default() }
    }

    /// Left click opens the web map (Windows: double-click).
    fn activate(&mut self, _x: i32, _y: i32) {
        dispatch(self.callbacks.on_open_map.as_ref());
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::MenuItem::Separator;
        let toggle = if self.engine_active { "tray.menu.pause" } else { "tray.menu.resume" };
        let mut items = vec![
            self.item(toggle, |c| c.on_toggle_engine.as_ref()),
            self.item("tray.menu.open_map", |c| c.on_open_map.as_ref()),
            Separator,
            self.item("tray.menu.open_diag", |c| c.on_open_diagnostics.as_ref()),
            self.item("tray.menu.open_config", |c| c.on_open_config_dir.as_ref()),
            Separator,
            self.item("tray.menu.support", |c| c.on_open_support.as_ref()),
            Separator,
        ];
        if self.session_rec {
            items.push(self.item("tray.menu.stop_session_rec", |c| c.on_stop_session_rec.as_ref()));
        }
        items.push(self.item("tray.menu.quit", |c| c.on_quit.as_ref()));
        items
    }
}

type Update = Box<dyn FnOnce(&mut GhTray) + Send>;

enum Msg {
    Update(Update),
    Close,
}

pub struct SystemTrayApp {
    initial: Mutex<Option<GhTray>>,
    sender: Mutex<Option<UnboundedSender<Msg>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl SystemTrayApp {
    pub fn new(callbacks: TrayCallbacks, initial_active: bool, lang: Option<String>) -> Self {
        let tray = GhTray {
            callbacks,
            state: if initial_active { TrayState::Idle } else { TrayState::Paused },
            engine_active: initial_active,
            lang,
            session_rec: false,
        };
        Self { initial: Mutex::new(Some(tray)), sender: Mutex::new(None), thread: Mutex::new(None) }
    }

    /// Registers the icon with the desktop's tray; false if there is no tray (no D-Bus session
    /// or no StatusNotifierWatcher, e.g. no bar running).
    pub fn start(&self) -> bool {
        let Some(tray) = self.initial.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return self.sender.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        };
        let (tx, mut rx) = unbounded_channel::<Msg>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
        let thread = std::thread::Builder::new().name("GH_Tray".to_owned()).spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
                let _ = ready_tx.send(false);
                return;
            };
            rt.block_on(async move {
                use ksni::TrayMethods;
                let handle = match tray.spawn().await {
                    Ok(h) => h,
                    Err(e) => {
                        tracing::warn!("[Tray] No system tray available: {e}");
                        let _ = ready_tx.send(false);
                        return;
                    }
                };
                let _ = ready_tx.send(true);
                while let Some(Msg::Update(f)) = rx.recv().await {
                    handle.update(f).await;
                }
                handle.shutdown().await;
            });
        });
        let started = thread.is_ok() && ready_rx.recv_timeout(Duration::from_secs(5)).unwrap_or(false);
        if started {
            *self.sender.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
            *self.thread.lock().unwrap_or_else(|e| e.into_inner()) = thread.ok();
        }
        started
    }

    fn update(&self, f: impl FnOnce(&mut GhTray) + Send + 'static) {
        if let Some(tx) = self.sender.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(Msg::Update(Box::new(f)));
        } else if let Some(tray) = self.initial.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            f(tray);
        }
    }

    pub fn set_state(&self, state: TrayState, _tooltip: &str, engine_active: Option<bool>) {
        self.update(move |t| {
            t.state = state;
            if let Some(active) = engine_active {
                t.engine_active = active;
            }
        });
    }

    pub fn set_state_str(&self, state: &str, tooltip: &str, engine_active: Option<bool>) {
        self.set_state(TrayState::from_str_lossy(state), tooltip, engine_active);
    }

    /// UIPI (elevation mismatch) is a Windows concept; nothing to show on Linux.
    pub fn set_uipi_warning(&self, _mismatch: bool) {}
    pub fn set_available_update(&self, _version: Option<&str>) {}
    pub fn set_update_status(&self, _version: Option<&str>, _ready_to_restart: bool) {}

    pub fn set_session_recording(&self, active: bool) {
        self.update(move |t| t.session_rec = active);
    }

    pub fn set_language(&self, lang: Option<&str>) {
        let lang = lang.map(str::to_owned);
        self.update(move |t| t.lang = lang);
    }

    pub fn close(&self) {
        if let Some(tx) = self.sender.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(Msg::Close);
        }
        if let Some(handle) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ksni::Tray;

    #[test]
    fn icons_decode_and_menu_matches_engine_and_recording_state() {
        for state in [TrayState::Connected, TrayState::Idle, TrayState::Paused, TrayState::Offline] {
            let icon = state.icon();
            assert!(icon.width >= 16 && icon.data.len() == (icon.width * icon.height * 4) as usize);
        }
        let app = SystemTrayApp::new(TrayCallbacks::default(), true, Some("en".into()));
        app.set_session_recording(true);
        app.set_state_str("paused", "", Some(false));
        let guard = app.initial.lock().unwrap();
        let tray = guard.as_ref().unwrap();
        assert_eq!(tray.state, TrayState::Paused);
        let labels: Vec<String> = tray
            .menu()
            .into_iter()
            .filter_map(|m| match m {
                ksni::MenuItem::Standard(s) => Some(s.label),
                _ => None,
            })
            .collect();
        assert_eq!(labels.first().map(String::as_str), Some("Resume Sync (Active)"));
        assert!(labels.iter().any(|l| l.contains("Stop Session Recording")));
        assert_eq!(labels.last().map(String::as_str), Some("Quit Genshin Helper"));
    }
}
