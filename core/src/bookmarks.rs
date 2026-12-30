//! Bookmarks as a tree with two roots: the **bar**, which the new tab page and the address
//! bar show, and **Other bookmarks**. They are kept as a small text file a person can read,
//! and exchanged with other browsers through the Netscape bookmark HTML format.

use crate::{settings::Shortcut, tabs::can_move};

/// Pages and folders together, over both roots. A file with more keeps only the first ones.
pub const MAX_ITEMS: usize = 2_000;
/// How deep folders may nest below a root. A root is at depth 0.
pub const MAX_DEPTH: usize = 8;
/// Characters kept of a title.
pub const MAX_TITLE: usize = 512;
/// The first line of every bookmark file; text without it is not read as one.
const HEADER: &str = "habrow bookmarks 1";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Root {
    /// Shown on the new tab page and offered in the address bar.
    #[default]
    Bar,
    /// Everything else.
    Other,
}

/// Where a node is: its root, then the place of each node on the way down. No places is
/// the root folder itself. Ids are places, so a change to the tree can leave one pointing
/// at another node or at none: every function that takes an id answers `None` or an error
/// for one that no longer leads anywhere.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Id {
    pub root: Root,
    pub path: Vec<usize>,
}

impl Id {
    /// The folder at the top of `root`, which holds everything in it.
    pub fn root(root: Root) -> Self {
        Self { root, path: Vec::new() }
    }

    /// The node at `index` directly in the folder `self`.
    pub fn child(&self, index: usize) -> Self {
        let mut id = self.clone();
        id.path.push(index);
        id
    }

    /// The folder holding the node, or `None` for a root, which has none.
    pub fn parent(&self) -> Option<Self> {
        let mut parent = self.clone();
        parent.path.pop().is_some().then_some(parent)
    }

    /// How many folders deep the node is.
    pub fn depth(&self) -> usize {
        self.path.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    /// Seconds since 1970, UTC. Zero when unknown.
    pub added: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Page(Bookmark),
    Folder(Folder),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    pub title: String,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmarks {
    pub bar: Folder,
    pub other: Folder,
}

impl Default for Bookmarks {
    fn default() -> Self {
        Self {
            bar: Folder { title: "Bookmarks bar".into(), children: Vec::new() },
            other: Folder { title: "Other bookmarks".into(), children: Vec::new() },
        }
    }
}

/// Why a change was not made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddError {
    /// The folder already has a page with this address.
    Exists,
    /// Not a web address (`http` or `https`), or too long.
    Url,
    /// A folder needs a name.
    Name,
    /// No node has this id.
    NotFound,
    /// No folder has this id: there is none, or it is a page.
    NoFolder,
    /// The tree already holds `MAX_ITEMS` nodes.
    Full,
    /// Folders nest no deeper than `MAX_DEPTH`.
    Depth,
    /// A folder cannot go into itself or into one of its own folders.
    IntoItself,
}

/// Whether `url` may be bookmarked: a web address, of a size and shape any window takes.
pub fn is_web(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && can_move(url)
}

/// Whether `text` is a bookmarks file this version reads: it begins with the header that
/// [`Bookmarks::parse`] requires, exactly. [`Bookmarks::parse`] takes anything else for no
/// bookmarks at all, so this is what keeps a file of another version, or a damaged one, from
/// being mistaken for an empty list and written over. Empty text is not a bookmarks file.
pub fn is_bookmarks_file(text: &str) -> bool {
    text.trim_start_matches('\u{feff}').lines().next() == Some(HEADER)
}

/// Control characters would break the text file into lines, so they become spaces. Titles
/// are kept short, and without space around them.
fn clean_title(title: &str) -> String {
    let clean: String = title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    clean.trim().chars().take(MAX_TITLE).collect()
}

/// What to call a page: its address while it has no title of its own.
fn page_title(page: &Bookmark) -> &str {
    if page.title.is_empty() { &page.url } else { &page.title }
}

/// The name given to a folder that came without one.
const UNTITLED: &str = "Folder";

impl Bookmarks {
    fn root_folder(&self, root: Root) -> &Folder {
        match root {
            Root::Bar => &self.bar,
            Root::Other => &self.other,
        }
    }

    fn root_folder_mut(&mut self, root: Root) -> &mut Folder {
        match root {
            Root::Bar => &mut self.bar,
            Root::Other => &mut self.other,
        }
    }

