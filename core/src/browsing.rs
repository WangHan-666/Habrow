//! Small rules about downloads, zoom and DNS.

/// Files that can run code. The browser never opens these itself.
pub fn is_risky(path: &str) -> bool {
    const RISKY: [&str; 28] = [
        "appx", "bat", "chm", "cmd", "com", "cpl", "exe", "hta", "img", "iso", "jar", "js", "jse", "lnk",
        "msc", "msi", "msix", "msp", "pif", "ps1", "reg", "scr", "url", "vbe", "vbs", "vhd", "wsf", "wsh",
    ];
    // Windows ignores trailing dots and spaces when it opens a file.
    let name = path.trim_end_matches(['.', ' ']);
    name.rsplit_once('.').is_some_and(|(_, ext)| RISKY.contains(&ext.to_ascii_lowercase().as_str()))
}

pub fn format_size(bytes: i64) -> String {
    let bytes = bytes.max(0) as f64;
    if bytes < 1024.0 {
        format!("{bytes} B")
    } else if bytes < 1024.0 * 1024.0 {
        format!("{:.0} KB", bytes / 1024.0)
    } else if bytes < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", bytes / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes / (1024.0 * 1024.0 * 1024.0))
    }
}

const ZOOM: [f64; 17] =
    [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];

/// The next step up or down from `current`, as in other browsers.
pub fn zoom_step(current: f64, up: bool) -> f64 {
    let next = if up {
        ZOOM.iter().find(|z| **z > current + 0.001)
    } else {
        ZOOM.iter().rev().find(|z| **z < current - 0.001)
    };
    next.copied().unwrap_or(current)
}

/// Edits the profile's "Local State" preferences so the web engine uses the
/// DNS over HTTPS server `template`, or the system resolver if `None`.
/// Returns the new file text, or `None` to leave the file as it is.
pub fn dns_preference(existing: Option<&str>, template: Option<&str>) -> Option<String> {
    let mut state: serde_json::Value = match existing {
        Some(text) => serde_json::from_str(text).ok()?,
        None => serde_json::json!({}),
    };
    let object = state.as_object_mut()?;
    match template {
        Some(template) => {
            let wanted = serde_json::json!({ "mode": "secure", "templates": template });
            if object.get("dns_over_https") == Some(&wanted) {
                return None;
            }
            object.insert("dns_over_https".into(), wanted);
        }
        None => {
            object.remove("dns_over_https")?;
        }
    }
    Some(state.to_string())
}
