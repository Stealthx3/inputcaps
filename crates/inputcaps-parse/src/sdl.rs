// SPDX-License-Identifier: LGPL-2.1-or-later
//! SDL game controller mapping database: the text format, SDL's joystick GUID and SDL's lookup.
//!
//! InputCaps does not link SDL; this module reproduces what SDL 3 (`SDL_gamepad.c`,
//! `SDL_joystick.c`) answers. It was written from memory of that source; points that could not be
//! checked are marked "UNSURE" and are meant to be settled by a live SDL 3 oracle:
//!
//! * UNSURE: the GUID field layout test. A GUID is read as the "bus" layout
//!   (`bus, crc, vendor, 0, product, 0, version, sig/data`, u16 little endian) when words 3 and 5
//!   are zero; otherwise it is the "name" layout (vendor and product zero, bytes 4.. hold the
//!   name) and `crc()`, `vendor()`, `product()` and `version()` read 0 while the `with_*` setters
//!   do nothing. SDL's exact test (it also special-cases virtual, XInput and HIDAPI GUIDs) may
//!   differ.
//! * UNSURE: a mapping's `platform:` is only filtered in [`Database::add`] (accepted when absent
//!   or equal to `Linux`, ASCII case-insensitive); that lines without `platform:` are accepted
//!   follows the caller's brief.
//! * UNSURE: `hint:` is stored but never evaluated; every mapping is kept as if the hint matched.
//! * UNSURE: [`Mapping::line`] is `"<guid>,<name>,<fields>"` with the GUID as stored (the `crc:`
//!   field moved into it, as SDL does) and the fields in their original order with `crc:` removed
//!   but `platform:`, `hint:` and `sdk` kept. SDL's `CreateMappingString` may print the query GUID
//!   instead and may drop or append `platform:`.
//! * UNSURE: replacement of a duplicate in [`Database::add`] compares all 16 GUID bytes (CRC
//!   included); SDL's `exact_match_crc` rule may treat a CRC-less duplicate differently.
//! * UNSURE: `xinput` maps to a GUID whose byte 14 is `'x'` and byte 15 is 0 (SDL's own XInput
//!   marker); SDL keeps that mapping outside its list. `default` maps to the all-zero GUID.
//! * Deliberate difference: GUID strings must be exactly 32 hex digits (SDL's `SDL_StringToGUID`
//!   is lenient with short or odd strings), and the name must be non-empty.

use std::fmt;
use std::str::FromStr;

/// Longest line [`parse_line`] accepts, in bytes.
pub const MAX_LINE_LEN: usize = 4096;
/// Most `key:value` fields [`parse_line`] accepts on one line.
pub const MAX_FIELDS: usize = 256;

/// `SDL_crc16`: CRC-16/ARC (polynomial 0xA001 reflected), with the initial value passed in.
pub fn crc16(crc: u16, data: &[u8]) -> u16 {
    let mut crc = crc;
    for &b in data {
        crc ^= u16::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            };
        }
    }
    crc
}

/// An SDL joystick GUID: 16 bytes, rendered as 32 hex digits in stored order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Guid(pub [u8; 16]);

impl Guid {
    fn word(&self, i: usize) -> u16 {
        let lo = self.0.get(i * 2).copied().unwrap_or(0);
        let hi = self.0.get(i * 2 + 1).copied().unwrap_or(0);
        u16::from_le_bytes([lo, hi])
    }

    fn set_word(&mut self, i: usize, v: u16) {
        let [lo, hi] = v.to_le_bytes();
        if let Some(b) = self.0.get_mut(i * 2) {
            *b = lo;
        }
        if let Some(b) = self.0.get_mut(i * 2 + 1) {
            *b = hi;
        }
    }

    /// Whether the GUID uses the `bus, crc, vendor, 0, product, 0, version` layout.
    fn has_ids(&self) -> bool {
        self.word(3) == 0 && self.word(5) == 0
    }