    /// The folder reached from `root` by taking folder number `index` at each step.
    fn within(&self, root: Root, path: &[usize]) -> Option<&Folder> {
        let mut folder = self.root_folder(root);
        for &index in path {
            folder = match folder.children.get(index)? {
                Node::Folder(inner) => inner,
                Node::Page(_) => return None,
            };
        }
        Some(folder)
    }

    fn within_mut(&mut self, root: Root, path: &[usize]) -> Option<&mut Folder> {
        let mut folder = self.root_folder_mut(root);
        for &index in path {
            folder = match folder.children.get_mut(index)? {
                Node::Folder(inner) => inner,
                Node::Page(_) => return None,
            };
        }
        Some(folder)
    }

    /// The folder with this id: a root, or a folder node. `None` for a page or an id
    /// that leads nowhere.
    pub fn folder(&self, id: &Id) -> Option<&Folder> {
        if id.path.is_empty() {
            return Some(self.root_folder(id.root));
        }
        match self.node(id)? {
            Node::Folder(folder) => Some(folder),
            Node::Page(_) => None,
        }
    }

    fn folder_mut(&mut self, id: &Id) -> Option<&mut Folder> {
        if id.path.is_empty() {
            return Some(self.root_folder_mut(id.root));
        }
        match self.node_mut(id)? {
            Node::Folder(folder) => Some(folder),
            Node::Page(_) => None,
        }
    }

    /// The folder holding the node `id`, and the node's place in it.
    fn place(&self, id: &Id) -> Option<(&Folder, usize)> {
        let (&index, above) = id.path.split_last()?;
        Some((self.within(id.root, above)?, index))
    }

    fn place_mut(&mut self, id: &Id) -> Option<(&mut Folder, usize)> {
        let (&index, above) = id.path.split_last()?;
        Some((self.within_mut(id.root, above)?, index))
    }

    /// The node with this id. A root is a folder but not a node, so it has none.
    pub fn node(&self, id: &Id) -> Option<&Node> {
        let (folder, index) = self.place(id)?;
        folder.children.get(index)
    }

    fn node_mut(&mut self, id: &Id) -> Option<&mut Node> {
        let (folder, index) = self.place_mut(id)?;
        folder.children.get_mut(index)
    }

    /// The page with this id.
    pub fn page(&self, id: &Id) -> Option<&Bookmark> {
        match self.node(id)? {
            Node::Page(page) => Some(page),
            Node::Folder(_) => None,
        }
    }

    /// Every node under both roots, folders counted too.
    pub fn len(&self) -> usize {
        fn count(folder: &Folder) -> usize {
            folder
                .children
                .iter()
                .map(|n| match n {
                    Node::Folder(inner) => 1 + count(inner),
                    Node::Page(_) => 1,
                })
                .sum()
        }
        count(&self.bar) + count(&self.other)
    }

    pub fn is_empty(&self) -> bool {
        self.bar.children.is_empty() && self.other.children.is_empty()
    }

    /// Whether the folder `parent` can still take a node.
    fn check_room(&self, parent: &Id) -> Result<(), AddError> {
        if self.folder(parent).is_none() {
            Err(AddError::NoFolder)
        } else if self.len() >= MAX_ITEMS {
            Err(AddError::Full)
        } else {
            Ok(())
        }
    }

    /// Adds a page to the end of the folder `parent`. The address has to be a web
    /// address that the folder does not already have a page with.
    pub fn add_page(&mut self, parent: &Id, url: &str, title: &str, added: u64) -> Result<Id, AddError> {
        if !is_web(url) {
            return Err(AddError::Url);
        }
        self.check_room(parent)?;
        let folder = self.folder_mut(parent).ok_or(AddError::NoFolder)?;
        if folder.children.iter().any(|n| matches!(n, Node::Page(p) if p.url == url)) {
            return Err(AddError::Exists);
        }
        let id = parent.child(folder.children.len());
        let page = Bookmark { title: clean_title(title), url: url.into(), added };
        folder.children.push(Node::Page(page));
        Ok(id)
    }

    /// Adds an empty folder to the end of the folder `parent`, which must not already be
    /// at the deepest level.
    pub fn add_folder(&mut self, parent: &Id, title: &str) -> Result<Id, AddError> {
        let title = clean_title(title);
        if title.is_empty() {
            return Err(AddError::Name);
        }
        self.check_room(parent)?;
        // The new folder would be one deeper than its parent.
        if parent.depth() >= MAX_DEPTH {
            return Err(AddError::Depth);
        }
        let folder = self.folder_mut(parent).ok_or(AddError::NoFolder)?;
        let id = parent.child(folder.children.len());
        folder.children.push(Node::Folder(Folder { title, children: Vec::new() }));
        Ok(id)
    }

