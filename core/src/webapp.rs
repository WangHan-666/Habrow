//! The files of a site that is opened as an app of its own.

/// An `.ico` holding one PNG, which Windows reads since Vista. `None` for anything that is
/// not a PNG of at most 256 pixels a side.
pub fn ico(png: &[u8]) -> Option<Vec<u8>> {
    if png.len() < 24 || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let side = |at: usize| {
        let pixels = u32::from_be_bytes(png[at..at + 4].try_into().ok()?);
        // The directory writes 256 as zero.
        (1..=256).contains(&pixels).then_some((pixels % 256) as u8)
    };
    let (width, height) = (side(16)?, side(20)?);
    let mut out = vec![0, 0, 1, 0, 1, 0, width, height, 0, 0, 1, 0, 32, 0];
    out.extend(u32::try_from(png.len()).ok()?.to_le_bytes());
    out.extend(22u32.to_le_bytes());
    out.extend_from_slice(png);
    Some(out)
}

/// A file name made of a page's title, or of `host` when the title leaves nothing usable.
pub fn file_name(title: &str, host: &str) -> String {
    let clean = |text: &str| {
        let kept: String = text
            .chars()
            .map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { ' ' } else { c })
            .take(60)
            .collect();
        let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
        kept.trim_end_matches(['.', ' ']).to_string()
    };
    let mut name = clean(title);
    if name.is_empty() {
        name = clean(host);
    }
    // Names that Windows keeps for devices, with or without an extension.
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "" | "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if device { format!("Site {name}").trim_end().to_string() } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_wraps_the_picture() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(32u32.to_be_bytes());
        png.extend(256u32.to_be_bytes());
        let icon = ico(&png).unwrap();
        assert_eq!(&icon[..8], [0, 0, 1, 0, 1, 0, 32, 0]);
        assert_eq!(&icon[14..18], (png.len() as u32).to_le_bytes());
        assert_eq!(&icon[22..], png);
        assert!(ico(b"GIF89a").is_none());
    }

    #[test]
    fn a_title_becomes_a_file_name() {
        assert_eq!(file_name(r#"a/b: "c"?  d."#, "x.org"), "a b c d");
        assert_eq!(file_name(" ?? ", "x.org"), "x.org");
        assert_eq!(file_name("con", "x.org"), "Site con");
        assert_eq!(file_name("COM1.txt", "x.org"), "Site COM1.txt");
        assert_eq!(file_name(&"é".repeat(100), "x.org").chars().count(), 60);
    }
}