    /// `SDL_CreateJoystickGUID(bus, vendor, product, version, NULL, name, 0, 0)`.
    ///
    /// Words (u16 LE): `bus, crc16(0, name), vendor, 0, product, 0, version, 0` when vendor and
    /// product are both non-zero; otherwise bytes 4.. hold the name, truncated to 11 bytes (SDL
    /// copies with `SDL_strlcpy` into 12 bytes, so byte 15 stays 0). The name ends at a NUL.
    pub fn for_linux(bus: u16, vendor: u16, product: u16, version: u16, name: &str) -> Guid {
        let name = name.as_bytes();
        let name = name.split(|&b| b == 0).next().unwrap_or(&[]);
        let mut g = Guid([0; 16]);
        g.set_word(0, bus);
        g.set_word(1, crc16(0, name));
        if vendor != 0 && product != 0 {
            g.set_word(2, vendor);
            g.set_word(4, product);
            g.set_word(6, version);
        } else {
            for (dst, src) in g.0.iter_mut().skip(4).zip(name.iter().take(11)) {
                *dst = *src;
            }
        }
        g
    }

    /// The name CRC (word 1); 0 for a GUID in the name layout.
    pub fn crc(&self) -> u16 {
        if self.has_ids() { self.word(1) } else { 0 }
    }

    /// Returns the GUID with its CRC replaced (unchanged in the name layout).
    #[must_use]
    pub fn with_crc(mut self, crc: u16) -> Guid {
        if self.has_ids() {
            self.set_word(1, crc);
        }
        self
    }

    /// The version (word 6); 0 for a GUID in the name layout.
    pub fn version(&self) -> u16 {
        if self.has_ids() { self.word(6) } else { 0 }
    }

    /// Returns the GUID with its version replaced (unchanged in the name layout).
    #[must_use]
    pub fn with_version(mut self, v: u16) -> Guid {
        if self.has_ids() {
            self.set_word(6, v);
        }
        self
    }

    /// The USB vendor id (word 2); 0 for a GUID in the name layout.
    pub fn vendor(&self) -> u16 {
        if self.has_ids() { self.word(2) } else { 0 }
    }

    /// The USB product id (word 4); 0 for a GUID in the name layout.
    pub fn product(&self) -> u16 {
        if self.has_ids() { self.word(4) } else { 0 }
    }
}

impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for Guid {
    type Err = SdlError;

    fn from_str(s: &str) -> Result<Self, SdlError> {
        let b = s.as_bytes();
        if b.len() != 32 {
            return Err(SdlError::BadGuid);
        }
        let mut out = [0u8; 16];
        let mut digits = b.iter().map(|&c| (c as char).to_digit(16));
        for dst in &mut out {
            let (Some(Some(hi)), Some(Some(lo))) = (digits.next(), digits.next()) else {
                return Err(SdlError::BadGuid);
            };
            *dst = (hi * 16 + lo) as u8;
        }
        Ok(Guid(out))
    }
}

/// Why a mapping line was rejected.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SdlError {
    /// The line starts with a comma: no GUID.
    MissingGuid,
    /// The GUID is not 32 hex digits (nor `xinput` / `default`).
    BadGuid,
    /// No second comma, or an empty name.
    MissingName,
    /// A field is not `key:value`, or `crc:` is not up to four hex digits.
    BadField(String),
    /// The line is longer than [`MAX_LINE_LEN`].
    LineTooLong,
    /// More than [`MAX_FIELDS`] fields.
    TooManyFields,
}

impl fmt::Display for SdlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SdlError::MissingGuid => f.write_str("mapping has no GUID"),
            SdlError::BadGuid => f.write_str("mapping GUID is not 32 hex digits"),
            SdlError::MissingName => f.write_str("mapping has no name"),
            SdlError::BadField(s) => write!(f, "bad mapping field {s:?}"),
            SdlError::LineTooLong => write!(f, "mapping line longer than {MAX_LINE_LEN} bytes"),
            SdlError::TooManyFields => write!(f, "mapping has more than {MAX_FIELDS} fields"),
        }
    }
}

impl std::error::Error for SdlError {}

/// One parsed mapping.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Mapping {
    /// The GUID, with the `crc:` field folded in.
    pub guid: Guid,
    /// The controller name.
    pub name: String,
    /// The remaining `key:value` pairs in order (no `platform`, `crc`, `hint`, `sdk`).
    pub fields: Vec<(String, String)>,
    /// The `platform:` value.
    pub platform: Option<String>,
    /// The `hint:` value (e.g. `!SDL_GAMECONTROLLER_USE_BUTTON_LABELS:=1`).
    pub hint: Option<String>,
    /// The `sdk>=:N` / `sdk<=:N` tokens, verbatim, joined with commas.
    pub sdk: Option<String>,
    /// The mapping body: every field as written except `crc:`, in order.
    pub line: String,
}

