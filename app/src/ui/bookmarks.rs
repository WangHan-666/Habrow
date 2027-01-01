//! The Bookmarks page, Ctrl+D and the tiles of the new tab page, which show the bar.
//!
//! Every change to the bookmarks is saved at once. The dialogs that ask for a name, a
//! confirmation or a file run from `run_command`, while the window's state is not borrowed:
//! each has a message loop of its own, through which anything sent from inside a borrow
//! would be lost.

use std::{
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use browser_core::{
    bookmarks::{self, AddError, Bookmarks, Id, Node, Root},
    logging::{Event, Level},
};
use windows::{
    Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
        OFN_PATHMUSTEXIST, OPENFILENAMEW,
    },
    core::{PCWSTR, PWSTR},
};

use super::*;

/// The file the bookmarks are kept in.
const FILE: &str = "bookmarks.txt";
/// Bar pages offered in the address bar.
const MAX_HINTS: usize = 50;
/// Largest bookmark file that is read whole.
const MAX_HTML: u64 = 16 * 1024 * 1024;
/// Characters of a page title shown in a row.
const ROW_TITLE: usize = 100;
/// Whether a change to the bookmarks was made. (`Result` alone is the Windows crate's.)
type Changed = std::result::Result<(), AddError>;

pub(super) const BOOKMARK_ROW: u16 = 340;
pub(super) const BOOKMARK_ADD: u16 = 341;
pub(super) const BOOKMARK_NEW_FOLDER: u16 = 342;
pub(super) const BOOKMARK_IMPORT: u16 = 343;
pub(super) const BOOKMARK_EXPORT: u16 = 344;
pub(super) const BOOKMARK_EDIT: u16 = 345;
pub(super) const BOOKMARK_DELETE: u16 = 346;
pub(super) const BOOKMARK_NEW_TAB: u16 = 347;
pub(super) const BOOKMARK_MOVE: u16 = 348;

/// What one row of the Bookmarks page refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BookmarkKey {
    /// One of the two roots.
    Root(Root),
    /// The row that leaves the folder being shown.
    Back,
    /// A page or a folder.
    Node(Id),
}

/// The bookmarks at start. Without a bookmarks file, the shortcuts of earlier versions become
/// the bar: the first normal window saves that, and `shortcuts.txt` itself is left alone. A
/// private window reads the same files, as it reads the settings, and saves a change only when
/// the user makes one.
pub(super) fn load(data_dir: &Path, private: bool) -> Bookmarks {
    let path = data_dir.join(FILE);
    match store::read(&path) {
        Some(text) if bookmarks::is_bookmarks_file(&text) => Bookmarks::parse(&text),
        // There is no file yet, or an empty one, which holds nothing to keep. A file that is
        // missing reads as empty text, and it must not be taken for an empty list of bookmarks:
        // that would leave the shortcuts of earlier versions behind.
        Some(text) if text.trim().is_empty() => {
            let shortcuts = store::read(&data_dir.join("shortcuts.txt")).unwrap_or_default();
            let bookmarks = Bookmarks::from_shortcuts(&settings::parse_shortcuts(&shortcuts));
            if !private && !bookmarks.is_empty() && store::write(&path, &bookmarks.serialize()).is_err() {
                log::write(Level::Warn, Event::SaveFailed { file: FILE });
            }
            bookmarks
        }
        // There is a file, but it cannot be read now or it is not one this version
        // understands: nothing is assumed and nothing is written over it.
        _ => Bookmarks::default(),
    }
}

/// Whether the bookmarks file may be saved over: it can be read and understood, or there is
/// none yet. See `App::bookmarks_unreadable`.
pub(super) fn loadable(data_dir: &Path) -> bool {
    store::read(&data_dir.join(FILE))
        .is_some_and(|text| text.trim().is_empty() || bookmarks::is_bookmarks_file(&text))
}

/// Takes in what other windows have saved since this one last looked. Called before every
/// change to the bookmarks, because a window's copy is otherwise only as new as its last
/// activation, and a change made on an old copy would bring back what another window removed.
fn refresh() {
    let Some(path) = with(|app| app.data_dir.join(FILE)) else { return };
    let text = store::read(&path);
    with(|app| app.reload_bookmarks(text));
}

