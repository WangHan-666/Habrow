use super::*;

impl Tab {
    pub(super) fn is_blank(&self) -> bool {
        !self.settings && self.view.is_none() && self.popup.is_none() && self.page.borrow().url.is_empty()
    }
}

thread_local! {
    /// The tab the middle button went down on.
    static MIDDLE_PRESSED: Cell<isize> = const { Cell::new(0) };
}

/// Tracks which tab the mouse is over, across its two buttons.
unsafe extern "system" fn tab_proc(
    button: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    other: usize,
    title: usize,
) -> LRESULT {
    if title == button.0 as usize && drag::handle(button, message, wparam) {
        return LRESULT(0);
    }
    let other = HWND(other as *mut _);
    let pair = if title == button.0 as usize { [button, other] } else { [other, button] };
    let pair_keys = [pair[0].0 as isize, pair[1].0 as isize];
    let hover = |keys: [isize; 2]| {
        let old = PAINT.with_borrow_mut(|p| std::mem::replace(&mut p.hover, keys));
        if old != keys {
            for key in old.into_iter().chain(keys).filter(|k| *k != 0) {
                let _ = unsafe { InvalidateRect(Some(HWND(key as *mut _)), None, false) };
            }
        }
    };
    if message == WM_MBUTTONDOWN {
        MIDDLE_PRESSED.set(pair_keys[0]);
    } else if message == WM_MBUTTONUP {
        // Pressed and released on the same tab. A pinned one, with no close button, stays.
        if MIDDLE_PRESSED.replace(0) == pair_keys[0]
            && unsafe { IsWindowVisible(pair[1]) }.as_bool()
            && let Ok(window) = unsafe { GetParent(button) }
        {
            let (id, from) = (WPARAM(CLOSE_THIS_TAB as usize), LPARAM(pair_keys[1]));
            let _ = unsafe { PostMessageW(Some(window), WM_COMMAND, id, from) };
        }
    } else if message == WM_MOUSEMOVE {
        hover(pair_keys);
        let mut track = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: button,
            dwHoverTime: 0,
        };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    } else if message == WM_MOUSELEAVE {
        let mut at = POINT::default();
        let under = unsafe { GetCursorPos(&mut at).map(|()| WindowFromPoint(at)) };
        let stayed = under.is_ok_and(|w| pair.contains(&w));
        if !stayed && PAINT.with_borrow(|p| p.hover == pair_keys) {
            hover([0; 2]);
        }
    }
    unsafe { DefSubclassProc(button, message, wparam, lparam) }
}

impl App {
    /// An empty `url` opens the new tab page, which costs no WebView2 until it is used.
    pub(super) fn new_tab(&mut self, url: String, popup: Option<Popup>) {
        let style = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
        let buttons = (
            self.child(w!("BUTTON"), w!("New tab"), style, SELECT_TAB),
            self.child(w!("BUTTON"), w!("Close tab"), style, CLOSE_THIS_TAB),
        );
        let (button, close) = match buttons {
            (Ok(button), Ok(close)) => (button, close),
            _ => {
                if let Some(popup) = popup {
                    popup.finish(None);
                }
                return;
            }
        };
        for (this, other) in [(button, close), (close, button)] {
            // The subclass id carries the partner, the reference data the title button.
            let _ = unsafe { SetWindowSubclass(this, Some(tab_proc), other.0 as usize, button.0 as usize) };
        }
        tips::add(button);
        tips::add(close);
        self.next_id += 1;
        let mut tab =
            Tab { id: self.next_id, title: "New tab".into(), popup, button, close, ..Default::default() };
        tab.opened_by_script = tab.popup.is_some();
        tab.page.borrow_mut().url = url;
        let blank = tab.is_blank();
        self.tabs.push(tab);
        self.mark_dirty();
        self.activate(self.tabs.len() - 1);
        if blank {
            self.focus_address();
        }
    }

    /// Ctrl+Shift+T: the tab closed last comes back, pinned where it was.
    pub(super) fn reopen_tab(&mut self) {
        let Some((url, pinned)) = self.closed.pop() else { return };
        self.new_tab(url, None);
        let last = self.tabs.len() - 1;
        self.tabs[last].pinned = pinned;
        if pinned {
            let among = self.tabs[..last].iter().filter(|t| t.pinned).count();
            self.move_tab(last, among);
        } else {
            self.layout();
            self.refresh();
        }
    }

    pub(super) fn close_tab(&mut self, index: usize) {
        let tab = self.tabs.remove(index);
        self.mark_dirty();
        media::forget(tab.id);
        // Kept for Ctrl+Shift+T: pages only, never the settings page or a blank tab.
        let url = tab.page.borrow().url.clone();
        if !tab.settings && browser_core::tabs::can_move(&url) && !url.is_empty() {
            self.closed.push((url, tab.pinned));
            if self.closed.len() > 10 {
                self.closed.remove(0);
            }
        }
        if let Some(popup) = tab.popup {
            popup.finish(None);
        }
        if let Some(controller) = tab.controller {
            let _ = unsafe { controller.Close() };
        }
        for button in [tab.button, tab.close] {
            tips::remove(button);
            theme::set_icon(button, None);
            PAINT.with_borrow_mut(|p| p.looks.remove(&(button.0 as isize)));
            let _ = unsafe { DestroyWindow(button) };
        }
        if self.tabs.is_empty() {
            let _ = unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            return;
        }
        let next = if self.active > index { self.active - 1 } else { self.active };
        let next = next.min(self.tabs.len() - 1);
        // The old number may now be another tab's, which was never in front.
        self.active = next;
        self.activate(next);
    }

