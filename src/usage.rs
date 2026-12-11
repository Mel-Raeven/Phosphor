//! Plan usage limits, fed by the CLI's `rate_limit_event` stream messages.
//!
//! These only arrive when `claude` is signed in with a claude.ai subscription
//! (Pro/Max/Team); API-key sessions never emit them.

use std::time::Instant;

use chrono::{Local, TimeZone};
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Window {
    /// Key as reported by the CLI, e.g. `five_hour`, `seven_day`.
    pub kind: String,
    /// Fraction used, 0.0..=1.0 (may exceed 1.0 when over the limit).
    pub used: f32,
    /// Unix seconds.
    pub resets_at: Option<i64>,
    /// `allowed`, `allowed_warning`, `rejected`.
    pub status: String,
}

impl Window {
    pub fn left(&self) -> f32 {
        (1.0 - self.used).max(0.0)
    }

    /// Short label for the status bar.
    pub fn short(&self) -> String {
        match self.kind.as_str() {
            "five_hour" => "5h".into(),
            "seven_day" => "week".into(),
            k => k.strip_prefix("seven_day_").map(|m| format!("wk·{m}")).unwrap_or_else(|| k.into()),
        }
    }

    /// Long label for the usage panel.
    pub fn title(&self) -> String {
        match self.kind.as_str() {
            "five_hour" => "Current session · 5 hours".into(),
            "seven_day" => "Weekly · all models".into(),
            k => match k.strip_prefix("seven_day_") {
                Some(m) => format!("Weekly · {}", capitalize(m)),
                None => k.replace('_', " "),
            },
        }
    }

    /// "resets in 3h 12m · 15:30" style text.
    pub fn reset_text(&self) -> Option<String> {
        let at = self.resets_at?;
        let secs = at - chrono::Utc::now().timestamp();
        let when = Local.timestamp_opt(at, 0).single()?;
        let clock = if secs < 20 * 3600 {
            when.format("%H:%M").to_string()
        } else {
            when.format("%a %H:%M").to_string()
        };
        if secs <= 0 {
            return Some(format!("reset due · {clock}"));
        }
        Some(format!("resets in {} · {clock}", fmt_dur(secs)))
    }
}

#[derive(Default)]
pub struct Usage {
    pub windows: Vec<Window>,
    pub using_overage: bool,
    pub updated: Option<Instant>,
}

impl Usage {
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    fn upsert(&mut self, w: Window) {
        match self.windows.iter_mut().find(|x| x.kind == w.kind) {
            Some(x) => *x = w,
            None => self.windows.push(w),
        }
        self.windows.sort_by_key(|w| order(&w.kind));
    }

    /// Apply a `rate_limit_info` object. Returns the windows whose status
    /// just changed to something other than `allowed`, so the caller can warn.
    pub fn apply(&mut self, info: &Value) -> Vec<Window> {
        let before: Vec<(String, String)> = self.windows.iter().map(|w| (w.kind.clone(), w.status.clone())).collect();
        if let Some(ws) = info["unifiedWindows"].as_object() {
            for (k, v) in ws {
                if let Some(w) = parse(k, v) {
                    self.upsert(w);
                }
            }
        }
        // Older CLIs only report the single window that triggered the event.
        if let Some(k) = info["rateLimitType"].as_str()
            && let Some(w) = parse(k, info)
        {
            self.upsert(w);
        }
        if let Some(b) = info["isUsingOverage"].as_bool() {
            self.using_overage = b;
        }
        self.updated = Some(Instant::now());
        self.windows
            .iter()
            .filter(|w| w.status != "allowed")
            .filter(|w| !before.iter().any(|(k, s)| *k == w.kind && *s == w.status))
            .cloned()
            .collect()
    }
}

fn parse(kind: &str, v: &Value) -> Option<Window> {
    let used = v["utilization"].as_f64()? as f32;
    Some(Window {
        kind: kind.to_string(),
        used: used.max(0.0),
        resets_at: v["resetsAt"].as_i64(),
        status: v["status"].as_str().unwrap_or("allowed").to_string(),
    })
}

fn order(kind: &str) -> u8 {
    match kind {
        "five_hour" => 0,
        "seven_day" => 1,
        _ => 2,
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

pub fn fmt_dur(secs: i64) -> String {
    let m = secs / 60;
    match m {
        0 => "<1m".into(),
        1..=59 => format!("{m}m"),
        60..=1439 => format!("{}h {:02}m", m / 60, m % 60),
        _ => format!("{}d {}h", m / 1440, (m % 1440) / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_unified_windows() {
        let mut u = Usage::default();
        let info = json!({
            "status": "allowed", "resetsAt": 1796651400, "rateLimitType": "five_hour",
            "isUsingOverage": false,
            "unifiedWindows": {
                "seven_day": {"utilization": 0.01, "resetsAt": 1796950800, "status": "allowed"},
                "five_hour": {"utilization": 0.08, "resetsAt": 1796651400, "status": "allowed"}
            }
        });
        assert!(u.apply(&info).is_empty());
        assert_eq!(u.windows.len(), 2);
        assert_eq!(u.windows[0].kind, "five_hour");
        assert!((u.windows[0].left() - 0.92).abs() < 1e-4);

        let warn = json!({"unifiedWindows": {"five_hour": {"utilization": 0.91, "status": "allowed_warning"}}});
        let changed = u.apply(&warn);
        assert_eq!(changed.len(), 1);
        assert!(u.apply(&warn).is_empty(), "same status twice should not re-warn");
    }
}