/// The commands that show a dialog or a file picker. They run from `run_command`, outside
/// the state borrow; see the module text.
pub(super) fn dialog_command(window: HWND, id: u16, control: HWND) {
    match id {
        ADD_SHORTCUT => add_current(window),
        BOOKMARK_ADD => add_blank(window),
        BOOKMARK_NEW_FOLDER => new_folder(window),
        BOOKMARK_EDIT => edit(window, control),
        BOOKMARK_DELETE => delete(window, control),
        ADD_TILE => add_tile(window),
        EDIT_SHORTCUT => {
            refresh();
            if let Some(id) = tile_id(control) {
                edit_node(window, id);
            }
        }
        REMOVE_SHORTCUT => remove_tile(control),
        BOOKMARK_IMPORT => import_file(window),
        BOOKMARK_EXPORT => export_file(window),
        BOOKMARK_MOVE => {
            let found = with(|app| app.bookmark_at(control)).flatten();
            if let Some(id) = found {
                refresh();
                if with(|app| app.bookmark_move(&id)).and_then(|r| r.ok()).is_some() {
                    save();
                }
            }
        }
        _ => {}
    }
}

/// Ctrl+D: bookmarks the page shown. Its name and address can be changed first. A page
/// already on the bar is left as it is, and only a web page can be bookmarked.
fn add_current(window: HWND) {
    let Some((url, title)) = with(App::current_page).flatten() else { return };
    if !bookmarks::is_web(&url) {
        return tell(window, "Not bookmarked", "Only web pages can be bookmarked.");
    }
    let on_bar = with(|app| app.bookmarks.find_by_url(&url).iter().any(|(id, _)| id.root == Root::Bar));
    if on_bar == Some(true) {
        return tell(window, "Already saved", "This page is on your bookmarks bar.");
    }
    let fields = [("Name", title.as_str()), ("Address", url.as_str())];
    let Some(texts) = dialog::prompt(window, "Add bookmark", &fields, "Save") else { return };
    let (Some(name), Some(address)) = (texts.first(), texts.get(1)) else { return };
    refresh();
    match with(|app| app.bookmark_add(address, name)) {
        Some(Ok(())) => save(),
        Some(Err(error)) => explain(window, "Not saved", error),
        None => {}
    }
}

/// "Add bookmark" on the page: a name and an address are typed, and the page goes into the
/// folder being shown, or into the bar from the page's top view.
fn add_blank(window: HWND) {
    let fields = [("Name", ""), ("Address", "")];
    let Some(texts) = dialog::prompt(window, "Add bookmark", &fields, "Save") else { return };
    let (Some(name), Some(address)) = (texts.first(), texts.get(1)) else { return };
    if !bookmarks::is_web(address) {
        return explain(window, "Not saved", AddError::Url);
    }
    refresh();
    match with(|app| app.bookmark_add_shown(address, name)) {
        Some(Ok(())) => save(),
        Some(Err(error)) => explain(window, "Not saved", error),
        None => {}
    }
}

/// "New folder": in the folder being shown, or in the bar from the page's top view.
fn new_folder(window: HWND) {
    let Some(texts) = dialog::prompt(window, "New folder", &[("Name", "")], "Create") else { return };
    let Some(name) = texts.first() else { return };
    refresh();
    match with(|app| app.bookmark_new_folder(name)) {
        Some(Ok(())) => save(),
        Some(Err(error)) => explain(window, "Not created", error),
        None => {}
    }
}

/// "Edit" or "Rename" from the menu of a row.
fn edit(window: HWND, control: HWND) {
    if let Some(id) = with(|app| app.bookmark_at(control)).flatten() {
        edit_node(window, id);
    }
}