    pub(super) fn activate(&mut self, index: usize) {
        self.close_download_popups();
        suggest::close();
        // Noted on the way out, so that the settings know which page they were opened from.
        if let Some(tab) = self.tabs.get(self.active).filter(|t| !t.settings) {
            self.last_web = tab.id;
        }
        self.active = index;
        for (i, tab) in self.tabs.iter().enumerate() {
            if let Some(controller) = &tab.controller {
                let _ = unsafe { controller.SetIsVisible(i == index) };
            }
        }
        self.shown_address.clear();
        let _ = unsafe { SetWindowTextW(self.address, w!("")) };
        let _ = unsafe { SetWindowTextW(self.search, w!("")) };
        self.sync_settings();
        self.layout();
        self.ensure_view();
        self.refresh();
        self.focus_page();
        // Posted: the window may have to change size, which needs the state to be free.
        // SAFETY: a message to our own window, which lives as long as the state.
        unsafe {
            let command = WPARAM(SYNC_FULLSCREEN as usize);
            let _ = PostMessageW(Some(self.window), WM_COMMAND, command, LPARAM(0));
        }
    }

    /// The web tab the settings speak of: the one in front, or while the settings are in
    /// front, the one that was there before them, if it is still open.
    pub(super) fn site_tab(&self) -> Option<usize> {
        let active = self.tabs.get(self.active)?;
        if !active.settings {
            return Some(self.active);
        }
        self.tabs.iter().position(|t| t.id == self.last_web && !t.settings)
    }

    /// Creates the active tab's WebView2 once it has something to show.
    pub(super) fn ensure_view(&mut self) {
        let Some(environment) = &self.environment else { return };
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let wanted = !tab.page.borrow().url.is_empty() || tab.popup.is_some();
        if wanted && !tab.creating && tab.controller.is_none() {
            tab.creating = true;
            if let Err(error) = web::create_controller(environment, self.window, tab.id, self.private) {
                tab.creating = false;
                webview_failed(Some(error));
            }
        }
    }

    pub(super) fn navigate(&mut self, url: String) {
        suggest::close();
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        tab.settings = false;
        // The address was given by the user, which is what lets it name a local file.
        web::note_typed(&tab.page, &url);
        match &tab.view {
            Some(view) => {
                let _ = unsafe { view.Navigate(&HSTRING::from(url)) };
            }
            None => {
                tab.page.borrow_mut().url = url;
                self.ensure_view();
                // Hides the new tab page.
                self.layout();
                self.refresh();
            }
        }
        self.focus_page();
    }

    pub(super) fn focus_page(&self) {
        if let Some(controller) = self.tabs.get(self.active).and_then(|t| t.controller.as_ref()) {
            let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    /// Puts the page address back and empties the new tab search box.
    pub(super) fn cancel_input(&mut self) {
        // Differs from every address, so `refresh` writes it again.
        self.shown_address = "\0".into();
        self.refresh();
        if !self.on_page(HISTORY_SECTION) && !self.on_page(BOOKMARKS_SECTION) {
            let _ = unsafe { SetWindowTextW(self.search, w!("")) };
        }
    }

    pub(super) fn focus_address(&self) {
        if window::filling(self.window) {
            // SAFETY: a message to our own window, which lives as long as the state.
            unsafe {
                let command = WPARAM(LEAVE_FULLSCREEN as usize);
                let _ = PostMessageW(Some(self.window), WM_COMMAND, command, LPARAM(0));
            }
        }
        unsafe {
            let _ = SetFocus(Some(self.address));
            SendMessageW(self.address, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }

    pub(super) fn window_text(&self, control: HWND) -> String {
        let mut buffer = [0u16; 4096];
        let length = unsafe { GetWindowTextW(control, &mut buffer) } as usize;
        String::from_utf16_lossy(&buffer[..length])
    }

    /// Pauses tabs that have been out of sight for a while. WebView2 resumes
    /// them as soon as they are shown again.
    pub(super) fn suspend_idle(&mut self) {
        let minimized = unsafe { IsIconic(self.window) }.as_bool();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i == self.active && !minimized {
                tab.hidden_since = None;
                tab.suspended = false;
                continue;
            }
            let since = *tab.hidden_since.get_or_insert_with(Instant::now);
            if !self.settings.suspend || tab.suspended || tab.loading || since.elapsed() < self.suspend_after
            {
                continue;
            }
            if let Some(view) = &tab.view {
                tab.suspended = web::try_suspend(view);
            }
        }
    }
}
