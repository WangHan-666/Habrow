use url::{Url, form_urlencoded};

/// Turns address bar input into the URL to navigate to. `search` contains `%s`.
/// `javascript:` and `data:` are searched, never executed.
pub fn resolve(input: &str, search: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    let lower = input.to_ascii_lowercase();
    if ["http://", "https://", "file://", "about:"].iter().any(|s| lower.starts_with(s)) {
        if let Ok(url) = Url::parse(input) {
            return Some(url.into());
        }
    } else if !input.contains(char::is_whitespace)
        && !has_other_scheme(&lower)
        && let Ok(url) = Url::parse(&format!("https://{input}"))
    {
        let host = url.host_str().unwrap_or("");
        let local = host == "localhost" || host == "127.0.0.1" || host == "[::1]";
        // A bare number like "42" parses as an IPv4 address, so require a typed dot.
        let typed_host = input.split(['/', '?', '#']).next().unwrap_or("");
        let looks_like_host = local || typed_host.contains('.') || host.starts_with('[');
        // "user@host" is how phishing links disguise the real host.
        if looks_like_host && url.username().is_empty() && url.password().is_none() {
            let mut url: String = url.into();
            if local {
                url.replace_range(..5, "http");
            }
            return Some(url);
        }
    }
    let query: String = form_urlencoded::byte_serialize(input.as_bytes()).collect();
    Some(search.replace("%s", &query))
}

/// `name:rest` where `rest` is not a port number.
fn has_other_scheme(input: &str) -> bool {
    let Some((name, rest)) = input.split_once(':') else { return false };
    let port = rest.split(['/', '?', '#']).next().unwrap_or("");
    !name.contains(['.', '/', '[']) && !(!port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
}
