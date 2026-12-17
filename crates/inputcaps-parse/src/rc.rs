// SPDX-License-Identifier: MIT OR Apache-2.0
//! Linux rc-core sysfs: the `protocols` attribute of `/sys/class/rc/rcN/`.
//!
//! The file is one line of space-separated protocol names in kernel order; the enabled ones are
//! wrapped in brackets, for example `rc-5 nec [lirc]` or `[cec]`. Any bracketed token counts as
//! enabled, whatever its name (`[none]`, `[lirc]`); `lirc` is an ordinary entry.

/// The protocols an rc device lists.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Protocols {
    /// Every protocol listed, enabled ones included, in kernel order, without brackets.
    pub available: Vec<String>,
    /// The bracketed protocols, in kernel order, without brackets.
    pub enabled: Vec<String>,
}

/// Parse the text of an rc device's `protocols` file. Never fails; empty tokens are ignored.
pub fn protocols(text: &str) -> Protocols {
    let mut out = Protocols::default();
    for token in text.split_whitespace() {
        let (name, on) = match token
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            Some(inner) => (inner.trim(), true),
            None => (token, false),
        };
        if name.is_empty() {
            continue;
        }
        out.available.push(name.to_string());
        if on {
            out.enabled.push(name.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn typical_line() {
        let p = protocols("rc-5 nec rc-6 jvc sony rc-5-sz sanyo sharp mce_kbd xmp imon [lirc]");
        assert_eq!(
            p.available,
            v(&[
                "rc-5", "nec", "rc-6", "jvc", "sony", "rc-5-sz", "sanyo", "sharp", "mce_kbd",
                "xmp", "imon", "lirc"
            ])
        );
        assert_eq!(p.available.len(), 12);
        assert_eq!(p.enabled, v(&["lirc"]));
    }

    #[test]
    fn cec_only() {
        let p = protocols("[cec]");
        assert_eq!(p.available, v(&["cec"]));
        assert_eq!(p.enabled, v(&["cec"]));
    }

    #[test]
    fn several_enabled_and_none() {
        let p = protocols("[nec] rc-5 [rc-6]\n");
        assert_eq!(p.available, v(&["nec", "rc-5", "rc-6"]));
        assert_eq!(p.enabled, v(&["nec", "rc-6"]));
        assert_eq!(protocols("[none]").enabled, v(&["none"]));
    }

    #[test]
    fn empty_and_junk() {
        assert_eq!(protocols(""), Protocols::default());
        assert_eq!(protocols("  \n"), Protocols::default());
        assert_eq!(protocols("[] ["), protocols("["));
        assert!(protocols("[]").available.is_empty());
    }

    #[test]
    fn extra_spaces_and_newline() {
        let p = protocols("  nec \t [lirc]   rc-5 \n");
        assert_eq!(p.available, v(&["nec", "lirc", "rc-5"]));
        assert_eq!(p.enabled, v(&["lirc"]));
    }
}
