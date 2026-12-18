// SPDX-License-Identifier: MIT OR Apache-2.0
//! Stick drift (phase 5.3), an opt-in (`ProbeOptions::drift_sample`): each pad's stick axes at
//! rest against the deadzone the driver declares. The rest position is the kernel's last value
//! (`EVIOCGABS`); with a non-zero sample length it is the mean of the axis' events over that time,
//! when there were any. Only gamepads and joysticks are read, never keyboards or mice.

use std::time::Duration;

use inputcaps_model::{
    Device, DeviceClass, LayerKind, NodeKind, NodeRole, Provenance, Source, StickRest,
    UnknownReason, Value,
};

use crate::evdev::StickRead;

/// The stick axes and their codes; triggers and hats rest at an end, not the centre.
const STICKS: [(&str, u32); 4] = [("ABS_X", 0), ("ABS_Y", 1), ("ABS_RX", 3), ("ABS_RY", 4)];

/// The drift threshold: the offset passes the driver's deadzone (`flat`), twice its noise filter
/// (`fuzz`), and 8 % of half the range.
pub(crate) const THRESHOLD_PERCENT: i64 = 8;

/// One axis assessed.
pub(crate) fn assess(axis: &str, r: &StickRead) -> StickRest {
    let [value, min, max, fuzz, flat] = r.info;
    let (sum, n) = r.sampled;
    let sampled = n > 0;
    let rest = if sampled {
        (sum / n as i64) as i32
    } else {
        value
    };
    let half = ((max as i64 - min as i64) / 2).max(1);
    let center = min as i64 + half;
    let offset = (rest as i64 - center).abs();
    StickRest {
        axis: axis.to_string(),
        center: center as i32,
        rest,
        flat,
        fuzz,
        offset_percent: ((offset * 100 + half / 2) / half).min(100) as u8,
        sampled,
        drifting: offset > flat as i64
            && offset > 2 * fuzz as i64
            && offset * 100 >= THRESHOLD_PERCENT * half,
    }
}

fn is_pad(d: &Device) -> bool {
    matches!(
        d.class.known(),
        Some(DeviceClass::Gamepad | DeviceClass::Joystick)
    )
}

/// A pad to read: its index, event node and stick axes (name, code).
type Todo = (usize, String, Vec<(String, u32)>);

/// Reads the sticks of every pad (live only) and fills `drift`.
pub(crate) fn read(devices: &mut [Device], sample: Duration, at: u64) {
    let mut todo: Vec<Todo> = vec![];
    let mut none: Vec<usize> = vec![];
    for (i, d) in devices.iter().enumerate().filter(|(_, d)| is_pad(d)) {
        let node = d.nodes.iter().find_map(|n| {
            // The pad's own node: a touchpad or motion node of the same pad has X/Y axes too, and
            // is neither a stick nor to be read.
            if n.kind != NodeKind::Evdev || n.role != NodeRole::Primary {
                return None;
            }
            let caps = n.capabilities.as_ref()?.known()?;
            let axes: Vec<(String, u32)> = STICKS
                .iter()
                .filter(|(name, _)| caps.abs_axes.iter().any(|a| a == name))
                .map(|(name, code)| (name.to_string(), *code))
                .collect();
            (!axes.is_empty()).then(|| (n.path.clone(), axes))
        });
        match node {
            Some((path, axes)) => todo.push((i, path, axes)),
            None => none.push(i),
        }
    }
    for i in none {
        devices[i].drift = Some(Value::unknown(
            UnknownReason::NotExposed,
            Some("no event node with stick axes (capabilities not read?)".to_string()),
        ));
    }
    let request: Vec<(String, Vec<u32>)> = todo
        .iter()
        .map(|(_, p, a)| (p.clone(), a.iter().map(|(_, c)| *c).collect()))
        .collect();
    let mut read = crate::evdev::read_sticks(&request, sample);
    let what = if sample.is_zero() {
        "EVIOCGABS (value, flat, fuzz)".to_string()
    } else {
        format!(
            "EVIOCGABS (value, flat, fuzz) and a {} ms sample of EV_ABS events",
            sample.as_millis()
        )
    };
    for (i, path, axes) in todo {
        devices[i].drift = Some(match read.remove(&path) {
            Some(Ok(m)) => Value::measured(
                axes.iter()
                    .filter_map(|(name, code)| m.get(code).map(|r| assess(name, r)))
                    .collect(),
                Provenance {
                    layer: LayerKind::Device,
                    source: Source::api("evdev", what.clone()),
                    read_at_ms: at,
                },
            ),
            Some(Err(e)) => Value::unknown(UnknownReason::ReadError, Some(e)),
            None => Value::unknown(UnknownReason::ReadError, None),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(value: i32, fuzz: i32, flat: i32, sampled: (i64, u32)) -> StickRead {
        StickRead {
            info: [value, -32768, 32767, fuzz, flat],
            sampled,
        }
    }

    #[test]
    fn centred_stick_doesnt_drift() {
        let a = assess("ABS_X", &r(100, 16, 128, (0, 0)));
        assert!(!a.drifting);
        assert_eq!(a.offset_percent, 0);
    }

    #[test]
    fn offset_beyond_deadzone_drifts() {
        let a = assess("ABS_X", &r(9830, 16, 128, (0, 0)));
        assert!(a.drifting, "{a:?}");
        assert_eq!(a.offset_percent, 30);
    }

    #[test]
    fn small_offset_inside_threshold() {
        // Past flat but under 8 % of half the range.
        assert!(!assess("ABS_X", &r(2000, 16, 128, (0, 0))).drifting);
    }

    #[test]
    fn wide_deadzone_absorbs_offset() {
        assert!(!assess("ABS_Y", &r(9830, 16, 12000, (0, 0))).drifting);
    }

    #[test]
    fn sample_mean_wins() {
        let a = assess("ABS_RX", &r(0, 16, 128, (9830 * 10, 10)));
        assert!(a.sampled && a.drifting);
    }
}
