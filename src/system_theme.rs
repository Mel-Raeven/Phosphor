//! Follows the desktop's light/dark preference via the freedesktop settings portal
//! (works on KDE, GNOME and most modern Linux desktops). Uses `gdbus` so no D-Bus
//! crate is needed; if it's missing, auto-theming quietly does nothing.

use std::process::Stdio;

use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::mpsc::UnboundedSender,
};

use crate::app::AppEvent;

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

/// `Some(true)` = prefers dark, `Some(false)` = prefers light, `None` = unknown/no preference.
fn parse(s: &str) -> Option<bool> {
    let i = s.find("uint32 ")?;
    match s[i + 7..].chars().next()? {
        '1' => Some(true),
        '2' => Some(false),
        _ => None,
    }
}

/// Read the current preference synchronously (fast; used at startup to avoid a flash).
pub fn read_now() -> Option<bool> {
    let out = std::process::Command::new("gdbus")
        .args([
            "call", "--session", "--dest", DEST, "--object-path", PATH,
            "--method", "org.freedesktop.portal.Settings.ReadOne",
            "org.freedesktop.appearance", "color-scheme",
        ])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    parse(&String::from_utf8_lossy(&out.stdout))
}

async fn read_async() -> Option<bool> {
    let out = Command::new("gdbus")
        .args([
            "call", "--session", "--dest", DEST, "--object-path", PATH,
            "--method", "org.freedesktop.portal.Settings.ReadOne",
            "org.freedesktop.appearance", "color-scheme",
        ])
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .output()
        .await
        .ok()?;
    parse(&String::from_utf8_lossy(&out.stdout))
}

/// Watch for changes and send `AppEvent::SystemDark` whenever the preference flips.
///
/// Two sources: the portal's SettingChanged signal (instant), plus a light 2s poll,
/// because some theme switchers (e.g. Koi) rewrite KDE's colour scheme without the
/// portal emitting a signal. The app ignores repeats of an unchanged value.
pub fn watch(tx: UnboundedSender<AppEvent>) {
    let poll_tx = tx.clone();
    tokio::spawn(async move {
        let mut last = None;
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(2));
        loop {
            tick.tick().await;
            let Some(dark) = read_async().await else {
                // no gdbus / no portal: stop polling
                if last.is_none() {
                    return;
                }
                continue;
            };
            if last != Some(dark) {
                last = Some(dark);
                if poll_tx.send(AppEvent::SystemDark(dark)).is_err() {
                    return;
                }
            }
        }
    });
    tokio::spawn(async move {
        let Ok(mut child) = Command::new("gdbus")
            .args(["monitor", "--session", "--dest", DEST, "--object-path", PATH])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        else {
            return;
        };
        let Some(stdout) = child.stdout.take() else { return };
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.contains("org.freedesktop.appearance") && line.contains("color-scheme") {
                if let Some(dark) = parse(&line) {
                    if tx.send(AppEvent::SystemDark(dark)).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = child.kill().await;
    });
}