fn edit_node(window: HWND, id: Id) {
    let Some(node) = with(|app| app.bookmarks.node(&id).cloned()).flatten() else { return };
    let changed = match &node {
        Node::Page(page) => {
            let fields = [("Name", page.title.as_str()), ("Address", page.url.as_str())];
            let Some(texts) = dialog::prompt(window, "Edit bookmark", &fields, "Save") else { return };
            let (Some(name), Some(address)) = (texts.first(), texts.get(1)) else { return };
            // Another window may have changed the list while the dialog was open. The file
            // is read again first, so that the change is made to the list as it is now and
            // nothing another window removed comes back.
            refresh();
            with(|app| app.bookmark_edit_unchanged(&id, &node, address, name))
        }
        Node::Folder(folder) => {
            let fields = [("Name", folder.title.as_str())];
            let Some(texts) = dialog::prompt(window, "Rename folder", &fields, "Rename") else { return };
            let Some(name) = texts.first() else { return };
            refresh();
            with(|app| app.bookmark_rename_unchanged(&id, &node, name))
        }
    };
    match changed {
        Some(Ok(())) => save(),
        // The bookmark is no longer where the row showed it, or no longer what it showed.
        Some(Err(AddError::NotFound)) => tell(window, "Not saved", CHANGED_ELSEWHERE),
        Some(Err(error)) => explain(window, "Not saved", error),
        None => {}
    }
}

/// "Delete" from the menu of a row. A folder with bookmarks in it asks first.
fn delete(window: HWND, control: HWND) {
    let Some(id) = with(|app| app.bookmark_at(control)).flatten() else { return };
    let Some(node) = with(|app| app.bookmarks.node(&id).cloned()).flatten() else { return };
    let held = with(|app| app.bookmarks.folder(&id).and_then(|_| app.bookmarks.page_count(&id))).flatten();
    if let Some(count) = held
        && count > 0
    {
        let asked = format!(
            "Delete this folder and the {count} bookmark{} in it?",
            if count == 1 { "" } else { "s" }
        );
        if dialog::ask(window, "Delete folder", &asked, &["Delete", "Cancel"], 1) != Some(0) {
            return;
        }
    }
    // Another window may have changed the list while the question was open. The file is read
    // again first; the row's bookmark is then not where the row says it was, and nothing is
    // removed.
    refresh();
    let removed = with(|app| app.bookmark_unchanged(&id, &node) && app.bookmark_remove(&id));
    if removed == Some(false) {
        return tell(window, "Not deleted", CHANGED_ELSEWHERE);
    }
    if removed == Some(true) {
        save();
    }
}

/// "Remove" from the menu of a tile: takes that page off the bar.
fn remove_tile(control: HWND) {
    refresh();
    if let Some(id) = tile_id(control)
        && with(|app| app.bookmark_remove(&id)) == Some(true)
    {
        save();
    }
}

/// The bookmark behind a tile: the first one on the bar with its address, which is the one
/// the tiles are made from. The list is to be read again first.
fn tile_id(control: HWND) -> Option<Id> {
    with(|app| {
        let index = app.tiles.iter().position(|t| *t == control)?;
        let url = app.bookmarks.bar_pages().get(index)?.0.clone();
        Some(app.bookmarks.find_by_url(&url).into_iter().find(|(id, _)| id.root == Root::Bar)?.0)
    })
    .flatten()
}

/// The "+" tile: a new shortcut on the bar. The address may be typed without `https://`.
fn add_tile(window: HWND) {
    let fields = [("Name", ""), ("Address", "")];
    let Some(texts) = dialog::prompt(window, "Add shortcut", &fields, "Save") else { return };
    let (Some(name), Some(typed)) = (texts.first(), texts.get(1)) else { return };
    let Some(address) = settings::page_address(typed) else {
        return explain(window, "Not saved", AddError::Url);
    };
    refresh();
    match with(|app| app.bookmark_add(&address, name)) {
        Some(Ok(())) => save(),
        Some(Err(error)) => explain(window, "Not saved", error),
        None => {}
    }
}

/// "Import from HTML file": what another browser exported is added to "Other bookmarks".
fn import_file(window: HWND) {
    let Some(path) = pick_file(window, false) else { return };
    // Its size is read first, so that a huge file is not read whole.
    let text = match std::fs::metadata(&path).map(|m| m.len()) {
        Ok(size) if size > MAX_HTML => return error_box("The bookmarks file is larger than 16 MB."),
        Ok(_) => std::fs::read_to_string(&path),
        Err(error) => Err(error),
    };
    let text = match text {
        Ok(text) if text.len() as u64 <= MAX_HTML => text,
        Ok(_) => return error_box("The bookmarks file is larger than 16 MB."),
        Err(error) => return error_box(&format!("Could not read the bookmarks file: {error}")),
    };
    let (imported, rejected) = Bookmarks::from_html(&text);
    refresh();
    let Some(count) = with(|app| app.bookmarks_import(imported)) else { return };
    log::write(Level::Info, Event::BookmarksImported { count });
    save();
    let mut said =
        format!("{} bookmark{} added to Other bookmarks.", count, if count == 1 { " was" } else { "s were" });
    if rejected > 0 {
        said.push_str(&format!(" {rejected} could not be used."));
    }
    tell(window, "Bookmarks imported", &said);
}