    /// Gives the node `id` a new title: a page's may be empty, a folder's may not.
    pub fn rename(&mut self, id: &Id, title: &str) -> Result<(), AddError> {
        let title = clean_title(title);
        match self.node_mut(id).ok_or(AddError::NotFound)? {
            Node::Page(page) => page.title = title,
            Node::Folder(folder) => {
                if title.is_empty() {
                    return Err(AddError::Name);
                }
                folder.title = title;
            }
        }
        Ok(())
    }

    /// Changes the address and title of the page `id`. As for a new page, the address has
    /// to be a web address that no other page in the folder has.
    pub fn edit_page(&mut self, id: &Id, url: &str, title: &str) -> Result<(), AddError> {
        if !is_web(url) {
            return Err(AddError::Url);
        }
        let (folder, index) = self.place(id).ok_or(AddError::NotFound)?;
        if !matches!(folder.children.get(index), Some(Node::Page(_))) {
            return Err(AddError::NotFound);
        }
        if folder
            .children
            .iter()
            .enumerate()
            .any(|(i, n)| i != index && matches!(n, Node::Page(p) if p.url == url))
        {
            return Err(AddError::Exists);
        }
        let page = self.place_mut(id).and_then(|(f, i)| match f.children.get_mut(i)? {
            Node::Page(page) => Some(page),
            Node::Folder(_) => None,
        });
        if let Some(page) = page {
            page.url = url.into();
            page.title = clean_title(title);
        }
        Ok(())
    }

    /// Takes the node `id` out of the tree, with everything a folder holds.
    pub fn remove(&mut self, id: &Id) -> Option<Node> {
        let (folder, index) = self.place_mut(id)?;
        if index >= folder.children.len() {
            return None;
        }
        Some(folder.children.remove(index))
    }

    /// Puts the node `id` into the folder `new_parent` at `position`, counted once the
    /// node has left where it was. A folder cannot be put into itself or into one of its
    /// own folders.
    pub fn move_node(&mut self, id: &Id, new_parent: &Id, position: usize) -> Result<(), AddError> {
        if self.node(id).is_none() {
            return Err(AddError::NotFound);
        }
        // Checked before the node leaves: taking it out only moves places, it never
        // takes a folder away.
        if self.folder(new_parent).is_none() {
            return Err(AddError::NoFolder);
        }
        let same_root = id.root == new_parent.root;
        if same_root && new_parent.path.starts_with(&id.path) {
            return Err(AddError::IntoItself);
        }
        let Some(old_parent) = id.parent() else { return Err(AddError::NotFound) };
        let index = *id.path.last().ok_or(AddError::NotFound)?;
        // Ids are places, so the target moves up one when the node leaves a folder that
        // is on the way down to it.
        let mut target = new_parent.clone();
        let below = old_parent.path.len();
        if same_root && target.path.len() > below && target.path.starts_with(&old_parent.path) {
            let next = &mut target.path[below];
            if *next > index {
                *next -= 1;
            }
        }
        let node = self.place_mut(id).ok_or(AddError::NotFound)?.0.children.remove(index);
        let folder = self.folder_mut(&target).ok_or(AddError::NoFolder)?;
        folder.children.insert(position.min(folder.children.len()), node);
        Ok(())
    }

    /// Every page with this address, in the order the tree lists them, the bar first.
    pub fn find_by_url(&self, url: &str) -> Vec<(Id, &Bookmark)> {
        let mut found = Vec::new();
        self.walk(&mut |base, index, node| {
            if let Node::Page(page) = node
                && page.url == url
            {
                found.push((base.child(index), page));
            }
        });
        found
    }

    /// Folders and pages whose title or address contains every word of `query`, whatever
    /// the case of the letters. A folder's answer carries no address.
    pub fn search(&self, query: &str) -> Vec<(Id, &str, Option<&str>)> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut found = Vec::new();
        if words.is_empty() {
            return found;
        }
        self.walk(&mut |base, index, node| {
            let (title, url) = match node {
                Node::Folder(folder) => (folder.title.as_str(), None),
                Node::Page(page) => (page_title(page), Some(page.url.as_str())),
            };
            let (title_lower, url_lower) = (title.to_lowercase(), url.map(str::to_lowercase));
            let has = |word: &str| {
                title_lower.contains(word) || url_lower.as_ref().is_some_and(|u| u.contains(word))
            };
            if words.iter().all(|word| has(word)) {
                found.push((base.child(index), title, url));
            }
        });
        found
    }

