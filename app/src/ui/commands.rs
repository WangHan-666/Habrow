use super::{
    bookmarks::{BOOKMARK_NEW_TAB, BOOKMARK_ROW},
    history::{CLEAR_DAY, CLEAR_HOUR},
    permissions::{PERMISSION_FORGET_ALL, PERMISSION_FORGET_SITE},
    *,
};
use windows::Win32::UI::Shell::SHCreateMemStream;

/// Posted by `actions::open_download`: a program is to be opened, which asks first. A command, so that the question is asked while the state is not borrowed.
pub(super) const OPEN_PROGRAM_FILE: u16 = 211;
/// Posted by `actions::download_action`: delete the picked download.
pub(super) const DELETE_DOWNLOAD: u16 = 198;
/// Asks for the address of a custom DNS server; see `dns_server`.
const DNS_TEMPLATE: u16 = 215;
use window::{below, confirm_clear};

/// Asks for the address of the user's own DNS over HTTPS server. A dialog, so it runs while
/// the window's state is not borrowed.
fn dns_server(window: HWND) {
    let current = with(|app| app.settings.dns_template.clone()).unwrap_or_default();
    let Some(texts) =
        dialog::prompt(window, "Secure DNS server", &[("Server address", current.as_str())], "Save")
    else {
        return;
    };
    let Some(typed) = texts.first() else { return };
    if !settings::is_dns_template(typed) {
        error_box("Enter an https:// address, such as https://dns.example/dns-query");
        return;
    }
    with(|app| {
        app.settings.dns_template = typed.clone();
        app.save_settings();
        app.sync_settings();
    });
}

/// The shortcut named in a button's tooltip.
pub(super) fn key_hint(id: u16) -> &'static str {
    match id {
        BACK => "Alt+Left",
        FORWARD => "Alt+Right",
        RELOAD => "Ctrl+R or F5",
        NEW_TAB => "Ctrl+T",
        SHIELD => "Ctrl+Shift+A",
        DOWNLOADS => "Ctrl+J",
        ZOOM_RESET => "Ctrl+0",
        _ => "",
    }
}

impl App {
    /// Turns blocking off for good, or on again, for the site of the tab number `index`.
    pub(super) fn toggle_site(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else { return };
        let url = tab.page.borrow().url.clone();
        let Some(host) = browser_core::adblock::site_host(&url) else { return };
        let changed = BLOCKER.with_borrow_mut(|b| {
            let Some(b) = b else { return false };
            if b.site_allowed(&url) {
                // The entry may be a parent domain of this host.
                let mut name = Some(host.as_str());
                while let Some(n) = name {
                    b.disallow_site(n);
                    name = n.split_once('.').map(|(_, parent)| parent);
                }
            } else {
                b.allow_site(&host);
            }
            true
        });
        if changed {
            self.save_allowlist(&host);
            // The settings page shows what the site's state is.
            self.sync_settings();
            self.reload_tab(index);
        }
    }

    /// Loads the tab's page again, also when the tab is not the one in front.
    pub(super) fn reload_tab(&self, index: usize) {
        let Some(tab) = self.tabs.get(index) else { return };
        let Some(view) = &tab.view else { return };
        web::ours(&tab.page);
        // SAFETY: a call on the view this tab owns, which outlives the call.
        let _ = unsafe { view.Reload() };
    }

    /// One host per line. Small and written only on a click.
    fn save_allowlist(&self, host: &str) {
        // In a private window the exception lasts as long as the window.
        if self.private {
            return;
        }
        let allowed =
            BLOCKER.with_borrow(|b| b.as_ref().is_some_and(|b| b.site_allowed(&format!("https://{host}/"))));
        let mut hosts = read_allowlist(&self.data_dir);
        hosts.retain(|h| h != host && (allowed || !host.ends_with(&format!(".{h}"))));
        if allowed {
            hosts.push(host.to_string());
        }
        // Through the store, so the file is replaced in one step like the others.
        if let Err(error) = store::write(&self.data_dir.join("allow.txt"), &hosts.join("\n")) {
            error_box(&format!("Could not save the site setting: {error}"));
        }
    }