impl Mapping {
    /// The string `SDL_GetGamepadMappingForGUID` returns for `query` when this mapping matched, as
    /// SDL 3.2 builds it (checked against SDL 3.2.10 in the lab): the query's GUID, the name, the
    /// body as written, `crc:` when the mapping carries a CRC, then `platform:Linux` unless the body
    /// already names a platform.
    pub fn sdl_string(&self, query: Guid) -> String {
        let mut s = format!("{query},{},", self.name);
        if !self.line.is_empty() {
            s.push_str(&self.line);
            s.push(',');
        }
        if self.guid.crc() != 0 {
            s.push_str(&format!("crc:{:04x},", self.guid.crc()));
        }
        if self.platform.is_none() {
            s.push_str("platform:Linux,");
        }
        s
    }
}

/// `xinput` mapping GUID: SDL's XInput marker (byte 14 is `'x'`).
const XINPUT_GUID: Guid = Guid([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, b'x', 0]);

/// Parses one mapping line. Blank and `#` comment lines give `Ok(None)`.
pub fn parse_line(line: &str) -> Result<Option<Mapping>, SdlError> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    if line.len() > MAX_LINE_LEN {
        return Err(SdlError::LineTooLong);
    }
    let mut parts = line.split(',');
    let guid_text = parts.next().unwrap_or("").trim();
    if guid_text.is_empty() {
        return Err(SdlError::MissingGuid);
    }
    let mut guid = if guid_text.eq_ignore_ascii_case("default") {
        Guid([0; 16])
    } else if guid_text.eq_ignore_ascii_case("xinput") {
        XINPUT_GUID
    } else {
        guid_text.parse::<Guid>()?
    };
    let name = parts.next().ok_or(SdlError::MissingName)?.trim();
    if name.is_empty() {
        return Err(SdlError::MissingName);
    }

    let mut fields = Vec::new();
    let mut platform = None;
    let mut hint = None;
    let mut sdk: Option<String> = None;
    let mut kept: Vec<&str> = Vec::new();
    let mut count = 0usize;
    for tok in parts {
        let tok = tok.trim();
        if tok.is_empty() {
            continue;
        }
        count += 1;
        if count > MAX_FIELDS {
            return Err(SdlError::TooManyFields);
        }
        let (key, value) = match tok.split_once(':') {
            Some((k, v)) if !k.trim().is_empty() => (k.trim(), v.trim()),
            _ => return Err(SdlError::BadField(tok.to_string())),
        };
        match key {
            "crc" => {
                if value.is_empty()
                    || value.len() > 4
                    || !value.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(SdlError::BadField(tok.to_string()));
                }
                let crc = u16::from_str_radix(value, 16)
                    .map_err(|_| SdlError::BadField(tok.to_string()))?;
                guid = guid.with_crc(crc);
                continue;
            }
            "platform" => platform = Some(value.to_string()),
            "hint" => hint = Some(value.to_string()),
            "sdk>=" | "sdk<=" => {
                sdk = Some(match sdk {
                    Some(prev) => format!("{prev},{tok}"),
                    None => tok.to_string(),
                });
            }
            _ => fields.push((key.to_string(), value.to_string())),
        }
        kept.push(tok);
    }

    let text = kept.join(",");
    Ok(Some(Mapping {
        guid,
        name: name.to_string(),
        fields,
        platform,
        hint,
        sdk,
        line: text,
    }))
}

/// Parses a whole database; bad lines are reported with their 1-based line number.
pub fn parse_database(text: &str) -> (Vec<Mapping>, Vec<(usize, SdlError)>) {
    let mut maps = Vec::new();
    let mut errs = Vec::new();
    for (i, l) in text.lines().enumerate() {
        match parse_line(l) {
            Ok(Some(m)) => maps.push(m),
            Ok(None) => {}
            Err(e) => errs.push((i + 1, e)),
        }
    }
    (maps, errs)
}

/// SDL's `SDL_GAMEPAD_MAPPING_PRIORITY_*`, lowest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Priority {
    /// Built-in or database-file mapping.
    Default,
    /// Added through the API.
    Api,
    /// Added by the user (environment or hint).
    User,
}

/// How a lookup matched.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MatchKind {
    /// All 16 bytes equal.
    Exact,
    /// Equal once the CRC is ignored.
    CrcIgnored,
    /// Equal only with the version zeroed on both sides (second pass).
    VersionIgnored,
}