    /// The pages of the bar in order, each as `(address, title)`, folders' contents included.
    pub fn bar_pages(&self) -> Vec<(String, String)> {
        let mut pages = Vec::new();
        self.walk_root(Root::Bar, &mut |_, _, node| {
            if let Node::Page(page) = node {
                pages.push((page.url.clone(), page.title.clone()));
            }
        });
        pages
    }

    /// How many pages the folder `id` holds, counting those in the folders inside it.
    pub fn page_count(&self, id: &Id) -> Option<usize> {
        fn count(folder: &Folder) -> usize {
            folder
                .children
                .iter()
                .map(|n| match n {
                    Node::Page(_) => 1,
                    Node::Folder(inner) => count(inner),
                })
                .sum()
        }
        Some(count(self.folder(id)?))
    }

    /// Visits every node of one root in order, each with the folder it is directly in
    /// and its place there.
    fn walk_root<'a>(&'a self, root: Root, visit: &mut impl FnMut(&Id, usize, &'a Node)) {
        fn go<'a>(base: &Id, folder: &'a Folder, visit: &mut impl FnMut(&Id, usize, &'a Node)) {
            for (index, node) in folder.children.iter().enumerate() {
                visit(base, index, node);
                if let Node::Folder(inner) = node {
                    go(&base.child(index), inner, visit);
                }
            }
        }
        go(&Id::root(root), self.root_folder(root), visit);
    }

    /// The same over both roots, the bar's first.
    fn walk<'a>(&'a self, visit: &mut impl FnMut(&Id, usize, &'a Node)) {
        for root in [Root::Bar, Root::Other] {
            self.walk_root(root, visit);
        }
    }

    /// Adds the pages among `items` under the folder `parent`, keeping the folders they
    /// are in: a folder that `parent` already has with the same name, whatever the case,
    /// receives what is inside it instead. Nothing already in the tree is changed or
    /// taken away. Returns how many pages were added.
    pub fn merge(&mut self, parent: &Id, items: &[Node]) -> usize {
        let mut added = 0;
        for item in items {
            match item {
                Node::Page(page) => {
                    if self.add_page(parent, &page.url, &page.title, page.added).is_ok() {
                        added += 1;
                    }
                }
                Node::Folder(folder) => {
                    let name = folder.title.to_lowercase();
                    let same = self.folder(parent).and_then(|f| {
                        f.children
                            .iter()
                            .position(|n| matches!(n, Node::Folder(f) if f.title.to_lowercase() == name))
                    });
                    let target = match same {
                        Some(index) => parent.child(index),
                        None => self.add_folder(parent, &folder.title).unwrap_or_else(|_| parent.clone()),
                    };
                    added += self.merge(&target, &folder.children);
                }
            }
        }
        added
    }

    /// The bookmarks as lines a person can read, one per node, tab-indented by depth:
    /// `B<TAB>address<TAB>title<TAB>added` for a page and `F<TAB>title` for a folder.
    pub fn serialize(&self) -> String {
        fn write(folder: &Folder, depth: usize, out: &mut String) {
            for node in &folder.children {
                out.push_str(&"\t".repeat(depth));
                match node {
                    Node::Folder(inner) => {
                        out.push_str(&format!("F\t{}\n", clean_title(&inner.title)));
                        write(inner, depth + 1, out);
                    }
                    Node::Page(page) => {
                        out.push_str(&format!(
                            "B\t{}\t{}\t{}\n",
                            page.url,
                            clean_title(&page.title),
                            page.added
                        ));
                    }
                }
            }
        }
        let mut out = format!("{HEADER}\n");
        for root in [Root::Bar, Root::Other] {
            out.push_str(&format!("F\t{}\n", clean_title(&self.root_folder(root).title)));
            write(self.root_folder(root), 1, &mut out);
        }
        out
    }

