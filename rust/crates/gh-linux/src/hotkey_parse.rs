//! Hotkey strings (`"alt+f"`, `"ctrl+shift+f5"`, `"mouse4"`) parsed the same way as the Windows
//! backend (`gh-win32::hotkey_conflicts::parse_hotkey_parts` + `key_to_vk`), resolved to X11.

/// Modifier flags of a hotkey.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// What a hotkey triggers on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeySpec {
    /// An X keysym, looked up in the current keyboard layout.
    Sym(u32),
    /// A physical key (X keycode), for punctuation whose Windows `VK_OEM_*` code means a key
    /// position rather than a character.
    Keycode(u8),
    /// An X pointer button (2 middle, 3 right, 8 back, 9 forward).
    Button(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Trigger {
    pub mods: Mods,
    pub key: KeySpec,
}

/// Same 21 aliases as the Windows `MOUSE_BUTTON_MAP`, mapped to X button numbers.
const MOUSE_BUTTONS: [(&str, u8); 21] = [
    ("mouse4", 8),
    ("mouse_4", 8),
    ("xbutton1", 8),
    ("xbtn1", 8),
    ("mouse_back", 8),
    ("btn4", 8),
    ("mouse5", 9),
    ("mouse_5", 9),
    ("xbutton2", 9),
    ("xbtn2", 9),
    ("mouse_forward", 9),
    ("btn5", 9),
    ("middle", 2),
    ("mouse_middle", 2),
    ("mbutton", 2),
    ("wheel", 2),
    ("wheel_click", 2),
    ("btn3", 2),
    ("right", 3),
    ("mouse_right", 3),
    ("rbutton", 3),
];

/// `None` for an empty or unknown hotkey, so callers can reject it like Windows does.
pub(crate) fn parse_trigger(hotkey: &str) -> Option<Trigger> {
    let raw = hotkey.trim().to_ascii_lowercase();
    let mut mods = Mods::default();
    let mut main: Option<String> = None;
    // Same tokenizer as Windows: `+`/`-` separators, whitespace ignored, last key wins.
    for tok in raw.split(['+', '-']).flat_map(str::split_whitespace) {
        match tok {
            "ctrl" | "control" => mods.ctrl = true,
            "alt" | "menu" => mods.alt = true,
            "shift" => mods.shift = true,
            other => main = Some(other.to_owned()),
        }
    }
    let main = main?;
    let key = match MOUSE_BUTTONS.iter().find(|(alias, _)| *alias == main) {
        Some(&(_, button)) => KeySpec::Button(button),
        None => key_spec(&main)?,
    };
    Some(Trigger { mods, key })
}

fn key_spec(key: &str) -> Option<KeySpec> {
    // X keycode = evdev code + 8, at the US-layout position of each `VK_OEM_*` key.
    let physical = match key {
        "`" | "grave" | "tilde" | "backquote" => Some(49),
        "-" | "minus" => Some(20),
        "=" | "equal" | "plus" => Some(21),
        "[" | "bracketleft" => Some(34),
        "]" | "bracketright" => Some(35),
        "\\" | "backslash" => Some(51),
        ";" | "semicolon" => Some(47),
        "'" | "quote" => Some(48),
        "," | "comma" => Some(59),
        "." | "period" => Some(60),
        "/" | "slash" => Some(61),
        _ => None,
    };
    if let Some(code) = physical {
        return Some(KeySpec::Keycode(code));
    }
    let sym = match key {
        "space" => 0x20,
        "tab" => 0xff09,
        "enter" | "return" => 0xff0d,
        "esc" | "escape" => 0xff1b,
        "backspace" => 0xff08,
        "insert" | "ins" => 0xff63,
        "delete" | "del" => 0xffff,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" | "pgup" => 0xff55,
        "pagedown" | "pgdn" => 0xff56,
        "up" | "arrowup" => 0xff52,
        "down" | "arrowdown" => 0xff54,
        "left" | "arrowleft" => 0xff51,
        "arrowright" => 0xff53,
        "capslock" => 0xffe5,
        "pause" => 0xff13,
        "printscreen" | "prtsc" => 0xff61,
        "numpadmultiply" => 0xffaa,
        "numpadadd" => 0xffab,
        "numpadsubtract" => 0xffad,
        "numpaddecimal" => 0xffae,
        "numpaddivide" => 0xffaf,
        _ => return single_or_numbered(key).map(KeySpec::Sym),
    };
    Some(KeySpec::Sym(sym))
}

/// Letters and digits (Latin-1 keysyms equal their ASCII code), `numpad0`-`9`, `f1`-`f24`.
fn single_or_numbered(key: &str) -> Option<u32> {
    if let [b] = key.as_bytes()
        && (b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return Some(u32::from(*b));
    }
    if let Some(rest) = key.strip_prefix("numpad")
        && let [b @ b'0'..=b'9'] = rest.as_bytes()
    {
        return Some(0xffb0 + u32::from(b - b'0'));
    }
    let n: u32 = key.strip_prefix('f').filter(|r| !r.starts_with('0'))?.parse().ok()?;
    (1..=24).contains(&n).then(|| 0xffbe + n - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(ctrl: bool, alt: bool, shift: bool, key: KeySpec) -> Option<Trigger> {
        Some(Trigger { mods: Mods { ctrl, alt, shift }, key })
    }

    #[test]
    fn parses_every_default_hotkey() {
        assert_eq!(parse_trigger("alt+f"), t(false, true, false, KeySpec::Sym(u32::from(b'f'))));
        assert_eq!(parse_trigger("alt+f3"), t(false, true, false, KeySpec::Sym(0xffc0)));
        assert_eq!(parse_trigger("alt+`"), t(false, true, false, KeySpec::Keycode(49)));
        assert_eq!(parse_trigger("Ctrl + Shift + F24"), t(true, false, true, KeySpec::Sym(0xffd5)));
        for hk in ["alt+t", "alt+h", "alt+n", "alt+e", "alt+x", "alt+f2", "alt+f5", "alt+f6", "alt+f7", "alt+v", "alt+b", "alt+q"] {
            assert!(parse_trigger(hk).is_some(), "{hk}");
        }
    }

    #[test]
    fn parses_mouse_numpad_and_rejects_unknown() {
        assert_eq!(parse_trigger("mouse4"), t(false, false, false, KeySpec::Button(8)));
        assert_eq!(parse_trigger("alt+xbutton2"), t(false, true, false, KeySpec::Button(9)));
        assert_eq!(parse_trigger("numpad7"), t(false, false, false, KeySpec::Sym(0xffb7)));
        assert_eq!(parse_trigger("pgdn"), t(false, false, false, KeySpec::Sym(0xff56)));
        for bad in ["", "alt", "not_a_valid_key_xyz", "f0", "f25", "f01", "numpad10"] {
            assert_eq!(parse_trigger(bad), None, "{bad:?}");
        }
    }
}