/// "Export to HTML file": every bookmark, in the format other browsers read.
fn export_file(window: HWND) {
    let Some(html) = with(|app| app.bookmarks.to_html()) else { return };
    let Some(path) = pick_file(window, true) else { return };
    // A file the user chose is written as it is, unlike the files in the data directory,
    // which are replaced in one step.
    if let Err(error) = std::fs::write(&path, &html) {
        error_box(&format!("Could not write the bookmarks file: {error}"));
    }
}

/// Asks for a bookmarks file to open, or one to save to. `None` when the user backs out.
fn pick_file(window: HWND, save: bool) -> Option<PathBuf> {
    // The filter is pairs of a description and a pattern, the list ended by a blank.
    let filter: Vec<u16> = "HTML (*.html;*.htm)\0*.html;*.htm\0\0".encode_utf16().collect();
    // The suggested name, in a buffer that then holds the path chosen.
    let mut name: Vec<u16> = "bookmarks.html\0".encode_utf16().collect();
    name.resize(32_768, 0);
    let kind = if save { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST };
    // SAFETY: each pointer is to storage that outlives the call, and the name buffer ends
    // with a blank character.
    let mut info = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window,
        lpstrFilter: PCWSTR::from_raw(filter.as_ptr()),
        lpstrFile: PWSTR::from_raw(name.as_mut_ptr()),
        nMaxFile: name.len() as u32,
        lpstrDefExt: w!("html"),
        // The dialog must not change the working directory: data files may be found through it.
        Flags: OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | kind,
        ..Default::default()
    };
    // SAFETY: the structure is filled in as the dialog requires. Its message loop is why
    // no state is borrowed around this function.
    let chosen = unsafe { if save { GetSaveFileNameW(&mut info) } else { GetOpenFileNameW(&mut info) } };
    if !chosen.as_bool() {
        return None;
    }
    // SAFETY: the buffer is ours, and the dialog leaves it ending with a blank character.
    let path = unsafe { info.lpstrFile.as_wide() };
    (!path.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_wide(path)))
}

/// Saves the bookmarks after a change. Outside the state borrow, so that a failure can be
/// reported in a box of its own while the window keeps answering messages.
fn save() {
    let Some((path, text, unreadable)) =
        with(|app| (app.data_dir.join(FILE), app.bookmarks.serialize(), app.bookmarks_unreadable))
    else {
        return;
    };
    if unreadable {
        return error_box(
            "The bookmarks file could not be read when Habrow started, so nothing is saved over it.\n\nRestart Habrow to read it again.",
        );
    }
    if let Err(error) = store::write(&path, &text) {
        log::write(Level::Warn, Event::SaveFailed { file: FILE });
        error_box(&format!("Could not save {FILE}: {error}"));
    }
}

/// What is said when the bookmark a row showed is no longer there, because another window
/// changed the list first.
const CHANGED_ELSEWHERE: &str = "This bookmark changed in another window. Look at the list again.";

/// A message with one button, shown while the state is not borrowed.
fn tell(window: HWND, title: &str, message: &str) {
    dialog::ask(window, title, message, &["OK"], 0);
}

/// Says why a change was not made, where there is something to say.
fn explain(window: HWND, title: &str, error: AddError) {
    let message = match error {
        AddError::Exists => "This address is already in that folder.",
        AddError::Url => "The address has to start with http:// or https://.",
        AddError::Name => "The folder needs a name.",
        AddError::Full => "The bookmark list is full. Remove a bookmark first.",
        AddError::Depth => "Folders cannot be nested any deeper.",
        // Nothing is there to change any more, so there is nothing to say either.
        AddError::NotFound | AddError::NoFolder | AddError::IntoItself => return,
    };
    tell(window, title, message);
}

/// The menu text for moving a node to the other root.
fn move_to(id: &Id) -> &'static str {
    if id.root == Root::Bar { "Move to Other bookmarks" } else { "Move to Bookmarks bar" }
}

