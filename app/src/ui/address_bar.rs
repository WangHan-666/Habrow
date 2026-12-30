use super::*;
use window::below;

thread_local! {
    /// Set by a click that is moving the focus into a text box.
    static SELECT_ON_RELEASE: Cell<bool> = const { Cell::new(false) };
}

/// Our own menu for the text boxes, in place of the Windows one.
pub(super) unsafe extern "system" fn edit_proc(
    edit: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if message == WM_KILLFOCUS
        && let Ok(window) = unsafe { GetParent(edit) }
    {
        suggest::close();
        let _ = unsafe { PostMessageW(Some(window), INPUT_LEFT, WPARAM(0), LPARAM(0)) };
    }
    // As in other browsers: the click that enters a box selects everything, unless
    // it was dragged to pick out a part.
    if message == WM_LBUTTONDOWN && unsafe { GetFocus() } != edit {
        SELECT_ON_RELEASE.set(true);
    } else if message == WM_LBUTTONUP && SELECT_ON_RELEASE.replace(false) {
        let (mut start, mut end) = (0u32, 0u32);
        unsafe {
            let result = DefSubclassProc(edit, message, wparam, lparam);
            let range = (WPARAM(&mut start as *mut u32 as usize), LPARAM(&mut end as *mut u32 as isize));
            SendMessageW(edit, EM_GETSEL, Some(range.0), Some(range.1));
            if start == end {
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
            return result;
        }
    }
    if message != WM_CONTEXTMENU {
        return unsafe { DefSubclassProc(edit, message, wparam, lparam) };
    }
    let (mut start, mut end) = (0u32, 0u32);
    let (mut at, can_undo) = unsafe {
        let _ = SetFocus(Some(edit));
        let range = (WPARAM(&mut start as *mut u32 as usize), LPARAM(&mut end as *mut u32 as isize));
        SendMessageW(edit, EM_GETSEL, Some(range.0), Some(range.1));
        let at = POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
        (at, SendMessageW(edit, EM_CANUNDO, None, None).0 != 0)
    };
    // The keyboard's menu key sends no position.
    if lparam.0 == -1 {
        at = below(edit);
        at.x = at.x.saturating_sub(200);
    }
    use menu::item;
    let mut entries = Vec::new();
    if can_undo {
        entries.push(item(EDIT_UNDO, glyph::UNDO, "Undo", "Ctrl+Z"));
        entries.push(menu::Entry::Line);
    }
    if start != end {
        entries.push(item(EDIT_CUT, glyph::CUT, "Cut", "Ctrl+X"));
        entries.push(item(EDIT_COPY, glyph::COPY, "Copy", "Ctrl+C"));
    }
    entries.push(item(EDIT_PASTE, glyph::PASTE, "Paste", "Ctrl+V"));
    if start != end {
        entries.push(item(EDIT_DELETE, glyph::DELETE, "Delete", "Del"));
    }
    entries.push(menu::Entry::Line);
    entries.push(item(EDIT_ALL, glyph::SELECT_ALL, "Select all", "Ctrl+A"));
    if let Ok(window) = unsafe { GetParent(edit) } {
        menu::show(window, at, false, edit, &entries);
    }
    LRESULT(0)
}

impl App {
    /// Offers visited pages under the address bar while it is typed in.
    pub(super) fn suggest_address(&self) {
        // Only for typing: not when a page or the arrow keys set the text.
        let typed_by_hand = unsafe { SendMessageW(self.address, EM_GETMODIFY, None, None) }.0 != 0;
        if !typed_by_hand || unsafe { GetFocus() } != self.address {
            return;
        }
        let typed = self.window_text(self.address);
        let found = suggest(&self.history, self.bookmark_hints(), &typed, SUGGESTIONS);
        let mut pill = PAINT.with_borrow(|p| p.scene.pill);
        let (mut from, mut to) =
            (POINT { x: pill.left, y: pill.top }, POINT { x: pill.right, y: pill.bottom });
        unsafe {
            let _ = ClientToScreen(self.window, &mut from);
            let _ = ClientToScreen(self.window, &mut to);
        }
        pill = RECT { left: from.x, top: from.y, right: to.x, bottom: to.y };
        suggest::show(self.window, pill, &typed, found);
    }

    pub(super) fn submit(&mut self, from: HWND) {
        suggest::close();
        let input = self.window_text(from);
        if let Some(section) = pages::section_of(input.trim()) {
            self.open_settings(section);
        } else if from == self.search && (self.on_page(HISTORY_SECTION) || self.on_page(BOOKMARKS_SECTION)) {
            // The box only filters the list here.
        } else if let Some(url) = omnibox::resolve(&input, self.settings.search.template()) {
            self.navigate(url);
        }
    }

    /// Glyph and label describing the connection of the active page.
    pub(super) fn security(&self) -> (&'static str, &'static str) {
        let page = self.tabs.get(self.active).filter(|t| !t.settings);
        let url = page.map(|t| t.page.borrow().url.clone()).unwrap_or_default();
        if url.starts_with("https://") {
            (glyph::LOCK, "")
        } else if url.starts_with("http://") {
            (glyph::WARNING, "Not secure")
        } else {
            (glyph::SEARCH, "")
        }
    }
}