    fn command(&mut self, command: u16, control: HWND) {
        match command {
            SELECT_TAB => {
                if let Some(index) = self.tabs.iter().position(|t| t.button == control) {
                    self.activate(index);
                }
            }
            CLOSE_THIS_TAB => {
                if let Some(index) = self.tabs.iter().position(|t| t.close == control) {
                    self.close_tab(index);
                }
            }
            NEW_TAB => self.new_tab(String::new(), None),
            SITE_DARK => self.toggle_dark(),
            SITE_APP => self.open_as_app(),
            CLOSE_TAB => self.close_tab(self.active),
            DOWNLOADS | SHOW_DOWNLOADS => self.open_settings(DOWNLOADS_SECTION),
            HISTORY => self.open_settings(HISTORY_SECTION),
            CLEAR_HISTORY => {
                self.history_pending.clear();
                self.edit_history(|history| history.visits.clear());
            }
            CLEAR_HOUR => self.history_clear_since(1),
            CLEAR_DAY => self.history_clear_since(24),
            HISTORY_ROW => {
                if let Some(visit) = self.row_key(control).and_then(|i| self.history.visits.get(i)) {
                    self.navigate(visit.url.clone());
                }
            }
            DELETE_VISIT => {
                if let Some(visit) = self.row_key(control).and_then(|i| self.history.visits.get(i)) {
                    let (time, url) = (visit.time, visit.url.clone());
                    self.edit_history(|h| h.visits.retain(|v| v.time != time || v.url != url));
                }
            }
            FILE_OPEN..=FILE_FORGET | FILE_DELETE => self.download_action(command, self.picked_file),
            TAB_RELOAD | TAB_DUPLICATE | TAB_PIN | TAB_MUTE | TAB_CLOSE_OTHERS | TAB_CLOSE => {
                // From the keyboard there is no target: use the active tab.
                let index = self.tab_index(control).unwrap_or(self.active);
                match command {
                    TAB_DUPLICATE => self.duplicate(index),
                    TAB_PIN => self.toggle_pin(index),
                    TAB_MUTE => self.toggle_mute(index),
                    TAB_CLOSE_OTHERS => self.close_others(index),
                    TAB_CLOSE => self.close_tab(index),
                    _ => {
                        if let Some(view) = &self.tabs[index].view {
                            let _ = unsafe { view.Reload() };
                        }
                    }
                }
            }
            REOPEN_TAB => self.reopen_tab(),
            ZOOM_IN => self.set_zoom(Some(true)),
            ZOOM_OUT => self.set_zoom(Some(false)),
            ZOOM_RESET => self.set_zoom(None),
            id if (DNS_WITH..DNS_WITH + Dns::ALL.len() as u16).contains(&id) => {
                self.settings.dns = Dns::ALL[(id - DNS_WITH) as usize];
                self.save_settings();
                self.sync_settings();
                if self.settings.dns == Dns::Custom {
                    // Posted straight to the window: the state is borrowed here, and the
                    // server is asked for in a dialog, which needs the state to be free.
                    // SAFETY: a message to our own window, which lives as long as the state.
                    unsafe {
                        let _ = PostMessageW(
                            Some(self.window),
                            WM_COMMAND,
                            WPARAM(DNS_TEMPLATE as usize),
                            LPARAM(0),
                        );
                    }
                }
            }
            OPEN_FOLDER => open_downloads_folder(),
            SETTINGS => self.open_settings(self.section),
            SHOW_KEYS => self.open_settings(SHORTCUTS_SECTION),
            id if (SECTION..SECTION + SECTIONS.len() as u16).contains(&id) => {
                self.open_settings((id - SECTION) as usize);
            }
            TOGGLE_SUSPEND => {
                self.settings.suspend = !self.settings.suspend;
                self.save_settings();
                self.sync_settings();
            }
            OPEN_SHORTCUT => {
                if let Some(index) = self.tiles.iter().position(|t| *t == control)
                    && let Some((url, _)) = self.bookmarks.bar_pages().get(index)
                {
                    self.navigate(url.clone());
                }
            }
            // ADD_SHORTCUT, REMOVE_SHORTCUT and the commands of the Bookmarks page that
            // open a dialog run in `run_command`, outside the state borrow.
            BOOKMARK_ROW | BOOKMARK_NEW_TAB => {
                if let Some(index) = self.row_key(control) {
                    self.bookmark_action(command, index);
                }
            }
            TOGGLE_ADBLOCK => {
                self.settings.adblock = !self.settings.adblock;
                self.save_settings();
                self.sync_settings();
                self.refresh();
            }
            id if (SEARCH_WITH..SEARCH_WITH + 3).contains(&id) => {
                self.settings.search = Search::ALL[(id - SEARCH_WITH) as usize];
                self.save_settings();
                self.sync_settings();
            }
            id if (THEME..THEME + 3).contains(&id) => {
                self.settings.theme = Theme::ALL[(id - THEME) as usize];
                self.save_settings();
                self.sync_settings();
                // Applied outside this borrow, see `window_proc`.
                let _ = unsafe { PostMessageW(Some(self.window), APPLY_THEME, WPARAM(0), LPARAM(0)) };
            }
            FOCUS_ADDRESS => self.focus_address(),
            TAB_LEFT | TAB_RIGHT => self.step_tab(command == TAB_RIGHT),
            NEXT_TAB => self.activate((self.active + 1) % self.tabs.len()),
            PREVIOUS_TAB => self.activate((self.active + self.tabs.len() - 1) % self.tabs.len()),
            SHIELD => self.toggle_site(self.active),
            id if (adblock::ADBLOCK_LIST..=adblock::ADBLOCK_FORGET_SITE).contains(&id) => {
                self.adblock_action(id, self.row_key(control).unwrap_or(0));
            }
            PERMISSION_FORGET_ALL | PERMISSION_FORGET_SITE => {
                self.permission_action(command, control);
            }
            session::STARTUP_CHOICE..=session::STARTUP_REMOVE => {
                self.startup_command(command, control);
            }
            _ => {
                let Some(tab) = self.tabs.get(self.active) else { return };
                let Some(view) = &tab.view else { return };
                // These are started by the browser, so they may go back to a local file.
                if matches!(command, BACK | FORWARD | RELOAD | HARD_RELOAD) {
                    web::ours(&tab.page);
                }
                let _ = unsafe {
                    match command {
                        BACK => view.GoBack(),
                        FORWARD => view.GoForward(),
                        RELOAD if tab.loading => view.Stop(),
                        RELOAD => view.Reload(),
                        // The engine's own "reload without the cache", as Ctrl+F5 in other browsers.
                        HARD_RELOAD => view.CallDevToolsProtocolMethod(
                            w!("Page.reload"),
                            w!("{\"ignoreCache\":true}"),
                            &webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                                |_, _| Ok(()),
                            )),
                        ),
                        _ => Ok(()),
                    }
                };
                // A clicked toolbar button must not keep the keyboard.
                self.focus_page();
            }
        }
    }

    /// History and downloads are changed with `store::update` instead, so that
    /// windows add to them rather than overwrite each other.
    fn save(&self, file: &str, text: String) {
        if let Err(error) = store::write(&self.data_dir.join(file), &text) {
            error_box(&format!("Could not save {file}: {error}"));
        }
    }

    /// Takes in what other windows have saved since this one last looked.
    pub(super) fn reload_shared(&mut self) {
        let read = |file: &str| store::read(&self.data_dir.join(file));
        let (settings, bookmarks) = (read("settings.txt"), read("bookmarks.txt"));
        if let Some(saved) = settings.map(|t| Settings::parse(&t))
            && saved != self.settings
        {
            self.settings = saved;
            ADBLOCK_ON.set(self.settings.adblock);
            self.sync_settings();
            self.refresh();
            let _ = unsafe { PostMessageW(Some(self.window), APPLY_THEME, WPARAM(0), LPARAM(0)) };
        }
        self.reload_bookmarks(bookmarks);
        self.reload_lists();
        self.edit_history(|_| ());
    }

    pub(super) fn theme(&self) -> Theme {
        if self.private { Theme::Dark } else { self.settings.theme }
    }

    pub(super) fn save_settings(&self) {
        ADBLOCK_ON.set(self.settings.adblock);
        self.save("settings.txt", self.settings.serialize());
    }

    /// The tiles are the first pages of the bar.
    pub(super) fn build_tiles(&mut self) {
        for tile in self.tiles.drain(..) {
            tips::remove(tile);
            theme::set_icon(tile, None);
            PAINT.with_borrow_mut(|p| p.looks.remove(&(tile.0 as isize)));
            let _ = unsafe { DestroyWindow(tile) };
        }
        let style = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
        for (url, title) in self.bookmarks.bar_pages().into_iter().take(settings::MAX_SHORTCUTS) {
            let Ok(tile) = self.child(w!("BUTTON"), w!(""), style, OPEN_SHORTCUT) else { continue };
            let label = if title.is_empty() { &url } else { &title };
            self.look(tile, Role::Tile, label, label);
            tips::add(tile);
            self.tiles.push(tile);
        }
        self.look(self.add_tile, Role::AddTile, "Add shortcut", "Add shortcut");
        self.tile_icons();
        self.layout();
    }

    /// Gives each shortcut the icon of its site. Icons are kept on disk for the sites of
    /// shortcuts only, so that the folder says nothing about other pages that were visited.
    /// They come from the pages as they are opened; no icon is asked for from elsewhere.
    pub(super) fn tile_icons(&self) {
        let folder = self.data_dir.join("icons");
        let file = |url: &str| {
            let host = browser_core::adblock::site_host(url)?;
            let name: String = host
                .trim_start_matches("www.")
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
                .collect();
            Some(folder.join(format!("{name}.png")))
        };
        let pages = self.bookmarks.bar_pages();
        let wanted: Vec<_> = pages.iter().filter_map(|(url, _)| file(url)).collect();
        if !self.private {
            // A failure costs an icon, and the letter is shown in its place.
            let _ = std::fs::create_dir_all(&folder);
            for tab in &self.tabs {
                if let Some(path) = file(&tab.page.borrow().url).filter(|p| wanted.contains(p)) {
                    theme::save_icon(tab.button, &path);
                }
            }
            // Of a shortcut that is gone, nothing stays.
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                if !wanted.contains(&entry.path()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        for (&tile, (url, _)) in self.tiles.iter().zip(&pages) {
            // Read whole into memory, so that the file can be written again.
            let stream = file(url)
                .and_then(|path| std::fs::read(path).ok())
                .and_then(|bytes| unsafe { SHCreateMemStream(Some(&bytes)) });
            theme::set_icon(tile, stream);
        }
    }

    pub(super) fn engine_ready(&mut self) {
        while let Ok((built, mut blocker)) = self.engines.try_recv() {
            // A rebuild that started before one already in use describes older lists.
            if !adblock::takes(built) {
                continue;
            }
            for host in read_allowlist(&self.data_dir) {
                blocker.allow_site(&host);
            }
            BLOCKER.with_borrow_mut(|current| {
                if let Some(old) = current {
                    blocker.stats = old.stats;
                    blocker.trackers = old.trackers;
                    blocker.hidden = old.hidden;
                }
                *current = Some(blocker);
            });
        }
        self.refresh_status();
    }
}

fn read_allowlist(data_dir: &std::path::Path) -> Vec<String> {
    let text = std::fs::read_to_string(data_dir.join("allow.txt")).unwrap_or_default();
    text.lines().map(str::to_string).filter(|l| !l.is_empty()).collect()
}

/// Window and menu commands start modal loops or send messages back to us, so
/// they run while the browser state is not borrowed.
pub(super) fn run_command(window: HWND, id: u16, control: HWND) {
    // An app window has no tabs, toolbar or settings to go to.
    if site::app_url().is_some()
        && (matches!(id, NEW_TAB | REOPEN_TAB | FOCUS_ADDRESS | HISTORY | DOWNLOADS | SHOW_DOWNLOADS)
            || matches!(id, ADD_SHORTCUT | SETTINGS | SHOW_KEYS)
            || id >= SECTION)
    {
        return;
    }
    match id {
        MINIMIZE => {
            let _ = unsafe { ShowWindow(window, SW_MINIMIZE) };
        }
        MAXIMIZE => {
            let zoomed = unsafe { IsZoomed(window) }.as_bool();
            let _ = unsafe { ShowWindow(window, if zoomed { SW_RESTORE } else { SW_MAXIMIZE }) };
        }
        EDIT_UNDO..=EDIT_ALL => {
            let (message, first, last) = match id {
                EDIT_UNDO => (EM_UNDO, 0, 0),
                EDIT_CUT => (WM_CUT, 0, 0),
                EDIT_COPY => (WM_COPY, 0, 0),
                EDIT_PASTE => (WM_PASTE, 0, 0),
                EDIT_DELETE => (WM_CLEAR, 0, 0),
                _ => (EM_SETSEL, 0, -1),
            };
            unsafe {
                let _ = SetFocus(Some(control));
                SendMessageW(control, message, Some(WPARAM(first)), Some(LPARAM(last)));
            }
        }
        // Its own process, so that nothing held in memory here is shared with it. Never
        // one that puts back old tabs: they would be open in a private window.
        NEW_PRIVATE => {
            let started = std::env::current_exe()
                .and_then(|exe| std::process::Command::new(exe).arg("--private").arg("--new-window").spawn());
            if let Err(error) = started {
                error_box(&format!("Could not open a private window: {error}"));
            }
        }
        QUIT => {
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        DNS_TEMPLATE => dns_server(window),
        CLEAR_SITE_DATA => confirm_clear(window),
        // A dialog: it must not open while the window's state is borrowed.
        session::STARTUP_ADD => session::add_startup_page(window),
        FULLSCREEN => {
            window::toggle_fullscreen(window);
            with(|app| {
                app.layout();
                // The maximize button may have to change its picture.
                app.refresh();
                app.focus_page();
            });
        }
        LEAVE_FULLSCREEN => {
            if window::filling(window) {
                window::toggle_fullscreen(window);
                with(|app| {
                    app.layout();
                    app.refresh();
                    app.focus_address();
                });
            }
        }
        SYNC_FULLSCREEN => {
            media::sync_fullscreen(window);
            // The window may come out of full screen at the size it had, which says nothing.
            with(|app| {
                app.layout();
                app.refresh();
            });
        }
        // The keyboard alternative to dragging a tab out.
        TAB_DETACH => {
            let mut at = below(control);
            at.x -= 200;
            drag::detach(control, at);
        }
        MENU => {
            if menu::just_closed(HWND::default()) {
                return;
            }
            if let Some(anchor) = with(|app| app.menu) {
                let site = with(|app| app.dark_here().map(|dark| (dark, app.private))).flatten();
                menu::show(window, below(anchor), true, HWND::default(), &main_menu(site));
            }
        }
        DOWNLOADS if !control.is_invalid() && with(|app| app.downloads == control) == Some(true) => {
            if !menu::just_closed(control)
                && let Some(entries) = with(recent_downloads)
            {
                menu::show(window, below(control), true, control, &entries);
            }
        }
        DOWNLOAD_ROW => {
            let entries = with(|app| {
                app.picked_file = app.row_key(control)?;
                let file = app.files.get(app.picked_file)?;
                // While it is arriving, a click offers to pause or cancel it.
                if file.unfinished() {
                    return Some(app.download_menu(app.picked_file));
                }
                app.download_click(theme::file_hit(control), app.picked_file);
                None
            });
            if let Some(Some(entries)) = entries {
                menu::show(window, below(control), true, control, &entries);
            }
        }
        RECENT_FILE..=194 => {
            // The file the menu showed, found again by where it is: another may have finished
            // since the menu opened. Only a finished file opens: a partial one is still written.
            let shown = RECENT.with_borrow(|kept| kept.get(usize::from(id - RECENT_FILE)).cloned());
            with(|app| {
                let index = shown.and_then(|path| app.files.iter().position(|d| d.path == path));
                if let Some(index) = index.filter(|&i| !app.files[i].unfinished()) {
                    app.picked_file = index;
                    app.download_click(menu::hit(), index);
                }
            });
        }
        adblock::ADBLOCK_CLEAR_RULES => adblock::confirm_clear_rules(window),
        DELETE_DOWNLOAD => actions::delete_file(window),
        OPEN_PROGRAM_FILE => {
            let index = with(|app| app.picked_file).unwrap_or_default();
            actions::confirm_open_file(window, index);
        }
        // Each of these opens a dialog of its own, or saves with a box on failure.
        ADD_SHORTCUT
        | ADD_TILE
        | EDIT_SHORTCUT
        | REMOVE_SHORTCUT
        | bookmarks::BOOKMARK_ADD
        | bookmarks::BOOKMARK_NEW_FOLDER
        | bookmarks::BOOKMARK_IMPORT
        | bookmarks::BOOKMARK_EXPORT
        | bookmarks::BOOKMARK_EDIT
        | bookmarks::BOOKMARK_DELETE
        | bookmarks::BOOKMARK_MOVE => bookmarks::dialog_command(window, id, control),
        _ => {
            with(|app| app.command(id, control));
        }
    }
}

/// `site` is there when a web page is in front: whether it is forced dark, and whether the
/// window is private.
fn main_menu(site: Option<(bool, bool)>) -> Vec<menu::Entry> {
    use menu::{Entry::Line, item};
    let mut entries = vec![
        item(NEW_TAB, glyph::ADD, "New tab", "Ctrl+T"),
        item(NEW_PRIVATE, glyph::PRIVATE, "New private window", "Ctrl+Shift+N"),
        Line,
        item(HISTORY, glyph::HISTORY, "History", "Ctrl+H"),
        item(DOWNLOADS, glyph::DOWNLOAD, "Downloads", "Ctrl+J"),
        // The id of the Bookmarks section of the settings, which `command` opens.
        item(SECTION + BOOKMARKS_SECTION as u16, glyph::STAR, "Bookmarks", ""),
        item(ADD_SHORTCUT, glyph::STAR, "Bookmark this page", "Ctrl+D"),
        Line,
        item(ZOOM_IN, glyph::ZOOM_IN, "Zoom in", "Ctrl++"),
        item(ZOOM_OUT, glyph::ZOOM_OUT, "Zoom out", "Ctrl+-"),
        item(ZOOM_RESET, glyph::FIT, "Actual size", "Ctrl+0"),
        Line,
        item(SHIELD, glyph::SHIELD, "Ad blocker on/off for this site", "Ctrl+Shift+A"),
        item(CLEAR_SITE_DATA, glyph::DELETE, "Clear cookies and cache", ""),
        item(SETTINGS, glyph::SETTINGS, "Settings", ""),
        item(SHOW_KEYS, glyph::KEYBOARD, "Keyboard shortcuts", ""),
        Line,
        item(QUIT, glyph::CLOSE, "Exit", ""),
    ];
    if let Some((dark, private)) = site {
        // After the zoom entries, which are about the page as well.
        let at = entries.len() - 7;
        let label = if dark { "Turn off forced dark mode" } else { "Force dark mode on this site" };
        entries.insert(at, item(SITE_DARK, glyph::FIT, label, ""));
        // A shortcut on the desktop would be a record of where a private window has been.
        if !private {
            entries.insert(at + 1, item(SITE_APP, glyph::OPEN, "Open this site as an app", ""));
        }
    }
    entries
}

thread_local! {
    /// Where the files of the open recent-downloads menu are, in the order of its entries.
    static RECENT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn recent_downloads(app: &mut App) -> Vec<menu::Entry> {
    // Newest first, like the entries.
    let recent: Vec<String> = app.files.iter().rev().take(5).map(|d| d.path.clone()).collect();
    RECENT.with_borrow_mut(|kept| *kept = recent);
    let mut entries: Vec<_> = (0..app.files.len())
        .rev()
        .take(5)
        .zip(RECENT_FILE..)
        .map(|(i, id)| app.download_entry(i, id))
        .collect();
    if entries.is_empty() {
        entries.push(menu::item(OPEN_FOLDER, glyph::FOLDER, "Open downloads folder", ""));
    } else {
        entries.push(menu::Entry::Line);
    }
    entries.push(menu::item(SHOW_DOWNLOADS, glyph::DOWNLOAD, "Show all downloads", "Ctrl+J"));
    entries
}

pub(super) fn context_menu(window: HWND, control: HWND, lparam: LPARAM) {
    use menu::{Entry::Line, item};
    let entries = with(|app| {
        if let Some(index) = app.tab_index(control) {
            let tab = &app.tabs[index];
            let pin = if tab.pinned { "Unpin tab" } else { "Pin tab" };
            let mute = if tab.muted { "Unmute tab" } else { "Mute tab" };
            let speaker = if tab.muted { glyph::VOLUME } else { glyph::MUTE };
            let detach = app.tabs.len() > 1 && app.movable(index).is_some();
            let mut entries = vec![
                item(TAB_RELOAD, glyph::RELOAD, "Reload", "Ctrl+R"),
                item(TAB_DUPLICATE, glyph::COPY, "Duplicate", ""),
                item(TAB_PIN, glyph::PIN, pin, ""),
                item(TAB_MUTE, speaker, mute, "Ctrl+M"),
                Line,
                item(TAB_CLOSE, glyph::CLOSE, "Close tab", "Ctrl+W"),
                item(TAB_CLOSE_OTHERS, glyph::CLOSE, "Close other tabs", ""),
            ];
            if detach {
                entries.insert(4, item(TAB_DETACH, glyph::OPEN, "Move to new window", ""));
            }
            Some(entries)
        } else if app.tiles.contains(&control) {
            Some(vec![
                item(EDIT_SHORTCUT, glyph::PIN, "Edit…", ""),
                item(REMOVE_SHORTCUT, glyph::CLOSE, "Remove", ""),
            ])
        } else if app.page_controls.iter().any(|c| c.0 == control && c.1 == DOWNLOAD_ROW) {
            app.picked_file = app.row_key(control)?;
            (app.picked_file < app.files.len()).then(|| app.download_menu(app.picked_file))
        } else if app.page_controls.iter().any(|c| c.0 == control && c.1 == HISTORY_ROW) {
            Some(vec![item(DELETE_VISIT, glyph::CLOSE, "Delete from history", "")])
        } else if app.page_controls.iter().any(|c| c.0 == control && c.1 == BOOKMARK_ROW) {
            app.bookmark_menu(control)
        } else {
            None
        }
    });
    if let Some(Some(entries)) = entries {
        let mut at = POINT { x: lparam.0 as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 };
        if lparam.0 == -1 {
            // From the keyboard there is no pointer position.
            at = below(control);
        }
        menu::show(window, at, false, control, &entries);
    }
}

/// The web engine reads its DNS setting from the profile when it starts.
pub(super) fn apply_dns(profile: &std::path::Path, server: Option<&str>) {
    let folder = profile.join("EBWebView");
    let file = folder.join("Local State");
    let existing = std::fs::read_to_string(&file).ok();
    // The override lets the test prove that the setting is obeyed.
    let test = std::env::var("HABROW_DNS_TEMPLATE").ok();
    let template = test.as_deref().or(server);
    if let Some(text) = browsing::dns_preference(existing.as_deref(), template) {
        // Replaced in one step: a half written file would make the engine forget its settings.
        let part = file.with_extension("part");
        let saved = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&part, text))
            .and_then(|()| std::fs::rename(&part, &file));
        if let Err(error) = saved {
            error_box(&format!("Could not apply the DNS setting: {error}"));
        }
    }
}