/// The text of a page's row: its title and its address, or the address alone while the
/// page has no title.
fn page_text(title: &str, url: &str) -> String {
    if title.is_empty() {
        return url.to_string();
    }
    let title: String = title.chars().take(ROW_TITLE).collect();
    format!("{title}\t{url}")
}

/// Adds a row that refers to `key`. Its key is its place in `keys`, which is what the page
/// keeps, so that a row can be found again after the page is drawn anew.
fn keyed(
    rows: &mut Vec<(u16, String, Row, usize)>,
    keys: &mut Vec<BookmarkKey>,
    text: String,
    key: BookmarkKey,
) {
    rows.push((BOOKMARK_ROW, text, Row::Link, keys.len()));
    keys.push(key);
}

impl App {
    /// The page shown in the active tab, as `(address, title)`.
    fn current_page(&mut self) -> Option<(String, String)> {
        let tab = self.tabs.get(self.active)?;
        Some((tab.page.borrow().url.clone(), tab.title.clone()))
    }

    /// The bar's pages as the address bar offers them, made anew whenever the bookmarks change.
    fn hints(&self) -> Vec<Shortcut> {
        self.bookmarks
            .bar_pages()
            .into_iter()
            .take(MAX_HINTS)
            .map(|(url, title)| Shortcut { url, title })
            .collect()
    }

    pub(super) fn bookmark_hints(&self) -> &[Shortcut] {
        &self.bookmark_hints
    }

    /// Brings the tiles, the hints and the page into line with the bookmarks. Saving them
    /// is up to whoever changed them, outside the state borrow.
    pub(super) fn bookmarks_shown(&mut self) {
        self.bookmark_hints = self.hints();
        self.build_tiles();
        // A folder that is no longer there leaves the page at its top view.
        if self.bookmark_folder.as_ref().is_some_and(|id| self.bookmarks.folder(id).is_none()) {
            self.bookmark_folder = None;
        }
        if self.on_page(pages::BOOKMARKS_SECTION) {
            self.sync_settings();
        }
    }

    /// Takes in what other windows have saved since this one last looked. Nothing is read
    /// from a file that is not there: that is no change, and a window may hold what it moved
    /// from the old shortcuts without having saved it.
    pub(super) fn reload_bookmarks(&mut self, saved: Option<String>) {
        let Some(saved) =
            saved.filter(|text| bookmarks::is_bookmarks_file(text)).map(|text| Bookmarks::parse(&text))
        else {
            return;
        };
        self.bookmarks_unreadable = false;
        if saved != self.bookmarks {
            self.bookmarks = saved;
            self.bookmarks_shown();
        }
    }

    /// Adds a page to the folder being shown, or to the bar from the top view.
    fn bookmark_add_shown(&mut self, url: &str, title: &str) -> Changed {
        let shown = self.bookmark_folder.as_ref().filter(|id| self.bookmarks.folder(id).is_some()).cloned();
        let parent = shown.unwrap_or_else(|| Id::root(Root::Bar));
        self.bookmarks.add_page(&parent, url, title, actions::now())?;
        self.bookmarks_shown();
        Ok(())
    }

    /// Whether the node at `id` is still the one the row showed.
    fn bookmark_unchanged(&self, id: &Id, node: &Node) -> bool {
        self.bookmarks.node(id) == Some(node)
    }

    /// Edits or renames `id` only while it is still `node`; another window may have
    /// changed the list while a dialog was open.
    fn bookmark_edit_unchanged(&mut self, id: &Id, node: &Node, url: &str, title: &str) -> Changed {
        if !self.bookmark_unchanged(id, node) {
            return Err(AddError::NotFound);
        }
        self.bookmark_edit(id, url, title)
    }

    fn bookmark_rename_unchanged(&mut self, id: &Id, node: &Node, title: &str) -> Changed {
        if !self.bookmark_unchanged(id, node) {
            return Err(AddError::NotFound);
        }
        self.bookmark_rename(id, title)
    }

    /// Moves a bookmark or folder to the other root: what was imported, or what sits in
    /// "Other bookmarks", can thus reach the bar, and the other way round.
    fn bookmark_move(&mut self, id: &Id) -> Changed {
        let root = match id.root {
            Root::Bar => Root::Other,
            Root::Other => Root::Bar,
        };
        let target = Id::root(root);
        let count = self.bookmarks.folder(&target).map_or(0, |f| f.children.len());
        self.bookmarks.move_node(id, &target, count)?;
        self.bookmarks_shown();
        Ok(())
    }

