//! System locale from the POSIX environment (`LC_ALL` > `LC_MESSAGES` > `LANG`).

use gh_core::traits::LocaleProvider;

/// Converts a POSIX locale such as `fi_FI.UTF-8@euro` to a BCP-47-like tag (`fi-FI`).
fn posix_to_tag(raw: &str) -> Option<String> {
    let base = raw.split(['.', '@']).next()?.trim();
    if base.is_empty() || base == "C" || base == "POSIX" {
        return None;
    }
    Some(base.replace('_', "-"))
}

/// Named for parity with `gh-win32`; returns the user's POSIX locale as a tag.
pub fn detect_windows_locale_name() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find_map(|v| posix_to_tag(&v))
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Win32LocaleProvider;

impl Win32LocaleProvider {
    pub const fn new() -> Self {
        Self
    }
}

impl LocaleProvider for Win32LocaleProvider {
    fn system_language_tag(&self) -> String {
        detect_windows_locale_name().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::posix_to_tag;

    #[test]
    fn converts_posix_locales() {
        assert_eq!(posix_to_tag("fi_FI.UTF-8").as_deref(), Some("fi-FI"));
        assert_eq!(posix_to_tag("ja_JP.UTF-8@cjk").as_deref(), Some("ja-JP"));
        assert_eq!(posix_to_tag("en").as_deref(), Some("en"));
        assert_eq!(posix_to_tag("C.UTF-8"), None);
        assert_eq!(posix_to_tag("POSIX"), None);
    }
}
