// SPDX-License-Identifier: LGPL-2.1-or-later
//! LIRC configuration, read-only: `lirc_options.conf` (the `[lircd]` section) and `lircd.conf`
//! (`begin remote` blocks, `include` directives).
//!
//! Limits: input beyond [`MAX_TEXT`] bytes is cut (at a character boundary) and only the part
//! before the cut is parsed; at most [`MAX_REMOTES`] remotes are returned (later blocks are
//! skipped), at most [`MAX_CODES`] codes are counted per remote and at most [`MAX_INCLUDES`]
//! include paths are returned. Malformed lines are ignored; nothing here panics.

/// Largest text parsed, in bytes; the rest is ignored.
pub const MAX_TEXT: usize = 4 * 1024 * 1024;
/// Most remotes [`remotes`] returns.
pub const MAX_REMOTES: usize = 1024;
/// Most codes counted per remote.
pub const MAX_CODES: u32 = 65536;
/// Most paths [`includes`] returns.
pub const MAX_INCLUDES: usize = 1024;

/// The `[lircd]` options of `lirc_options.conf` that InputCaps reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Options {
    /// `driver`.
    pub driver: Option<String>,
    /// `device`.
    pub device: Option<String>,
    /// `output`: the lircd socket path.
    pub output: Option<String>,
    /// `pidfile`: where lircd writes its process id.
    pub pidfile: Option<String>,
}

/// One `begin remote` block of `lircd.conf`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Remote {
    /// The `name` of the remote (empty when missing).
    pub name: String,
    /// Entries in `begin codes` or `begin raw_codes`.
    pub codes: u32,
    /// The remote has a `begin raw_codes` block.
    pub raw: bool,
    /// The `flags` line split on `|`, trimmed, empty parts dropped.
    pub flags: Vec<String>,
    /// The remote-level `driver` key, if any.
    pub driver: Option<String>,
}

fn cap(text: &str) -> &str {
    let mut n = MAX_TEXT.min(text.len());
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    text.get(..n).unwrap_or("")
}

/// The line without a `#` comment, trimmed.
fn strip_comment(line: &str) -> &str {
    line.split('#').next().unwrap_or("").trim()
}

/// Split a line into its first whitespace-delimited word and the trimmed rest.
fn key_rest(line: &str) -> (&str, &str) {
    match line.split_once(char::is_whitespace) {
        Some((k, r)) => (k, r.trim()),
        None => (line, ""),
    }
}

/// Read the `[lircd]` section of a `lirc_options.conf`: `key = value` lines, `#` and `;` comment
/// lines, case-insensitive section name, trimmed values. A repeated key keeps its last value;
/// empty values are ignored.
pub fn options(text: &str) -> Options {
    let mut out = Options::default();
    let mut in_lircd = false;
    for raw in cap(text).lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            in_lircd = name.trim().eq_ignore_ascii_case("lircd");
            continue;
        }
        if !in_lircd {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        let slot = match key.trim().to_ascii_lowercase().as_str() {
            "driver" => &mut out.driver,
            "device" => &mut out.device,
            "output" => &mut out.output,
            "pidfile" => &mut out.pidfile,
            _ => continue,
        };
        *slot = Some(value.to_string());
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Outside,
    Remote,
    Codes,
    Raw,
}

fn flush(cur: &mut Option<Remote>, out: &mut Vec<Remote>) {
    if let Some(r) = cur.take()
        && out.len() < MAX_REMOTES
    {
        out.push(r);
    }
}