#[derive(Clone, Debug)]
struct Entry {
    mapping: Mapping,
    priority: Priority,
    source: u8,
}

/// An ordered set of mappings with SDL's add and lookup rules.
#[derive(Clone, Default, Debug)]
pub struct Database {
    entries: Vec<Entry>,
}

impl Database {
    /// An empty database.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of mappings held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no mapping is held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `SDL_PrivateAddMappingForGUID`: mappings for another platform are dropped (accepted when
    /// `platform:` is absent or `Linux`); a mapping with an existing GUID replaces it in place
    /// when `priority >=` the existing one's, otherwise it is discarded; new GUIDs are appended.
    pub fn add(&mut self, m: Mapping, priority: Priority, source: u8) {
        if let Some(p) = &m.platform
            && !p.eq_ignore_ascii_case("Linux")
        {
            return;
        }
        match self.entries.iter_mut().find(|e| e.mapping.guid == m.guid) {
            Some(e) => {
                if priority >= e.priority {
                    *e = Entry {
                        mapping: m,
                        priority,
                        source,
                    };
                }
            }
            None => self.entries.push(Entry {
                mapping: m,
                priority,
                source,
            }),
        }
    }

    /// Parses `text` and adds every mapping; returns the bad lines.
    pub fn add_text(
        &mut self,
        text: &str,
        priority: Priority,
        source: u8,
    ) -> Vec<(usize, SdlError)> {
        self.add_lines(text, priority, source, false)
    }

    /// Adds a mapping file as `SDL_AddGamepadMappingsFromFile` does: lines without a `platform:`
    /// field are skipped (a database file holds every platform's lines).
    pub fn add_file_text(
        &mut self,
        text: &str,
        priority: Priority,
        source: u8,
    ) -> Vec<(usize, SdlError)> {
        self.add_lines(text, priority, source, true)
    }

    fn add_lines(
        &mut self,
        text: &str,
        priority: Priority,
        source: u8,
        need_platform: bool,
    ) -> Vec<(usize, SdlError)> {
        let mut errs = Vec::new();
        for (i, l) in text.lines().enumerate() {
            match parse_line(l) {
                Ok(Some(m)) if need_platform && m.platform.is_none() => {}
                Ok(Some(m)) => self.add(m, priority, source),
                Ok(None) => {}
                Err(e) => errs.push((i + 1, e)),
            }
        }
        errs
    }

    /// `SDL_PrivateMatchGamepadMappingForGUID`.
    fn find(&self, guid: Guid, match_version: bool) -> Option<&Entry> {
        let crc = guid.crc();
        let mut query = guid.with_crc(0);
        if !match_version {
            query = query.with_version(0);
        }
        // As SDL_PrivateMatchGamepadMappingForGUID: a mapping whose CRC equals the query's wins at
        // once; otherwise the first CRC-less match.
        let mut best = None;
        for e in &self.entries {
            let mut mg = e.mapping.guid;
            if !match_version {
                mg = mg.with_version(0);
            }
            let mc = mg.crc();
            if crc != 0 {
                if mc != 0 && mc != crc {
                    continue;
                }
                mg = mg.with_crc(0);
            }
            if mg != query {
                continue;
            }
            if crc != 0 && mc == crc {
                return Some(e);
            }
            if best.is_none() {
                best = Some(e);
            }
        }
        best
    }

