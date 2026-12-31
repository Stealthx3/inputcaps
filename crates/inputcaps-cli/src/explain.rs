// SPDX-License-Identifier: LGPL-2.1-or-later
//! `inputcaps explain`: the snapshot as a report a person reads. One block per device (identity,
//! nodes, origin and shadow link, one line per input path with each layer's state) followed by
//! its findings, each naming the layer at fault; then the system-wide findings.

use std::fmt::Write as _;

use inputcaps_model::{
    Availability, Device, DeviceName, Finding, NodeRole, Origin, Snapshot, Transport, UnknownReason,
};

fn snake<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|j| j.as_str().map(String::from))
        .unwrap_or_default()
}

fn name(d: &Device) -> String {
    match d.identity.name.known() {
        Some(DeviceName::Plain(n)) => n.clone(),
        Some(DeviceName::Personal(_)) => "(personal name, redacted)".into(),
        None => d.id.0.clone(),
    }
}

/// Whether an input path ends at the app. What wasn't found out isn't a "no".
fn reaches(a: &Availability) -> String {
    match a {
        Availability::Read => "yes".into(),
        Availability::Partial => "partly known".into(),
        Availability::Unknown { reason, .. } => {
            let answer = match reason {
                UnknownReason::Timeout
                | UnknownReason::ParseError
                | UnknownReason::ReadError
                | UnknownReason::NotImplemented
                | UnknownReason::NotRequested
                | UnknownReason::Internal => "not known",
                _ => "no",
            };
            format!("{answer} ({})", snake(reason))
        }
    }
}

fn mark(a: &Availability) -> &'static str {
    match a {
        Availability::Read => "ok",
        Availability::Partial => "partial",
        Availability::Unknown { .. } => "unknown",
    }
}

fn node_line(d: &Device) -> String {
    let mut parts = vec![];
    for n in &d.nodes {
        let base = n.path.rsplit('/').next().unwrap_or(&n.path);
        let role = match n.role {
            NodeRole::Primary => "",
            NodeRole::Motion => "motion ",
            NodeRole::Touchpad => "touchpad ",
            NodeRole::Keys => "keys ",
            NodeRole::Unknown => "",
        };
        let access = match &n.access {
            Availability::Read => String::new(),
            Availability::Partial => " (partial)".into(),
            Availability::Unknown { reason, .. } => format!(" ({})", snake(reason)),
        };
        parts.push(format!("{role}{base}{access}"));
    }
    if let Some(b) = d.battery.as_ref().and_then(|b| b.known()) {
        match (b.capacity_percent, &b.capacity_level) {
            (Some(p), _) => parts.push(format!("battery {p} %")),
            (None, Some(l)) => parts.push(format!("battery {l}")),
            _ => {}
        }
    }
    parts.join(" · ")
}

fn finding(out: &mut String, f: &Finding, indent: &str) {
    let _ = writeln!(
        out,
        "{indent}{} {}  layer: {}{}",
        snake(&f.severity),
        f.code.0,
        snake(&f.layer),
        if f.confidence == inputcaps_model::Confidence::Inferred {
            "  (inferred)"
        } else {
            ""
        }
    );
    let ev: Vec<String> = f
        .evidence
        .iter()
        .map(|e| format!("{}={}", e.label, e.value))
        .collect();
    if !ev.is_empty() {
        let _ = writeln!(out, "{indent}  evidence: {}", ev.join(", "));
    }
    if !f.related.is_empty() {
        let ids: Vec<&str> = f.related.iter().map(|r| r.0.as_str()).collect();
        let _ = writeln!(out, "{indent}  related: {}", ids.join(", "));
    }
    if let Some(h) = &f.hint {
        let _ = writeln!(out, "{indent}  fix: {}", h.text);
    }
}