    /// Adds a page to the bar and shows the result.
    fn bookmark_add(&mut self, url: &str, title: &str) -> Changed {
        self.bookmarks.add_page(&Id::root(Root::Bar), url, title, actions::now())?;
        self.bookmarks_shown();
        Ok(())
    }

    /// Makes a folder in the one being shown, or in the bar from the top view, and shows it.
    fn bookmark_new_folder(&mut self, name: &str) -> Changed {
        let shown = self.bookmark_folder.as_ref().filter(|id| self.bookmarks.folder(id).is_some()).cloned();
        let parent = shown.unwrap_or_else(|| Id::root(Root::Bar));
        let id = self.bookmarks.add_folder(&parent, name)?;
        self.bookmarks_shown();
        // Shown from then on, so that the new folder is not out of sight.
        self.bookmark_show_folder(Some(id));
        Ok(())
    }

    /// Changes the address or title of a page, or a folder's name, and shows the result.
    fn bookmark_edit(&mut self, id: &Id, url: &str, title: &str) -> Changed {
        self.bookmarks.edit_page(id, url, title)?;
        self.bookmarks_shown();
        Ok(())
    }

    fn bookmark_rename(&mut self, id: &Id, title: &str) -> Changed {
        self.bookmarks.rename(id, title)?;
        self.bookmarks_shown();
        Ok(())
    }

    /// Takes the node `id` away. Returns false when there was none.
    fn bookmark_remove(&mut self, id: &Id) -> bool {
        let removed = self.bookmarks.remove(id).is_some();
        if removed {
            self.bookmarks_shown();
        }
        removed
    }

    /// Adds what another browser exported to "Other bookmarks", and returns how many
    /// pages that were.
    fn bookmarks_import(&mut self, imported: Bookmarks) -> usize {
        let other = Id::root(Root::Other);
        let (bar, rest) = (imported.bar.children, imported.other.children);
        let count = self.bookmarks.merge(&other, &bar) + self.bookmarks.merge(&other, &rest);
        self.bookmarks_shown();
        count
    }

    /// Shows the folder `id` from the top of the page, or the two roots when `None`.
    fn bookmark_show_folder(&mut self, id: Option<Id>) {
        self.bookmark_folder = id;
        self.scroll = 0;
        // Left alone, the search box would keep showing its matches instead of the folder.
        let _ = unsafe { SetWindowTextW(self.search, w!("")) };
        self.sync_settings();
        self.layout();
    }

    /// The page or folder that the row control shows, if it shows one.
    fn bookmark_at(&self, control: HWND) -> Option<Id> {
        match self.bookmark_key(control)? {
            BookmarkKey::Node(id) => Some(id),
            _ => None,
        }
    }

    /// What the row control refers to, from the keys the rows were last made with.
    fn bookmark_key(&self, control: HWND) -> Option<BookmarkKey> {
        self.bookmark_keys.borrow().get(self.row_key(control)?).cloned()
    }