    /// `SDL_PrivateGetGamepadMappingForGUID(guid, false)`: a match with the version, then, when
    /// vendor and product are both non-zero, one without it. The all-zero GUID never matches.
    /// (SDL's last resort, generating a mapping for HIDAPI/XInput devices, is not modelled.)
    pub fn lookup(&self, guid: Guid) -> Option<(&Mapping, MatchKind, u8)> {
        if guid.0 == [0u8; 16] {
            return None;
        }
        if let Some(e) = self.find(guid, true) {
            let kind = if e.mapping.guid == guid {
                MatchKind::Exact
            } else {
                MatchKind::CrcIgnored
            };
            return Some((&e.mapping, kind, e.source));
        }
        if guid.vendor() != 0
            && guid.product() != 0
            && let Some(e) = self.find(guid, false)
        {
            return Some((&e.mapping, MatchKind::VersionIgnored, e.source));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DS_NAME: &str = "Sony Interactive Entertainment DualSense Wireless Controller";

    fn guid_str(crc: u16, tail: &str) -> String {
        format!("0300{:02x}{:02x}{tail}", crc & 0xff, crc >> 8)
    }

    #[test]
    fn crc16_vectors() {
        assert_eq!(crc16(0, b"123456789"), 0xBB3D);
        assert_eq!(crc16(0, b""), 0);
        assert_eq!(crc16(0xBB3D, b""), 0xBB3D);
    }

    #[test]
    fn linux_guid_dualsense() {
        let g = Guid::for_linux(3, 0x054c, 0x0ce6, 0x8111, DS_NAME);
        let crc = crc16(0, DS_NAME.as_bytes());
        assert_eq!(g.to_string(), guid_str(crc, "4c050000e60c000011810000"));
        assert_eq!(g.crc(), crc);
        assert_eq!(
            (g.vendor(), g.product(), g.version()),
            (0x054c, 0x0ce6, 0x8111)
        );
        assert_eq!(g.with_crc(0).crc(), 0);
        assert_eq!(g.with_version(0).version(), 0);
    }

    #[test]
    fn linux_guid_name_layout() {
        let g = Guid::for_linux(5, 0, 0x1234, 1, "Some Long Pad Name");
        assert_eq!(&g.0[4..15], b"Some Long P");
        assert_eq!(g.0[15], 0);
        assert_eq!((g.vendor(), g.product(), g.crc()), (0, 0, 0));
        assert_eq!(g.with_version(7), g);
    }

    #[test]
    fn guid_round_trip() {
        let g = Guid::for_linux(3, 0x054c, 0x0ce6, 0x8111, DS_NAME);
        assert_eq!(g.to_string().parse::<Guid>(), Ok(g));
        let up = g.to_string().to_uppercase();
        assert_eq!(up.parse::<Guid>(), Ok(g));
        assert_eq!("zz".parse::<Guid>(), Err(SdlError::BadGuid));
        assert_eq!("é".repeat(16).parse::<Guid>(), Err(SdlError::BadGuid));
    }

    const OLD: &str = "030000004c050000e60c000011810000";

    #[test]
    fn database_text() {
        let text = format!(
            "# comment\n\n\
             {OLD},PS5 Controller,a:b0,b:b1,platform:Linux,\n\
             030000004c050000e60c000011810000,Win,a:b0,platform:Windows,\n\
             0300aabb4c050000cc09000000000000,Crc Pad,a:b2,crc:1234,hint:!X:=1,sdk>=:29,platform:Linux\n"
        );
        let (maps, errs) = parse_database(&text);
        assert!(errs.is_empty());
        assert_eq!(maps.len(), 3);
        assert_eq!(maps[0].name, "PS5 Controller");
        assert_eq!(maps[0].fields.len(), 2);
        assert_eq!(maps[0].platform.as_deref(), Some("Linux"));
        assert_eq!(maps[2].guid.crc(), 0x1234);
        assert_eq!(maps[2].hint.as_deref(), Some("!X:=1"));
        assert_eq!(maps[2].sdk.as_deref(), Some("sdk>=:29"));
        assert_eq!(maps[2].fields, vec![("a".to_string(), "b2".to_string())]);
        let mut db = Database::new();
        assert!(db.add_text(&text, Priority::Default, 1).is_empty());
        assert_eq!(db.len(), 2); // the Windows line is skipped
    }

    #[test]
    fn special_guids() {
        let d = parse_line("default,*,a:b0").unwrap().unwrap();
        assert_eq!(d.guid.0, [0; 16]);
        let x = parse_line("XInput,*,a:b0").unwrap().unwrap();
        assert_eq!(x.guid.0[14], b'x');
        let mut db = Database::new();
        db.add(d, Priority::Default, 0);
        assert!(db.lookup(Guid([0; 16])).is_none());
    }

    #[test]
    fn priorities() {
        let a = parse_line(&format!("{OLD},A,a:b0")).unwrap().unwrap();
        let b = parse_line(&format!("{OLD},B,a:b1")).unwrap().unwrap();
        let mut db = Database::new();
        db.add(a.clone(), Priority::Default, 1);
        db.add(b.clone(), Priority::User, 2);
        let g = a.guid;
        assert_eq!(
            db.lookup(g).map(|r| (r.0.name.as_str(), r.2)),
            Some(("B", 2))
        );
        let mut db = Database::new();
        db.add(b, Priority::User, 2);
        db.add(a, Priority::Default, 1);
        assert_eq!(
            db.lookup(g).map(|r| (r.0.name.as_str(), r.2)),
            Some(("B", 2))
        );
        assert_eq!(db.len(), 1);
    }

    #[test]
    fn crc_specific_mapping_wins_over_an_earlier_crc_less_one() {
        let g = Guid::for_linux(3, 0x054c, 0x0ce6, 0x8111, "pad");
        let mut db = Database::new();
        db.add_text(
            &format!("{},plain,a:b0", g.with_crc(0)),
            Priority::Default,
            0,
        );
        db.add_text(&format!("{},specific,a:b1", g), Priority::Default, 1);
        let (m, kind, src) = db.lookup(g).unwrap();
        assert_eq!(
            (m.name.as_str(), kind, src),
            ("specific", MatchKind::Exact, 1)
        );
        // A file needs platform: on every line it adds.
        let mut db = Database::new();
        db.add_file_text(
            &format!("{g},nop,a:b0\n{g},yes,a:b0,platform:Linux,"),
            Priority::Api,
            0,
        );
        assert_eq!(db.lookup(g).unwrap().0.name, "yes");
        assert!(parse_line(&format!("{},x,crc:+1", g.with_crc(0))).is_err());
    }

    #[test]
    fn lookups() {
        let g = Guid::for_linux(3, 0x054c, 0x0ce6, 0x8111, DS_NAME);
        let old = g.with_crc(0);
        let mut db = Database::new();
        db.add_text(&format!("{old},Old,a:b0"), Priority::Default, 7);
        // Exact on an old-style query, CRC ignored on a new-style one.
        assert_eq!(db.lookup(old).map(|r| r.1), Some(MatchKind::Exact));
        let r = db.lookup(g).unwrap();
        assert_eq!((r.1, r.2), (MatchKind::CrcIgnored, 7));
        // Version ignored.
        let v = g.with_version(0x0001);
        assert_eq!(db.lookup(v).map(|r| r.1), Some(MatchKind::VersionIgnored));
        // A database CRC that differs: no match, at either pass.
        let mut db2 = Database::new();
        let other = g.with_crc(g.crc() ^ 1);
        db2.add_text(
            &format!("{old},New,a:b0,crc:{:04x}", other.crc()),
            Priority::Default,
            0,
        );
        assert!(db2.lookup(g).is_none());
        assert!(db2.lookup(v).is_none());
        // The same CRC matches exactly.
        let mut db3 = Database::new();
        db3.add_text(
            &format!("{old},Same,crc:{:04x}", g.crc()),
            Priority::Default,
            0,
        );
        assert_eq!(db3.lookup(g).map(|r| r.1), Some(MatchKind::Exact));
        // No vendor/product: no version fallback.
        let n = Guid::for_linux(5, 0, 0, 3, "Pad");
        let mut db4 = Database::new();
        db4.add_text(&format!("{n},Pad,a:b0"), Priority::Default, 0);
        assert_eq!(db4.lookup(n).map(|r| r.1), Some(MatchKind::Exact));
    }

    #[test]
    fn malformed_lines() {
        let long = format!("{OLD},N,{}", "a:b0,".repeat(2000));
        let text = format!(
            "{OLD}\n,N,a:b0\nzz,N\n{OLD},,a:b0\n{OLD},N,bogus\n{OLD},N,crc:xyz\n{OLD},Ok,a:b0\n{long}\n"
        );
        let (maps, errs) = parse_database(&text);
        assert_eq!(maps.len(), 1);
        let lines: Vec<usize> = errs.iter().map(|e| e.0).collect();
        assert_eq!(lines, vec![1, 2, 3, 4, 5, 6, 8]);
        assert_eq!(errs[0].1, SdlError::MissingName);
        assert_eq!(errs[1].1, SdlError::MissingGuid);
        assert_eq!(errs[2].1, SdlError::BadGuid);
        assert_eq!(errs[3].1, SdlError::MissingName);
        assert_eq!(errs[4].1, SdlError::BadField("bogus".into()));
        assert_eq!(errs[6].1, SdlError::LineTooLong);
        let many = format!("{OLD},N,{}", "a:b0,".repeat(300));
        assert_eq!(parse_line(&many), Err(SdlError::TooManyFields));
        assert!(!errs[0].1.to_string().is_empty());
    }
}