/// Renders the report.
pub fn render(s: &Snapshot) -> String {
    let mut out = String::new();
    for d in &s.devices {
        let ids = match (d.identity.vendor.known(), d.identity.product.known()) {
            (Some(v), Some(p)) => format!("{v:04x}:{p:04x}"),
            _ => "????:????".into(),
        };
        let transport = match d.transport.known() {
            Some(Transport::Other(bus)) => bus.clone(),
            Some(t) => snake(t),
            None => "transport not known".into(),
        };
        let driver = d
            .driver
            .as_ref()
            .and_then(|v| v.known())
            .map(|x| format!("   driver {}", x.name))
            .unwrap_or_default();
        let class = d.class.known().map(snake).unwrap_or_default();
        let _ = writeln!(out, "{}   {class} · {transport}  {ids}{driver}", name(d));
        let _ = writeln!(out, "  id      {}", d.id.0);
        let origin = match &d.origin {
            Origin::Physical => "physical".to_string(),
            Origin::Virtual { via, creator } => match creator.as_ref().and_then(|c| c.known()) {
                Some(c) => format!("virtual ({}, created by {})", snake(via), snake(c)),
                None => format!("virtual ({})", snake(via)),
            },
        };
        let shadow = d
            .shadow_of
            .as_ref()
            .map(|l| format!(", shadow of {} ({})", l.device.0, l.evidence))
            .unwrap_or_default();
        let _ = writeln!(out, "  origin  {origin}{shadow}");
        let nodes = node_line(d);
        // Windows has no nodes: then this is the battery alone.
        if !nodes.is_empty() && d.nodes.is_empty() {
            let _ = writeln!(out, "  {nodes}");
        } else if !nodes.is_empty() {
            let _ = writeln!(out, "  nodes   {nodes}");
        }
        if let Some(axes) = d.drift.as_ref().and_then(|v| v.known()) {
            let line: Vec<String> = axes
                .iter()
                .map(|a| {
                    format!(
                        "{} {} %{}",
                        a.axis,
                        a.offset_percent,
                        if a.drifting { " (drift)" } else { "" }
                    )
                })
                .collect();
            let _ = writeln!(out, "  sticks  {}", line.join(" · "));
        }
        for p in &d.paths {
            let hops: Vec<String> = p
                .hops
                .iter()
                .map(|h| {
                    let loss = if h.losses.is_empty() {
                        String::new()
                    } else {
                        let k: Vec<String> = h.losses.iter().map(|l| snake(&l.kind)).collect();
                        format!(" [{}]", k.join(", "))
                    };
                    format!("{} {}{loss}", snake(&h.layer), mark(&h.availability))
                })
                .collect();
            let reaches = reaches(&p.reaches_app);
            let dup = if p.duplicates.is_empty() {
                String::new()
            } else {
                let ids: Vec<&str> = p.duplicates.iter().map(|x| x.0.as_str()).collect();
                format!("; duplicated by {}", ids.join(", "))
            };
            let _ = writeln!(
                out,
                "  path {:<10} {}  → reaches the app: {reaches}{dup}",
                format!("{}:", snake(&p.app_api)),
                hops.join(" → ")
            );
        }
        for f in s
            .findings
            .iter()
            .filter(|f| f.device.as_ref() == Some(&d.id))
        {
            finding(&mut out, f, "  ");
        }
        out.push('\n');
    }
    let system: Vec<&Finding> = s.findings.iter().filter(|f| f.device.is_none()).collect();
    if !system.is_empty() {
        let _ = writeln!(out, "System");
        for f in system {
            finding(&mut out, f, "  ");
        }
        out.push('\n');
    }
    let unknown: Vec<String> = s
        .layers
        .iter()
        .filter_map(|l| match &l.availability {
            Availability::Unknown { reason, detail } => Some(format!(
                "{} ({}{})",
                snake(&l.layer),
                snake(reason),
                detail
                    .as_ref()
                    .map(|d| format!(": {d}"))
                    .unwrap_or_default()
            )),
            _ => None,
        })
        .collect();
    if !unknown.is_empty() {
        let _ = writeln!(out, "Not read: {}", unknown.join("; "));
    }
    let n = s.findings.len();
    let _ = writeln!(out, "{} device(s), {n} finding(s).", s.devices.len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_not_found_out_is_not_a_no() {
        let unknown = |reason| Availability::Unknown {
            reason,
            detail: None,
        };
        assert_eq!(reaches(&Availability::Read), "yes");
        assert_eq!(
            reaches(&unknown(UnknownReason::NotExposed)),
            "no (not_exposed)"
        );
        assert_eq!(
            reaches(&unknown(UnknownReason::Timeout)),
            "not known (timeout)"
        );
        assert_eq!(
            reaches(&unknown(UnknownReason::NotRequested)),
            "not known (not_requested)"
        );
    }
}
