// SPDX-License-Identifier: LGPL-2.1-or-later
//! sysfs `uevent` files (`KEY=value` lines) and udev database entries (`/run/udev/data/<id>`,
//! lines such as `E:ID_INPUT_JOYSTICK=1`, `G:uaccess`).

use std::collections::BTreeMap;

/// Parses a sysfs `uevent` file. Later duplicate keys win; lines without `=` are skipped.
pub fn parse(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// One udev database entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UdevEntry {
    /// Properties (`E:` lines).
    pub properties: BTreeMap<String, String>,
    /// Tags (`G:` lines), e.g. `uaccess`, `seat`.
    pub tags: Vec<String>,
    /// Current tags (`Q:` lines).
    pub current_tags: Vec<String>,
}

/// Parses a udev database entry. Unknown line types are skipped.
pub fn parse_udev_db(text: &str) -> UdevEntry {
    let mut e = UdevEntry::default();
    for line in text.lines() {
        let Some((kind, rest)) = line.split_once(':') else {
            continue;
        };
        match kind {
            "E" => {
                if let Some((k, v)) = rest.split_once('=')
                    && !k.is_empty()
                {
                    e.properties.insert(k.to_string(), v.to_string());
                }
            }
            "G" if !rest.is_empty() => e.tags.push(rest.to_string()),
            "Q" if !rest.is_empty() => e.current_tags.push(rest.to_string()),
            _ => {}
        }
    }
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uevent_lines() {
        let kv = parse(
            "PRODUCT=3/54c/ce6/8111\nNAME=\"Sony Interactive Entertainment Wireless Controller\"\nbogus\n=x\n",
        );
        assert_eq!(
            kv.get("PRODUCT").map(String::as_str),
            Some("3/54c/ce6/8111")
        );
        assert_eq!(kv.len(), 2);
    }

    #[test]
    fn udev_db_entry() {
        let e = parse_udev_db(
            "I:123\nE:ID_INPUT=1\nE:ID_INPUT_JOYSTICK=1\nG:uaccess\nG:seat\nQ:uaccess\nE:=x\nzz\n",
        );
        assert_eq!(e.properties.len(), 2);
        assert_eq!(e.tags, ["uaccess", "seat"]);
        assert_eq!(e.current_tags, ["uaccess"]);
    }
}