/// Parse the `begin remote` blocks of a `lircd.conf`. A block ends at `end remote`, at the next
/// `begin remote` or at the end of the text.
pub fn remotes(text: &str) -> Vec<Remote> {
    let mut out = Vec::new();
    let mut cur: Option<Remote> = None;
    let mut state = State::Outside;
    for raw in cap(text).lines() {
        let line = strip_comment(raw);
        if line.is_empty() {
            continue;
        }
        let (key, rest) = key_rest(line);
        let rest_word = rest.split_whitespace().next().unwrap_or("");
        if key.eq_ignore_ascii_case("begin") && rest_word.eq_ignore_ascii_case("remote") {
            flush(&mut cur, &mut out);
            cur = Some(Remote::default());
            state = State::Remote;
            continue;
        }
        let Some(remote) = cur.as_mut() else {
            continue;
        };
        match state {
            State::Outside => {}
            State::Remote => {
                if key.eq_ignore_ascii_case("end") && rest_word.eq_ignore_ascii_case("remote") {
                    flush(&mut cur, &mut out);
                    state = State::Outside;
                } else if key.eq_ignore_ascii_case("begin") {
                    if rest_word.eq_ignore_ascii_case("codes") {
                        state = State::Codes;
                    } else if rest_word.eq_ignore_ascii_case("raw_codes") {
                        remote.raw = true;
                        state = State::Raw;
                    }
                } else if key.eq_ignore_ascii_case("name") {
                    remote.name = rest.to_string();
                } else if key.eq_ignore_ascii_case("flags") {
                    remote.flags = rest
                        .split('|')
                        .map(str::trim)
                        .filter(|f| !f.is_empty())
                        .map(str::to_string)
                        .collect();
                } else if key.eq_ignore_ascii_case("driver") && !rest.is_empty() {
                    remote.driver = Some(rest.to_string());
                }
            }
            State::Codes => {
                if key.eq_ignore_ascii_case("end") && rest_word.eq_ignore_ascii_case("codes") {
                    state = State::Remote;
                } else if remote.codes < MAX_CODES {
                    remote.codes += 1;
                }
            }
            State::Raw => {
                if key.eq_ignore_ascii_case("end") && rest_word.eq_ignore_ascii_case("raw_codes") {
                    state = State::Remote;
                } else if key.eq_ignore_ascii_case("name") && remote.codes < MAX_CODES {
                    remote.codes += 1;
                }
            }
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// The paths of `include "path"`, `include <path>` and bare `include path` directives, in order.
/// The path is returned as written (globs such as `lircd.conf.d/*.conf` are not expanded).
pub fn includes(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in cap(text).lines() {
        let line = strip_comment(raw);
        let (key, rest) = key_rest(line);
        if !key.eq_ignore_ascii_case("include") {
            continue;
        }
        let path = if let Some(r) = rest.strip_prefix('"') {
            r.split('"').next().unwrap_or("")
        } else if let Some(r) = rest.strip_prefix('<') {
            r.split('>').next().unwrap_or("")
        } else {
            rest
        }
        .trim();
        if !path.is_empty() {
            if out.len() >= MAX_INCLUDES {
                break;
            }
            out.push(path.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPTIONS: &str = "# /etc/lirc/lirc_options.conf\n#\n# These are the default options.\n\n[lircd]\nnodaemon        = False\ndriver          = devinput\ndevice          = auto\noutput          = /var/run/lirc/lircd\npidfile         = /var/run/lirc/lircd.pid\npermission      = 666\n; comment\n\n[lircmd]\nuinput          = False\ndriver          = other\n\n[modinit]\ncode = /usr/sbin/modprobe lirc_serial\n";

    const DEVINPUT: &str = "# Please make this file available to others\n# by sending it to <maintainer@example.org>\n#\n# this config file was automatically generated\n# using lirc-0.10.1(devinput) on Tue Nov 24 2026\n#\nbegin remote\n\n  name  devinput-64\n  bits           16\n  flags KEY|EV_DEV\n  eps            30\n  aeps          100\n\n  begin codes\n      KEY_POWER                0x0001\n      KEY_VOLUMEUP             0x0002 # up\n      # a comment\n\n      KEY_VOLUMEDOWN           0x0003\n  end codes\n\nend remote\n";

    const RAW: &str = "begin remote\n  name  raw_remote\n  flags RAW_CODES|CONST_LENGTH\n  gap 100000\n  begin raw_codes\n    name KEY_1\n      9000 4500 560 560\n      560 1690\n    name KEY_2\n      9000 2250 560\n  end raw_codes\nend remote\n";

    #[test]
    fn options_debian() {
        let o = options(OPTIONS);
        assert_eq!(o.driver.as_deref(), Some("devinput"));
        assert_eq!(o.device.as_deref(), Some("auto"));
        assert_eq!(o.output.as_deref(), Some("/var/run/lirc/lircd"));
    }

    #[test]
    fn options_edge() {
        assert_eq!(options(""), Options::default());
        assert_eq!(options("driver = x"), Options::default());
        let o = options("[LircD]\n  Driver =  default  \ndevice=\n");
        assert_eq!(o.driver.as_deref(), Some("default"));
        assert_eq!(o.device, None);
    }

    #[test]
    fn remote_devinput() {
        let r = remotes(DEVINPUT);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].name, "devinput-64");
        assert_eq!(r[0].codes, 3);
        assert!(!r[0].raw);
        assert_eq!(r[0].flags, vec!["KEY".to_string(), "EV_DEV".to_string()]);
        assert_eq!(r[0].driver, None);
    }

    #[test]
    fn remote_raw() {
        let r = remotes(RAW);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].name, "raw_remote");
        assert_eq!(r[0].codes, 2);
        assert!(r[0].raw);
        assert_eq!(r[0].flags.len(), 2);
    }

    #[test]
    fn two_remotes() {
        let text = format!("{DEVINPUT}\n{RAW}");
        let r = remotes(&text);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].name, "devinput-64");
        assert_eq!(r[1].name, "raw_remote");
    }

    #[test]
    fn unterminated() {
        let r = remotes("begin remote\n name a\n begin codes\n K 1\n K2 2\n");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].codes, 2);
        let r = remotes("begin remote\n name a\n begin remote\n name b\n driver x\n");
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].name, "a");
        assert_eq!(r[1].driver.as_deref(), Some("x"));
    }

    #[test]
    fn remote_junk() {
        assert!(remotes("").is_empty());
        assert!(remotes("name x\nend remote\nbegin codes\nK 1\n").is_empty());
    }

    #[test]
    fn include_forms() {
        let text = "include \"lircd.conf.d/*.conf\"\ninclude <other.conf>\n  include bare.conf # c\n#include \"no\"\ninclude\nincludes x\n";
        assert_eq!(
            includes(text),
            vec![
                "lircd.conf.d/*.conf".to_string(),
                "other.conf".to_string(),
                "bare.conf".to_string()
            ]
        );
    }

    #[test]
    fn caps() {
        let mut text = String::new();
        for _ in 0..(MAX_REMOTES + 5) {
            text.push_str("begin remote\nend remote\n");
        }
        assert_eq!(remotes(&text).len(), MAX_REMOTES);
        let big = "é".repeat(MAX_TEXT);
        let _ = remotes(&big);
        let _ = options(&big);
        let _ = includes(&big);
    }
}
