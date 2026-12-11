//! Reading images (and text) straight from the system clipboard.
//!
//! Terminals only forward *text* on paste, so a screenshot copied in Spectacle never
//! reaches the app as a paste event. Like Claude Code, we read the clipboard ourselves
//! on ctrl+v, via `wl-paste` on Wayland or `xclip` on X11.

use std::process::{Command, Stdio};

/// Anthropic's per-image limit is 5 MB of base64, about 3.75 MB of raw bytes.
const MAX_BYTES: usize = 3_700_000;
const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp", "image/gif"];

pub struct Image {
    pub media: &'static str,
    pub data: Vec<u8>,
}

impl Image {
    pub fn dims(&self) -> Option<(u32, u32)> {
        let d = &self.data;
        if d.len() >= 24 && d.starts_with(b"\x89PNG\r\n\x1a\n") {
            let be = |i: usize| u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
            return Some((be(16), be(20)));
        }
        None
    }

    pub fn describe(&self) -> String {
        let kb = self.data.len() as f64 / 1024.0;
        let size = if kb >= 1024.0 { format!("{:.1} MB", kb / 1024.0) } else { format!("{kb:.0} KB") };
        match self.dims() {
            Some((w, h)) => format!("{w}×{h} · {size}"),
            None => size,
        }
    }
}

fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

fn run(cmd: &str, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
}

fn types() -> Vec<String> {
    let raw = if wayland() {
        run("wl-paste", &["--list-types"])
    } else {
        run("xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"])
    };
    raw.map(|b| String::from_utf8_lossy(&b).lines().map(|l| l.trim().to_string()).collect())
        .unwrap_or_default()
}

fn get(mime: &str) -> Option<Vec<u8>> {
    if wayland() {
        run("wl-paste", &["--no-newline", "--type", mime])
    } else {
        run("xclip", &["-selection", "clipboard", "-t", mime, "-o"])
    }
}

/// `Ok(None)` when the clipboard holds no image.
pub fn image() -> Result<Option<Image>, String> {
    let types = types();
    let has = |t: &str| types.iter().any(|x| x == t);
    let Some(&media) = IMAGE_TYPES.iter().find(|t| has(t)) else { return Ok(None) };
    let mut img = Image { media, data: get(media).ok_or("Couldn't read the image from the clipboard")? };
    // big screenshots: ask the clipboard owner for a JPEG instead (KDE/Qt converts on request)
    if img.data.len() > MAX_BYTES && media != "image/jpeg" && has("image/jpeg")
        && let Some(jpg) = get("image/jpeg")
    {
        img = Image { media: "image/jpeg", data: jpg };
    }
    if img.data.len() > MAX_BYTES {
        return Err(format!("Image is too large ({}); the limit is about 3.7 MB", img.describe()));
    }
    Ok(Some(img))
}

pub fn text() -> Option<String> {
    let b = if wayland() {
        run("wl-paste", &["--no-newline", "--type", "text/plain;charset=utf-8"]).or_else(|| run("wl-paste", &["--no-newline"]))
    } else {
        run("xclip", &["-selection", "clipboard", "-o"])
    }?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

/// A pasted/dropped path to an image file (e.g. dragging a file onto the terminal).
pub fn image_from_path(s: &str) -> Option<Result<Image, String>> {
    let s = s.trim().trim_matches(|c| c == '\'' || c == '"');
    if s.contains('\n') {
        return None;
    }
    let s = s.strip_prefix("file://").unwrap_or(s).replace("\\ ", " ");
    let path = match s.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()?.join(rest),
        None => std::path::PathBuf::from(&s),
    };
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let media = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    };
    if !path.is_file() {
        return None;
    }
    Some(match std::fs::read(&path) {
        Ok(data) if data.len() > MAX_BYTES => {
            Err(format!("Image is too large ({:.1} MB); the limit is about 3.7 MB", data.len() as f64 / 1048576.0))
        }
        Ok(data) => Ok(Image { media, data }),
        Err(e) => Err(format!("Couldn't read {}: {e}", path.display())),
    })
}