    /// Reads what [`Bookmarks::serialize`] wrote. Text without the header is taken to be
    /// no bookmark file at all and gives an empty tree. A line that cannot be understood is
    /// left out, and one deeper than folders may go is kept in the deepest folder there is.
    pub fn parse(text: &str) -> Self {
        let mut lines = text.trim_start_matches('\u{feff}').lines();
        if lines.next() != Some(HEADER) {
            return Self::default();
        }
        let mut bookmarks = Self::default();
        // The folder that lines with `index + 1` tabs go into: the folder named by the last
        // line with `index` tabs, or, at 0, a root. `None` where that line named a folder
        // too deep to keep, so that deeper lines stay with the folder above it.
        let mut parents: Vec<Option<Id>> = vec![Some(Id::root(Root::Bar))];
        let mut roots = 0;
        let mut full = false;
        for line in lines {
            let depth = line.len() - line.trim_start_matches('\t').len();
            let rest = &line[depth..];
            let (kind, fields) = rest.split_once('\t').unwrap_or((rest, ""));
            if depth == 0 && kind == "F" {
                // A top-level folder. The first one named is the bar, and any other one
                // is "Other bookmarks".
                roots += 1;
                let root = if roots == 1 { Root::Bar } else { Root::Other };
                parents = vec![Some(Id::root(root))];
                continue;
            }
            // Lines with `depth` tabs go into the folder named by the last line with one
            // tab fewer, wherever that line is; with none at all, into the current root.
            let parent = parents[..depth.min(parents.len())]
                .iter()
                .rev()
                .chain(parents.first())
                .find_map(Option::as_ref)
                .cloned()
                .unwrap_or_else(|| Id::root(Root::Bar));
            if kind == "B" {
                let fields: Vec<&str> = fields.splitn(3, '\t').collect();
                let (url, title) = (fields[0], fields.get(1).copied().unwrap_or(""));
                let added = fields.get(2).and_then(|a| a.parse().ok()).unwrap_or(0);
                if !full && let Err(error) = bookmarks.add_page(&parent, url, title, added) {
                    full = error == AddError::Full;
                }
            } else if kind == "F" {
                let title = clean_title(fields);
                let made = if full {
                    Err(AddError::Full)
                } else {
                    bookmarks.add_folder(&parent, if title.is_empty() { UNTITLED } else { &title })
                };
                parents.resize(depth, None);
                parents.push(made.ok());
            }
        }
        bookmarks
    }

    /// The bookmarks in the HTML format every browser can import.
    pub fn to_html(&self) -> String {
        fn write(folder: &Folder, depth: usize, out: &mut String) {
            let indent = "    ".repeat(depth);
            for node in &folder.children {
                match node {
                    Node::Page(page) => {
                        let added = if page.added > 0 {
                            format!(" ADD_DATE=\"{}\"", page.added)
                        } else {
                            String::new()
                        };
                        out.push_str(&format!(
                            "{indent}<DT><A HREF=\"{}\"{added}>{}</A>\n",
                            escape(&page.url),
                            escape(&page.title)
                        ));
                    }
                    Node::Folder(inner) => {
                        out.push_str(&format!(
                            "{indent}<DT><H3>{}</H3>\n{indent}<DL><p>\n",
                            escape(&inner.title)
                        ));
                        write(inner, depth + 1, out);
                        out.push_str(&format!("{indent}</DL><p>\n"));
                    }
                }
            }
        }
        let mut out = String::from(HTML_HEAD);
        // Browsers show the folder marked as the toolbar where they keep their own bar.
        for (root, toolbar) in [(Root::Bar, true), (Root::Other, false)] {
            let mark = if toolbar { " PERSONAL_TOOLBAR_FOLDER=\"true\"" } else { "" };
            let title = escape(&self.root_folder(root).title);
            out.push_str(&format!("    <DT><H3{mark}>{title}</H3>\n    <DL><p>\n"));
            write(self.root_folder(root), 2, &mut out);
            out.push_str("    </DL><p>\n");
        }
        out.push_str("</DL><p>\n");
        out
    }