    /// The rows of the Bookmarks page: four actions, then the two roots, or the folder
    /// being shown, or what the search box matches. Each row's key is its place in
    /// `bookmark_keys`, which is set here, as the rows are.
    pub(super) fn bookmark_rows(&self) -> Vec<(u16, String, Row, usize)> {
        let action = |id: u16, text: &str| (id, text.to_string(), Row::Link, 0);
        // The action rows carry the key 0, which none of their commands reads.
        let mut rows = vec![
            action(BOOKMARK_ADD, "Add bookmark"),
            action(BOOKMARK_NEW_FOLDER, "New folder"),
            action(BOOKMARK_IMPORT, "Import from HTML file"),
            action(BOOKMARK_EXPORT, "Export to HTML file"),
        ];
        let mut keys = Vec::new();
        let query = self.window_text(self.search);
        let shown =
            self.bookmark_folder.as_ref().and_then(|id| self.bookmarks.folder(id).map(|f| (id.clone(), f)));
        if !query.trim().is_empty() {
            for (id, title, url) in self.bookmarks.search(&query) {
                // A folder's match has no address.
                let text = url.map_or_else(|| format!("{title}\tFolder"), |url| page_text(title, url));
                keyed(&mut rows, &mut keys, text, BookmarkKey::Node(id));
            }
            if keys.is_empty() {
                rows.push((0, "No matches".into(), Row::Info, 0));
            }
        } else if let Some((id, folder)) = shown {
            // The folder above, or the top view for one of the roots.
            let back = id.parent().and_then(|up| self.bookmarks.folder(&up).map(|f| f.title.clone()));
            let back = match back {
                Some(title) => format!("Back to {title}"),
                None => "Back to all bookmarks".into(),
            };
            keyed(&mut rows, &mut keys, back, BookmarkKey::Back);
            let items: Vec<(Id, &Node)> =
                folder.children.iter().enumerate().map(|(index, node)| (id.child(index), node)).collect();
            // Folders first, then pages, each in the order the folder keeps them.
            for (id, node) in &items {
                if let Node::Folder(inner) = node {
                    let items = inner.children.len();
                    let plural = if items == 1 { "" } else { "s" };
                    keyed(
                        &mut rows,
                        &mut keys,
                        format!("{}\t{items} item{plural}", inner.title),
                        BookmarkKey::Node(id.clone()),
                    );
                }
            }
            for (id, node) in items {
                if let Node::Page(page) = node {
                    let text = page_text(&page.title, &page.url);
                    keyed(&mut rows, &mut keys, text, BookmarkKey::Node(id));
                }
            }
            if keys.len() == 1 {
                rows.push((0, "This folder is empty".into(), Row::Info, 0));
            }
        } else {
            for root in [Root::Bar, Root::Other] {
                let id = Id::root(root);
                let title = self.bookmarks.folder(&id).map(|f| f.title.as_str()).unwrap_or_default();
                let pages = self.bookmarks.page_count(&id).unwrap_or(0);
                keyed(&mut rows, &mut keys, format!("{title}\t{pages}"), BookmarkKey::Root(root));
            }
        }
        self.bookmark_keys.replace(keys);
        rows
    }

    /// The row commands that need no dialog: open, enter a folder, go back up, and open
    /// in a new tab.
    pub(super) fn bookmark_action(&mut self, command: u16, index: usize) {
        let key = self.bookmark_keys.borrow().get(index).cloned();
        let node = match &key {
            Some(BookmarkKey::Node(id)) => self.bookmarks.node(id).cloned(),
            _ => None,
        };
        match (key, command) {
            (Some(BookmarkKey::Root(root)), BOOKMARK_ROW) => self.bookmark_show_folder(Some(Id::root(root))),
            (Some(BookmarkKey::Back), BOOKMARK_ROW) => {
                let up = self.bookmark_folder.as_ref().and_then(Id::parent);
                self.bookmark_show_folder(up);
            }
            (Some(BookmarkKey::Node(id)), command) => match (node, command) {
                (Some(Node::Folder(_)), BOOKMARK_ROW) => self.bookmark_show_folder(Some(id)),
                (Some(Node::Page(page)), BOOKMARK_ROW) => self.navigate(page.url),
                (Some(Node::Page(page)), BOOKMARK_NEW_TAB) => self.new_tab(page.url, None),
                _ => {}
            },
            _ => {}
        }
    }

    /// The menu of the row control, when it shows a bookmark or a folder.
    pub(super) fn bookmark_menu(&self, control: HWND) -> Option<Vec<menu::Entry>> {
        use menu::{Entry::Line, item};
        let id = self.bookmark_at(control)?;
        match self.bookmarks.node(&id)? {
            Node::Page(_) => Some(vec![
                item(BOOKMARK_EDIT, glyph::PIN, "Edit…", ""),
                item(BOOKMARK_NEW_TAB, glyph::OPEN, "Open in new tab", ""),
                item(BOOKMARK_MOVE, glyph::FOLDER, move_to(&id), ""),
                Line,
                item(BOOKMARK_DELETE, glyph::CLOSE, "Delete", ""),
            ]),
            Node::Folder(_) => Some(vec![
                item(BOOKMARK_EDIT, glyph::FOLDER, "Rename…", ""),
                item(BOOKMARK_MOVE, glyph::FOLDER, move_to(&id), ""),
                Line,
                item(BOOKMARK_DELETE, glyph::CLOSE, "Delete", ""),
            ]),
        }
    }
}
