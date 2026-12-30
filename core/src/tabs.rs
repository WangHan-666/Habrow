//! Dragging tabs: where a tab lands, and how one window hands it to another.

/// The position a dragged tab takes. `others` are the horizontal centres of the
/// other tabs, in order, of which the first `pinned_others` are pinned. Pinned
/// tabs stay in front of the rest.
pub fn drop_index(x: i32, others: &[i32], pinned_others: usize, pinned: bool) -> usize {
    let index = others.iter().filter(|&&centre| centre < x).count();
    let pinned_others = pinned_others.min(others.len());
    if pinned { index.min(pinned_others) } else { index.max(pinned_others) }
}

/// Longest address another window may hand over.
pub const MAX_MOVED_URL: usize = 32 * 1024;

/// Only web pages and the empty new tab page move between windows.
pub fn can_move(url: &str) -> bool {
    let web = url.starts_with("https://") || url.starts_with("http://");
    (url.is_empty() || web) && url.len() <= MAX_MOVED_URL && !url.contains(char::is_control)
}

/// `P` for a private tab or `N` for a normal one, then the address.
pub fn pack_tab(private: bool, url: &str) -> Vec<u8> {
    let mut data = vec![if private { b'P' } else { b'N' }];
    data.extend_from_slice(url.as_bytes());
    data
}

/// The address from another window, or `None` if it must not be opened here.
/// Any program can send this, and a private tab never becomes a normal one.
pub fn unpack_tab(data: &[u8], private: bool) -> Option<&str> {
    let (&mode, url) = data.split_first()?;
    let url = std::str::from_utf8(url).ok()?;
    (mode == if private { b'P' } else { b'N' } && can_move(url)).then_some(url)
}
