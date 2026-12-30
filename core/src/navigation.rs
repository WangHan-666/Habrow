//! Which addresses a tab may be taken to. A page moves the tab with scripts as well as
//! the user with the address bar, so the list is short and everything else is stopped.

/// Whether a navigation goes ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Cancel,
}

/// Web pages may open web pages, their own `blob:` and `filesystem:` documents and the two
/// empty documents. Everything else is cancelled: `javascript:`, `data:`, `vbscript:`,
/// `shell:`, `search:`, `view-source:`, other programs' schemes and anything unknown.
/// A `file:` address goes ahead only when the user typed it (`typed`), never because a
/// page sent the tab there.
pub fn check(uri: &str, typed: bool) -> Verdict {
    let (scheme, rest) = split(uri);
    let allowed = match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" | "blob" | "filesystem" => true,
        // The empty documents may differ in case and carry a fragment.
        "about" => rest
            .split(['?', '#'])
            .next()
            .is_some_and(|page| page.eq_ignore_ascii_case("blank") || page.eq_ignore_ascii_case("srcdoc")),
        "file" => typed,
        _ => false,
    };
    if allowed { Verdict::Allow } else { Verdict::Cancel }
}

/// True if the address names a local file, which a page may not open by itself.
pub fn is_local_file(uri: &str) -> bool {
    split(uri).0.eq_ignore_ascii_case("file")
}

/// The scheme and what follows its colon. Leading whitespace and control characters are
/// ignored, as browsers do. Any other control character stays in the scheme, where it
/// keeps the address from matching one that is allowed.
fn split(uri: &str) -> (&str, &str) {
    let uri = uri.trim_start_matches(|c: char| c.is_whitespace() || c.is_control());
    match uri.split_once(':') {
        Some((scheme, rest)) if !scheme.is_empty() => (scheme, rest),
        _ => ("", uri),
    }
}
