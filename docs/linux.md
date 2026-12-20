# Running Genshin Helper on Linux

Linux support is a port of the Windows app: same tracking, HUD, web-map sync and hotkeys.
Linux code lives in the `gh-linux` crate and Windows behaviour is unchanged. So far it has been
tested on Hyprland, with the game running through Proton or Wine under XWayland and Firefox
as the browser.

## Requirements

- A Wayland compositor with `wlr-layer-shell` (Hyprland, Sway, KDE Plasma, ...) for the HUD.
- The game running under XWayland. Proton and Wine do this by default; don't use Wine's
  Wayland driver for the game, because capture and hotkeys go through X11.
- A Rust toolchain (stable), plus `python3` for the install script.
- Optional:
  - `pw-play` (PipeWire), `paplay` or `aplay` for sounds.
  - A status bar with a system tray (StatusNotifierItem) for the tray icon.

## Install

```sh
scripts/install_linux.sh
```

The script builds release binaries and installs them to `~/.local/lib/genshin-helper/`.
Set `GH_INSTALL_DIR` to install somewhere else. It also writes the Firefox native-messaging
manifest to `~/.mozilla/native-messaging-hosts/com.genshinhelper.host.json`. It is safe to run
while the app is running: the new binaries take effect at the next start.

Start the app with:

```sh
~/.local/lib/genshin-helper/GenshinHelper
```

On first start it downloads map data into `~/.local/share/genshin-helper/data`. Config, cache
and logs also live under `~/.local/share/genshin-helper/`. To refresh the map data by hand,
run `GenshinHelper --sync-data`.

## Browser extension

Install the Mozilla-signed `GenshinHelper-Firefox-v*.xpi` from the project's Releases page.
Check it against `SHA256SUMS.txt` first. The extension gets its access token through the
native host that `install_linux.sh` registers, so run the script before you open the map.

Some Firefox-based browsers (Zen, LibreWolf) may read native-messaging manifests from their own
folder. Copy the manifest there if the popup cannot connect. Chromium-based browsers are not
wired up on Linux yet.

## Hotkeys

Hotkeys work only while the game window is focused. They use X11 key grabs on XWayland, so
other apps keep their shortcuts.

**Alt+Q (Quick-Switch)** on Hyprland focuses the map browser from the game. Going back from
the browser needs a keybind, because the app cannot see keys pressed in a Wayland window. Add
this to `~/.config/hypr/hyprland.lua` (Hyprland 0.57+):

```lua
hl.bind("ALT + Q", function()
  local w = hl.get_active_window()
  if w and w.xwayland and w.title == "Genshin Impact" then return end
  hl.dispatch(hl.dsp.focus({ window = "title:^Genshin Impact$" }))
end, { non_consuming = true })
```

On other compositors, Alt+Q reports that no browser was found.

## Wish history import

Open the wish history in-game once, then use Wish import in the extension popup. The app finds
the game's web cache through the running game process, so the game must be running.

## Tray icon

The tray icon shows in any bar that supports StatusNotifierItem. For waybar, add `"tray"` to
one of the module lists. Without a tray, use the extension popup or Ctrl+C in the app's
terminal to quit.

## Not supported on Linux

- In-app updates. Pull the repo and run `install_linux.sh` again instead.
- The borderless launcher and the elevated scheduled task.
- Windows OCR.
- Gamepad hotkeys.
- Alt+Q on compositors other than Hyprland.

## Troubleshooting

- **The HUD doesn't show:** the compositor needs `wlr-layer-shell`, and the HUD appears only
  while the game is focused.
- **Hotkeys do nothing:** check that the game runs under XWayland
  (`hyprctl clients` shows `xwayland: 1`).
- **The extension doesn't connect:** open `about:debugging` → This Firefox → Genshin Helper →
  Inspect → Console. Check that the manifest path points to the installed
  `GenshinHelperHost`.