    /// Reads what a browser exported. Anything that is not a web link, or that the limits
    /// leave no room for, is left out and counted. The folder other browsers mark as their
    /// toolbar, or name as this browser names the bar, is read as the bar; the one named
    /// "Other bookmarks" as that root; everything else is filed under that root.
    pub fn from_html(text: &str) -> (Self, usize) {
        let mut bookmarks = Self::default();
        let mut rejected = 0;
        let mut tags = Tags { text, at: 0 };
        // One entry per `<DL>` open: the folder whose items it holds, when it is a folder's own.
        let mut open: Vec<Option<Id>> = Vec::new();
        // `<DL>`s minus `</DL>`s, counted past what `open` keeps a place for.
        let mut depth = 0usize;
        // The folder named by the last `<H3>`, which the next `<DL>` holds the items of.
        let mut named: Option<Id> = None;
        let mut full = false;
        while let Some(tag) = tags.next() {
            let (closing, name) = tag.name.strip_prefix('/').map_or((false, tag.name), |r| (true, r));
            let is = |n: &str| name.eq_ignore_ascii_case(n);
            if is("dl") {
                if closing {
                    depth = depth.saturating_sub(1);
                    if open.len() > depth {
                        open.pop();
                    }
                    named = None;
                } else {
                    depth += 1;
                    let folder = named.take();
                    if open.len() < MAX_DEPTH + 2 {
                        open.push(folder);
                    }
                }
            } else if !closing && is("h3") {
                let title = clean_title(&tags.text_until("h3"));
                // The file's top level: no folder is open, only list tags.
                let top = !open.iter().any(Option::is_some);
                let toolbar = attribute(tag.attributes, "PERSONAL_TOOLBAR_FOLDER")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true"));
                named = if top && (toolbar || is_bar_name(&title)) {
                    Some(Id::root(Root::Bar))
                } else if top && title.eq_ignore_ascii_case("Other bookmarks") {
                    Some(Id::root(Root::Other))
                } else {
                    let name = if title.is_empty() { UNTITLED } else { title.as_str() };
                    bookmarks.add_folder(&inside(&open), name).ok()
                };
            } else if !closing && is("a") {
                let title = clean_title(&tags.text_until("a"));
                // A link without an address is not a bookmark.
                let Some(href) = attribute(tag.attributes, "HREF") else { continue };
                if full {
                    rejected += 1;
                    continue;
                }
                let added = attribute(tag.attributes, "ADD_DATE")
                    .and_then(|v| v.trim().parse().ok())
                    .map(seconds)
                    .unwrap_or(0);
                if let Err(error) = bookmarks.add_page(&inside(&open), &href, &title, added) {
                    full = error == AddError::Full;
                    rejected += 1;
                }
            }
        }
        (bookmarks, rejected)
    }

    /// The shortcuts of earlier versions, which were a flat list, as the bar, in order.
    pub fn from_shortcuts(list: &[Shortcut]) -> Self {
        let mut bookmarks = Self::default();
        let bar = Id::root(Root::Bar);
        for shortcut in list {
            let _ = bookmarks.add_page(&bar, &shortcut.url, &shortcut.title, 0);
        }
        bookmarks
    }
}

/// The folder the items of the innermost open `<DL>` go into. With no folder open that
/// is "Other bookmarks", which is where everything without a place of its own goes.
fn inside(open: &[Option<Id>]) -> Id {
    open.iter().rev().find_map(Option::as_ref).cloned().unwrap_or_else(|| Id::root(Root::Other))
}

/// What browsers call the folder they show as their toolbar.
fn is_bar_name(title: &str) -> bool {
    ["bookmarks bar", "bookmarks toolbar", "personal toolbar"].contains(&title.to_lowercase().as_str())
}

/// Some exporters count milliseconds.
fn seconds(time: u64) -> u64 {
    if time > 100_000_000_000 { time / 1000 } else { time }
}

const HTML_HEAD: &str = concat!(
    "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n",
    "<!-- This is an automatically generated file.\n",
    "     It will be read and overwritten.\n",
    "     DO NOT EDIT! -->\n",
    "<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n",
    "<TITLE>Bookmarks</TITLE>\n",
    "<H1>Bookmarks</H1>\n",
    "<DL><p>\n",
);

/// `&`, `<`, `>` and `"` as entities, which is what bookmark files are made of.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// The five named entities bookmark files use, and numeric ones, as characters. An `&`
/// that does not start one of those is an ordinary character.
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        match entity(after).and_then(|name| Some((name, decode(name)?))) {
            Some((name, c)) => {
                out.push(c);
                rest = &after[name.len() + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// What stands between `&` and `;` when `text` starts with an entity: a run of letters
/// and digits, which may start with `#`.
fn entity(text: &str) -> Option<&str> {
    let end = text.bytes().position(|b| !b.is_ascii_alphanumeric() && b != b'#').unwrap_or(text.len());
    (end > 0 && text[end..].starts_with(';')).then_some(&text[..end])
}

/// The character an entity stands for.
fn decode(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ if name.starts_with('#') => {
            let digits = &name[1..];
            // As in HTML, a number that is no character gives the replacement character.
            let value = match digits.strip_prefix(|c| c == 'x' || c == 'X') {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => digits.parse(),
            }
            .unwrap_or(u32::MAX);
            Some(char::from_u32(value).unwrap_or('\u{FFFD}'))
        }
        _ => None,
    }
}

/// The value of the attribute `name` of a tag, whatever the case of either, with its
/// entities decoded. `None` when the tag has no such attribute.
fn attribute(attributes: &str, name: &str) -> Option<String> {
    // Lower-casing keeps every byte in place, so a place found in it counts for the text.
    let (lower, name) = (attributes.to_ascii_lowercase(), name.to_ascii_lowercase());
    let mut from = 0;
    while let Some(at) = lower[from..].find(&name) {
        let at = from + at;
        from = at + name.len();
        // The name has to stand alone: `data-href` is another attribute.
        let alone = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let value = &attributes[from..];
        if !alone || !value.trim_start().starts_with('=') {
            continue;
        }
        let value = value.trim_start()[1..].trim_start();
        let value = match value.as_bytes().first() {
            Some(&quote @ (b'"' | b'\'')) => {
                let end = value[1..].find(quote as char)? + 1;
                &value[1..end]
            }
            _ => value.split_whitespace().next().unwrap_or(""),
        };
        return Some(unescape(value));
    }
    None
}

/// Where the tag that starts at `start` ends: the first `>` outside quotes. `None` if it
/// never does.
fn tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut quote = 0u8;
    bytes[start + 1..]
        .iter()
        .position(|&b| {
            if quote != 0 {
                if b == quote {
                    quote = 0;
                }
            } else if b == b'"' || b == b'\'' {
                quote = b;
            } else {
                return b == b'>';
            }
            false
        })
        .map(|at| start + 1 + at)
}

/// A tag as the scanner sees it.
struct Tag<'a> {
    /// From after `<` up to the first space, so `/A` is what closes `A`.
    name: &'a str,
    /// The rest of the tag up to `>`.
    attributes: &'a str,
}

/// Walks over the tags of an HTML text. It knows what bookmark files are made of and
/// assumes nothing about anything else: a tag that is never closed ends the walk, and a
/// text is used up rather than read past.
struct Tags<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Tags<'a> {
    /// The next tag, or `None` once the text is used up or a tag is never closed.
    fn next(&mut self) -> Option<Tag<'a>> {
        let bytes = self.text.as_bytes();
        loop {
            let start = self.at + self.text.get(self.at..)?.find('<')?;
            // A comment ends at `-->`, or with the text.
            if bytes[start..].starts_with(b"<!--") {
                self.at = self.text[start + 4..].find("-->").map_or(self.text.len(), |end| start + 7 + end);
                continue;
            }
            let end = tag_end(bytes, start)?;
            self.at = end + 1;
            let inner = &self.text[start + 1..end];
            let (name, attributes) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
            return Some(Tag { name, attributes });
        }
    }

    /// The text from here up to the closing `</name>`, without the tags in it. It stops
    /// short at a tag that opens or closes a list, a folder or a link, which is left for
    /// [`Tags::next`] unless it is that closing tag.
    fn text_until(&mut self, name: &str) -> String {
        let bytes = self.text.as_bytes();
        let mut text = String::new();
        let mut from = self.at;
        loop {
            let Some(start) = self.text[from..].find('<').map(|at| from + at) else {
                text.push_str(&self.text[from..]);
                self.at = self.text.len();
                break;
            };
            text.push_str(&self.text[from..start]);
            let Some(end) = tag_end(bytes, start) else {
                self.at = self.text.len();
                break;
            };
            let inner = &self.text[start + 1..end];
            let (tag, _) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
            let (closing, bare) = tag.strip_prefix('/').map_or((false, tag), |rest| (true, rest));
            if ["a", "h3", "dl"].iter().any(|t| bare.eq_ignore_ascii_case(t)) {
                // The closing tag belongs to the text. Any other goes back to `next`.
                self.at = if closing && bare.eq_ignore_ascii_case(name) { end + 1 } else { start };
                break;
            }
            from = end + 1;
        }
        unescape(&text)
    }
}
