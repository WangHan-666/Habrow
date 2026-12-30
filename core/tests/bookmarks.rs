use browser_core::{
    bookmarks::{
        AddError, Bookmarks, Folder, Id, MAX_DEPTH, MAX_ITEMS, MAX_TITLE, Node, Root, is_bookmarks_file,
    },
    settings::{MAX_SHORTCUTS, Shortcut, add_shortcut},
};

#[test]
fn only_this_versions_file_is_taken_for_one() {
    // The header exactly, with or without a byte order mark and with either line ending.
    assert!(is_bookmarks_file("habrow bookmarks 1\n"));
    assert!(is_bookmarks_file("habrow bookmarks 1"));
    assert!(is_bookmarks_file("\u{feff}habrow bookmarks 1\r\nF\tBar\n"));
    // Nothing else. Each of these is read by `parse` as an empty list, which is why the
    // exact check is what keeps such a file from being written over as if it held nothing.
    for text in ["", "\n", "habrow bookmarks", "habrow bookmarks 2\n", "F\tBar\n", "HABROW BOOKMARKS 1\n"] {
        assert!(!is_bookmarks_file(text), "{text:?}");
        assert_eq!(Bookmarks::parse(text), Bookmarks::default(), "{text:?}");
    }
}

fn page(url: &str, title: &str, added: u64) -> Node {
    Node::Page(browser_core::bookmarks::Bookmark { url: url.into(), title: title.into(), added })
}

fn folder(title: &str, children: Vec<Node>) -> Node {
    Node::Folder(Folder { title: title.into(), children })
}

/// The bar holds a folder "News" with a page, a deeper folder "Deep" with an untitled
/// page, then a page; "Other bookmarks" one page.
fn sample() -> Bookmarks {
    let mut b = Bookmarks::default();
    let (bar, other) = (Id::root(Root::Bar), Id::root(Root::Other));
    let news = b.add_folder(&bar, "News").unwrap();
    b.add_page(&news, "https://news.test/", "News\tdaily\n", 5).unwrap();
    let deep = b.add_folder(&news, "Deep").unwrap();
    b.add_page(&deep, "https://deep.test/", "", 2).unwrap();
    b.add_page(&bar, "https://a.test/", "Alpha & <Beta>", 1).unwrap();
    b.add_page(&other, "https://other.test/", "Other", 3).unwrap();
    b
}

#[test]
fn a_tree_with_two_roots() {
    let mut b = Bookmarks::default();
    assert!(b.is_empty() && b.bar_pages().is_empty());
    assert_eq!(b.len(), 0);
    let (bar, other) = (Id::root(Root::Bar), Id::root(Root::Other));
    let first = b.add_page(&bar, "https://a.test/", "A", 1).unwrap();
    assert_eq!(first, bar.child(0));
    assert_eq!(b.add_page(&bar, "https://a.test/", "again", 2), Err(AddError::Exists));
    // The same address somewhere else is another bookmark.
    assert!(b.add_page(&other, "https://a.test/", "again", 2).is_ok());
    for bad in ["", "file:///c:/x", "javascript:alert(1)", "about:blank", "https://a/\n", "ftp://a.test/"] {
        assert_eq!(b.add_page(&bar, bad, "x", 0), Err(AddError::Url), "{bad:?}");
    }
    let long = format!("https://a.test/{}", "a".repeat(32 * 1024));
    assert_eq!(b.add_page(&bar, &long, "x", 0), Err(AddError::Url));
    // A page is not a folder, and neither is a place that leads nowhere.
    assert_eq!(b.add_folder(&first, "x"), Err(AddError::NoFolder));
    assert_eq!(b.add_folder(&Id::root(Root::Bar).child(9), "x"), Err(AddError::NoFolder));
    assert_eq!(b.add_folder(&bar, "  \t"), Err(AddError::Name));
    let news = b.add_folder(&bar, " News ").unwrap();
    assert_eq!(b.folder(&news).unwrap().title, "News");
    // Two pages in the bar, one in the other root, one folder.
    assert_eq!(b.len(), 3);
    assert!(!b.is_empty());
}

#[test]
fn ids_that_lead_nowhere_are_harmless() {
    let mut b = sample();
    let nowhere = Id::root(Root::Bar).child(9).child(2);
    let page = Id::root(Root::Bar).child(1);
    // A page is not a folder, and neither is a place that leads nowhere.
    for id in [&nowhere, &page] {
        assert!(b.folder(id).is_none() && b.page_count(id).is_none(), "{id:?}");
    }
    assert!(b.node(&nowhere).is_none() && b.page(&nowhere).is_none());
    assert!(b.remove(&nowhere).is_none());
    assert_eq!(b.rename(&nowhere, "x"), Err(AddError::NotFound));
    assert_eq!(b.edit_page(&nowhere, "https://x.test/", "x"), Err(AddError::NotFound));
    assert_eq!(b.move_node(&nowhere, &Id::root(Root::Bar), 0), Err(AddError::NotFound));
    // A root is a folder, but not a node: it cannot be renamed, edited, moved or removed.
    for root in [Root::Bar, Root::Other] {
        let id = Id::root(root);
        assert!(b.folder(&id).is_some() && b.node(&id).is_none());
        assert!(b.remove(&id).is_none());
        assert_eq!(b.rename(&id, "x"), Err(AddError::NotFound));
        assert_eq!(b.edit_page(&id, "https://x.test/", "x"), Err(AddError::NotFound));
        assert_eq!(b.move_node(&id, &Id::root(Root::Other), 0), Err(AddError::NotFound));
    }
    assert_eq!(b, sample());
}

#[test]
fn renames_edits_and_removes() {
    let mut b = sample();
    let (news, deep_page) = (Id::root(Root::Bar).child(0), Id::root(Root::Bar).child(0).child(1).child(0));
    assert!(b.rename(&deep_page, "").is_ok());
    assert_eq!(b.page(&deep_page).unwrap().title, "");
    assert_eq!(b.rename(&news, " \t "), Err(AddError::Name));
    assert!(b.rename(&news, "Head\tes").is_ok());
    assert_eq!(b.folder(&news).unwrap().title, "Head es");
    // Control characters are cleaned but the title is not lost.
    assert!(b.rename(&deep_page, "  A\tB\nC  ").is_ok());
    assert_eq!(b.page(&deep_page).unwrap().title, "A B C");

    let a = Id::root(Root::Bar).child(1);
    let dup = b.add_page(&Id::root(Root::Bar), "https://dup.test/", "Dup", 0).unwrap();
    // The same address in another folder is no duplicate.
    assert!(b.edit_page(&a, "https://other.test/", "Other copy").is_ok());
    assert_eq!(b.edit_page(&a, "https://dup.test/", "x"), Err(AddError::Exists));
    assert_eq!(b.edit_page(&a, "javascript:alert(1)", "x"), Err(AddError::Url));
    assert_eq!(b.edit_page(&news, "https://x.test/", "x"), Err(AddError::NotFound));
    // Changing nothing but the title keeps the address.
    assert!(b.edit_page(&a, "https://new.test/", "Renamed").is_ok());
    assert_eq!(
        b.page(&a).unwrap(),
        &browser_core::bookmarks::Bookmark {
            title: "Renamed".into(),
            url: "https://new.test/".into(),
            added: 1,
        }
    );

    assert_eq!(b.remove(&dup), Some(page("https://dup.test/", "Dup", 0)));
    assert_eq!(b.remove(&a), Some(page("https://new.test/", "Renamed", 1)));
    assert!(b.remove(&a).is_none());
    // A folder takes its contents with it.
    assert_eq!(
        b.remove(&news).map(|n| match n {
            Node::Folder(f) => f.children.len(),
            Node::Page(_) => 0,
        }),
        Some(2)
    );
    assert_eq!(b.len(), 1);
    assert!(b.bar.children.is_empty());
}

#[test]
fn folders_nest_only_so_deep() {
    let mut b = Bookmarks::default();
    let mut here = Id::root(Root::Bar);
    for _ in 0..MAX_DEPTH {
        here = b.add_folder(&here, "f").unwrap();
    }
    assert_eq!(here.depth(), MAX_DEPTH);
    assert_eq!(b.add_folder(&here, "too deep"), Err(AddError::Depth));
    // A page still fits in the deepest folder.
    assert!(b.add_page(&here, "https://deep.test/", "Deep", 0).is_ok());
    assert_eq!(b.page_count(&Id::root(Root::Bar)), Some(1));
}

#[test]
fn the_tree_has_room_for_a_limited_number_of_items() {
    let mut b = Bookmarks::default();
    let bar = Id::root(Root::Bar);
    for i in 0..MAX_ITEMS - 1 {
        assert!(b.add_page(&bar, &format!("https://{i}.test/"), "x", 0).is_ok());
    }
    // Folders count as items too.
    let last = b.add_folder(&bar, "last").unwrap();
    assert_eq!(b.add_page(&bar, "https://over.test/", "x", 0), Err(AddError::Full));
    assert_eq!(b.add_folder(&last, "over"), Err(AddError::Full));
    assert_eq!(b.len(), MAX_ITEMS);
}

#[test]
fn titles_are_short_and_single_line() {
    let mut b = Bookmarks::default();
    let id = b
        .add_page(&Id::root(Root::Bar), "https://a.test/", &format!("x\u{7}{}", "y".repeat(1000)), 0)
        .unwrap();
    let title = &b.page(&id).unwrap().title;
    assert_eq!(title.chars().count(), MAX_TITLE);
    assert!(!title.contains(char::is_control) && title.starts_with("x y"));
}

#[test]
fn nodes_move_without_losing_their_place() {
    // Ids are places, so after every move the test finds the nodes again where they are now.
    let name = |n: &Node| match n {
        Node::Page(p) => p.url.clone(),
        Node::Folder(f) => f.title.clone(),
    };
    let mut b = Bookmarks::default();
    let (bar, other) = (Id::root(Root::Bar), Id::root(Root::Other));
    b.add_page(&bar, "https://a.test/", "A", 0).unwrap();
    let f1 = b.add_folder(&bar, "F1").unwrap();
    b.add_page(&f1, "https://b.test/", "B", 0).unwrap();
    let f2 = b.add_folder(&f1, "F2").unwrap();
    b.add_page(&f2, "https://c.test/", "C", 0).unwrap();
    let d = b.add_page(&bar, "https://d.test/", "D", 0).unwrap();
    let listed = |b: &Bookmarks| b.bar.children.iter().map(name).collect::<Vec<_>>();
    assert_eq!(listed(&b), ["https://a.test/", "F1", "https://d.test/"]);

    assert!(b.move_node(&d, &bar, 0).is_ok());
    assert_eq!(listed(&b), ["https://d.test/", "https://a.test/", "F1"]);

    // Moving A, which comes before F1, into F2: F2 is one place higher once A has left.
    let f2 = bar.child(2).child(1);
    assert!(b.move_node(&bar.child(1), &f2, 0).is_ok());
    assert_eq!(listed(&b), ["https://d.test/", "F1"]);
    let f1 = bar.child(1);
    let f2 = f1.child(1);
    assert_eq!(b.node(&f2.child(0)).map(name), Some("https://a.test/".into()));
    assert_eq!(b.node(&f2.child(1)).map(name), Some("https://c.test/".into()));

    // A folder cannot go into itself or into what it holds.
    assert_eq!(b.move_node(&f1, &f1, 0), Err(AddError::IntoItself));
    assert_eq!(b.move_node(&f1, &f2, 0), Err(AddError::IntoItself));
    // Nor into a page, or to nowhere.
    let (b_page, c) = (f1.child(0), f2.child(1));
    assert_eq!(b.move_node(&c, &b_page, 0), Err(AddError::NoFolder));
    assert_eq!(b.move_node(&c, &bar.child(7), 0), Err(AddError::NoFolder));
    // A place past the end puts the node last.
    assert!(b.move_node(&b_page, &f1, 99).is_ok());
    assert_eq!(b.node(&f1.child(0)).map(name), Some("F2".into()));
    assert_eq!(b.node(&f1.child(1)).map(name), Some("https://b.test/".into()));
    // Into the other root.
    let c = f1.child(0).child(1);
    assert!(b.move_node(&c, &other, 99).is_ok());
    assert!(matches!(&b.other.children[..], [Node::Page(p)] if p.url == "https://c.test/"));
    assert!(b.node(&c).is_none());
    // A page can go into a folder of the other root as well.
    let target = b.add_folder(&other, "T").unwrap();
    let d = bar.child(0);
    assert!(b.move_node(&d, &target, 0).is_ok());
    assert_eq!(b.node(&target.child(0)).map(name), Some("https://d.test/".into()));
    assert_eq!(listed(&b), ["F1"]);
}

#[test]
fn pages_are_found_by_address_and_by_words() {
    let b = sample();
    let found = b.find_by_url("https://news.test/");
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].0.clone(), found[0].1.title.clone()),
        (Id::root(Root::Bar).child(0).child(0), "News daily".into())
    );
    let mut twice = b.clone();
    twice.add_page(&Id::root(Root::Other), "https://a.test/", "copy", 0).unwrap();
    let found = twice.find_by_url("https://a.test/");
    assert_eq!(found.iter().map(|(id, _)| id.root).collect::<Vec<_>>(), [Root::Bar, Root::Other]);
    assert!(b.find_by_url("https://nothing.test/").is_empty());

    let search = |query: &str| {
        b.search(query)
            .into_iter()
            .map(|(id, title, url)| (id, title.to_string(), url.map(str::to_string)))
            .collect::<Vec<_>>()
    };
    assert!(search("").is_empty() && search("   ").is_empty());
    // Folders are found by name, pages by title or by address, whatever the case.
    let (bar, news) = (Id::root(Root::Bar), Id::root(Root::Bar).child(0));
    assert_eq!(
        search("NEWS"),
        [
            (news.clone(), "News".into(), None),
            (news.child(0), "News daily".into(), Some("https://news.test/".into())),
        ]
    );
    // Every word has to be somewhere in the entry.
    assert_eq!(
        search("daily NEWS"),
        [(news.child(0), "News daily".into(), Some("https://news.test/".into()))]
    );
    assert!(search("daily other").is_empty());
    // A page without a title is found by its address, which stands in for it.
    assert_eq!(
        search("deep"),
        [
            (news.child(1), "Deep".into(), None),
            (news.child(1).child(0), "https://deep.test/".into(), Some("https://deep.test/".into())),
        ]
    );
    assert_eq!(search("beta"), [(bar.child(1), "Alpha & <Beta>".into(), Some("https://a.test/".into()))]);
    assert_eq!(search("a.test"), [(bar.child(1), "Alpha & <Beta>".into(), Some("https://a.test/".into()))]);
}

#[test]
fn the_bar_lists_its_pages_in_order_folders_included() {
    let b = sample();
    assert_eq!(
        b.bar_pages(),
        [
            ("https://news.test/".into(), "News daily".into()),
            ("https://deep.test/".into(), String::new()),
            ("https://a.test/".into(), "Alpha & <Beta>".into()),
        ]
    );
    assert_eq!(b.page_count(&Id::root(Root::Bar)), Some(3));
    assert_eq!(b.page_count(&Id::root(Root::Other)), Some(1));
    assert_eq!(b.page_count(&Id::root(Root::Bar).child(0)), Some(2));
}

#[test]
fn the_text_file_round_trips() {
    let b = sample();
    let text = b.serialize();
    assert!(text.starts_with(
        "habrow bookmarks 1\nF\tBookmarks bar\n\tF\tNews\n\t\tB\thttps://news.test/\tNews daily\t5\n"
    ));
    assert!(text.contains("F\tOther bookmarks\n\tB\thttps://other.test/\tOther\t3\n"));
    assert_eq!(Bookmarks::parse(&text), b);
    // Once more through the file, and with Windows line ends and a byte order mark.
    let windows = format!("\u{feff}{}", text.replace('\n', "\r\n"));
    assert_eq!(Bookmarks::parse(&windows), b);
    // A title made outside the functions is cleaned on the way out.
    let mut raw = Bookmarks::default();
    raw.bar.children.push(page("https://a.test/", "x\ty", 0));
    assert!(raw.serialize().contains("B\thttps://a.test/\tx y\t0\n"));
}

#[test]
fn damaged_text_files_lose_lines_not_bookmarks() {
    let empty = Bookmarks::default();
    for text in
        ["", "junk", "habrow bookmarks 2\nF\tBookmarks bar\n", "\nhabrow bookmarks 1\n", "habrow bookmarks 1"]
    {
        assert_eq!(Bookmarks::parse(text), empty, "{text:?}");
    }
    let text = concat!(
        "habrow bookmarks 1\n",
        "F\tBookmarks bar\n",
        "B\thttps://a.test/\tA\t1\n",
        "B\tnot a url\tBad\n",
        "B\tjavascript:alert(1)\tBad\n",
        "B\n",
        "X\tunknown\n",
        "\tF\tSub\n",
        "\t\tB\thttps://s.test/\tDeep\tseven\n",
        "\t\t\tB\thttps://deeper.test/\t\tDeeper\n",
        "\t\tB\thttps://sub.test/\t\n",
        "F\tOther bookmarks\n",
        "F\tA third root\n",
        "\tB\thttps://third.test/\tThird\n",
        "B\thttps://c.test/\tC\t3\n",
    );
    let b = Bookmarks::parse(text);
    assert_eq!(
        b.bar.children,
        [
            page("https://a.test/", "A", 1),
            folder(
                "Sub",
                vec![
                    page("https://s.test/", "Deep", 0),
                    // Deeper than the folder it was written under: kept with the one above. The
                    // third field is the date, so a line with no title gets none.
                    page("https://deeper.test/", "", 0),
                    page("https://sub.test/", "", 0),
                ]
            ),
        ]
    );
    // Whatever comes after a third top-level folder is filed under "Other bookmarks".
    assert_eq!(b.other.children, [page("https://third.test/", "Third", 0), page("https://c.test/", "C", 3)]);
    assert_eq!(Bookmarks::parse(&b.serialize()), b);

    // Pages before any folder line go into the bar.
    let b = Bookmarks::parse("habrow bookmarks 1\nB\thttps://top.test/\tTop\n");
    assert_eq!(b.bar.children, [page("https://top.test/", "Top", 0)]);
}

#[test]
fn text_files_respect_the_limits() {
    let mut deep = String::from("habrow bookmarks 1\nF\tBookmarks bar\n");
    for level in 1..=12 {
        deep.push_str(&format!("{}F\tLevel {level}\n", "\t".repeat(level)));
    }
    deep.push_str(&format!("{}B\thttps://leaf.test/\tLeaf\t0\n", "\t".repeat(13)));
    let b = Bookmarks::parse(&deep);
    let mut here = Id::root(Root::Bar);
    for level in 1..=MAX_DEPTH {
        here = here.child(0);
        assert_eq!(b.folder(&here).unwrap().title, format!("Level {level}"));
    }
    assert_eq!(b.node(&here).unwrap(), &folder("Level 8", vec![page("https://leaf.test/", "Leaf", 0)]));
    assert_eq!(Bookmarks::parse(&b.serialize()), b);

    let mut many = String::from("habrow bookmarks 1\nF\tBookmarks bar\n");
    for i in 0..MAX_ITEMS + 500 {
        many.push_str(&format!("B\thttps://{i}.test/\tT{i}\t{i}\n"));
    }
    let b = Bookmarks::parse(&many);
    assert_eq!(b.len(), MAX_ITEMS);
    assert!(b.bar.children.iter().all(|n| matches!(n, Node::Page(_))));
}

#[test]
fn old_shortcuts_become_the_bar() {
    let mut list = Vec::new();
    assert!(add_shortcut(&mut list, "https://a.test/", "A"));
    assert!(add_shortcut(&mut list, "https://b.test/", "B\tC"));
    assert!(!add_shortcut(&mut list, "https://a.test/", "twice"));
    assert!(!add_shortcut(&mut list, "file:///c:/x", "no"));
    let b = Bookmarks::from_shortcuts(&list);
    assert_eq!(
        b.bar_pages(),
        [("https://a.test/".into(), "A".into()), ("https://b.test/".into(), "B C".into())]
    );
    assert!(b.other.children.is_empty());
    assert_eq!(Bookmarks::parse(&b.serialize()), b);
    assert_eq!(Bookmarks::from_shortcuts(&[]), Bookmarks::default());
    // A list made by hand goes through the same checks.
    let hand = [
        Shortcut { url: "javascript:alert(1)".into(), title: "no".into() },
        Shortcut { url: "https://hand.test/".into(), title: "Hand".into() },
    ];
    assert_eq!(Bookmarks::from_shortcuts(&hand).bar_pages(), [("https://hand.test/".into(), "Hand".into())]);
    // The old file is read by the old function and lands in the bar in its order.
    let shortcuts = browser_core::settings::parse_shortcuts("https://old.test/\tOld\nfile:///x\tbad\n");
    let b = Bookmarks::from_shortcuts(&shortcuts);
    assert_eq!(b.bar_pages(), [("https://old.test/".into(), "Old".into())]);
    assert_eq!(MAX_SHORTCUTS, 8);
}

#[test]
fn html_round_trips() {
    let b = sample();
    let html = b.to_html();
    assert!(html.starts_with("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n"));
    assert!(html.contains("<TITLE>Bookmarks</TITLE>") && html.contains("<H1>Bookmarks</H1>"));
    assert_eq!(html.matches("PERSONAL_TOOLBAR_FOLDER=\"true\"").count(), 1);
    assert!(html.contains("<DT><H3 PERSONAL_TOOLBAR_FOLDER=\"true\">Bookmarks bar</H3>\n    <DL><p>\n"));
    assert!(html.contains("<DT><H3>Other bookmarks</H3>"));
    assert!(html.contains("<A HREF=\"https://a.test/\" ADD_DATE=\"1\">Alpha &amp; &lt;Beta&gt;</A>"));
    assert!(html.ends_with("</DL><p>\n"));
    let (back, rejected) = Bookmarks::from_html(&html);
    assert_eq!((back, rejected), (b, 0));

    // Characters that need entities, an address with them, and a name without a title.
    let mut b = Bookmarks::default();
    let (bar, other) = (Id::root(Root::Bar), Id::root(Root::Other));
    b.add_page(&bar, "https://a.test/?x=\"1\"&y=2", "\"Quoted\" & <tag> 'apos' é 日本語", 7).unwrap();
    let f = b.add_folder(&bar, "Fol&der <1> \"q\"").unwrap();
    b.add_page(&f, "https://c.test/", "", 0).unwrap();
    b.add_page(&other, "https://o.test/", "O", 0).unwrap();
    let html = b.to_html();
    assert!(html.contains("<A HREF=\"https://a.test/?x=&quot;1&quot;&amp;y=2\" ADD_DATE=\"7\">&quot;Quoted&quot; &amp; &lt;tag&gt; 'apos' é 日本語</A>"));
    assert!(html.contains("<DT><H3>Fol&amp;der &lt;1&gt; &quot;q&quot;</H3>"));
    assert_eq!(Bookmarks::from_html(&html), (b, 0));
    // An empty tree gives a file that reads back as one.
    assert_eq!(Bookmarks::from_html(&Bookmarks::default().to_html()), (Bookmarks::default(), 0));
}

#[test]
fn reads_what_chrome_exports() {
    let html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<!-- This is an automatically generated file.
     It will be read and overwritten.
     DO NOT EDIT! -->
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1700000000" LAST_MODIFIED="1700000001" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks bar</H3>
    <DL><p>
        <DT><A HREF="https://mail.test/?a=1&amp;b=2" ADD_DATE="1700000002" ICON="data:image/png;base64,iVBORw0KGgo=">Mail &amp; Co</A>
        <DT><H3 ADD_DATE="1700000003" LAST_MODIFIED="1700000004">News</H3>
        <DL><p>
            <DT><A HREF="https://news.test/" ADD_DATE="1700000005" ICON_URI="https://news.test/favicon.ico" ID="rdf:#$FphPh1">News &lt;daily&gt;</A>
        </DL><p>
    </DL><p>
    <DT><H3 ADD_DATE="1700000006" LAST_MODIFIED="1700000007">Other bookmarks</H3>
    <DL><p>
        <DT><A HREF="https://other.test/" ADD_DATE="1700000008">Other</A>
    </DL><p>
    <DT><H3 ADD_DATE="1700000009" LAST_MODIFIED="1700000010">Mobile bookmarks</H3>
    <DL><p>
        <DT><A HREF="https://m.test/">Mobile</A>
    </DL><p>
</DL><p>
"#;
    let (b, rejected) = Bookmarks::from_html(html);
    assert_eq!(rejected, 0);
    assert_eq!(
        b.bar.children,
        [
            page("https://mail.test/?a=1&b=2", "Mail & Co", 1700000002),
            folder("News", vec![page("https://news.test/", "News <daily>", 1700000005)]),
        ]
    );
    assert_eq!(
        b.other.children,
        [
            page("https://other.test/", "Other", 1700000008),
            folder("Mobile bookmarks", vec![page("https://m.test/", "Mobile", 0)]),
        ]
    );
    assert_eq!(
        b.bar_pages(),
        [
            ("https://mail.test/?a=1&b=2".into(), "Mail & Co".into()),
            ("https://news.test/".into(), "News <daily>".into())
        ]
    );
}

#[test]
fn reads_what_firefox_exports() {
    // Other case of tags, single quotes, links outside any folder, a toolbar folder known
    // by its name alone, numeric entities and a date counted in milliseconds.
    let html = r#"<DOCTYPE NETSCAPE-Bookmark-file-1>
<!-- This is an automatically generated file.
     It will be read and overwritten.
     DO NOT EDIT! -->
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks Menu</TITLE>
<H1>Bookmarks Menu</H1>

<DL><p>
       <DT><H3 ADD_DATE='1700000100' LAST_MODIFIED="1700000101" ID="rdf:#$FphPh1">Bookmarks Toolbar</H3>
       <DL><p>
           <dt><a href=https://www.test.org/en-US/central/ add_date=1700000102000 last_modified="1700000103" icon_uri="https://www.test.org/favicon.ico">Get Started</a>
           <DT><A HREF="https://quotes.test/?q=&quot;a&quot;&apos;" ADD_DATE="1">It&#39;s &#x41;&#108;right &amp; &#x1F600;</A>
       </DL><p>
       <DT><H3 UNFILED="true" ID="rdf:#$HphPh3">Other Bookmarks</H3>
       <DL><p>
       </DL><p>
       <DT><A HREF="https://menu.test/" ADD_DATE="4">From the menu</A>
       <DT><H3 ADD_DATE="5">Tags</H3>
       <DL><p>
           <DT><A HREF="https://tag.test/">Tagged</A>
       </DL><p>
</DL><p>"#;
    let (b, rejected) = Bookmarks::from_html(html);
    assert_eq!(rejected, 0);
    assert_eq!(
        b.bar.children,
        [
            page("https://www.test.org/en-US/central/", "Get Started", 1700000102),
            page("https://quotes.test/?q=\"a\"'", "It's Alright & 😀", 1),
        ]
    );
    // Links at the top level and folders that are neither the toolbar nor the other root
    // are filed under "Other bookmarks".
    assert_eq!(
        b.other.children,
        [
            page("https://menu.test/", "From the menu", 4),
            folder("Tags", vec![page("https://tag.test/", "Tagged", 0)]),
        ]
    );
}

#[test]
fn hostile_files_are_harmless() {
    let empty = Bookmarks::default();
    for text in [
        "",
        "junk",
        "<html><body><p>a < b</p></body></html>",
        "<!--",
        "<a href=\"",
        "<DL>",
        "</DL></DL></DL>",
        "<DL><p>",
    ] {
        assert_eq!(Bookmarks::from_html(text), (empty.clone(), 0), "{text:?}");
    }
    // Only web links are bookmarks.
    let bad = r#"<DL><p>
    <DT><A HREF="javascript:alert(1)">Bad</A>
    <DT><A HREF="file:///c:/secret">File</A>
    <DT><A HREF="data:text/html,x">Data</A>
    <DT><A NAME="anchor">No address</A>
    <DT><A HREF="https://good.test/">Good</A>
    <DT><A HREF="javascript:alert(1)">Bad again</A>
</DL><p>"#;
    let (b, rejected) = Bookmarks::from_html(bad);
    assert_eq!((b.other.children.clone(), rejected), (vec![page("https://good.test/", "Good", 0)], 4));
    assert!(b.bar.children.is_empty());

    // Far more links than there is room for.
    let many: String = (0..3000).map(|i| format!("<DT><A HREF=\"https://{i}.test/\">T{i}</A>\n")).collect();
    let (b, rejected) = Bookmarks::from_html(&many);
    assert_eq!((b.len(), rejected), (MAX_ITEMS, 1000));
    assert!(matches!(b.other.children.last(), Some(Node::Page(p)) if p.url == "https://1999.test/"));

    // Folder nested far deeper than allowed: the folders that fit are kept, and the page
    // with the deepest of them.
    let mut deep = String::from("<DL><p>");
    for level in 0..12 {
        deep.push_str(&format!("<DT><H3>Level {level}</H3><DL><p>"));
    }
    deep.push_str("<DT><A HREF=\"https://leaf.test/\">Leaf</A>");
    for _ in 0..12 {
        deep.push_str("</DL><p>");
    }
    let (b, rejected) = Bookmarks::from_html(&deep);
    assert_eq!((rejected, b.len()), (0, MAX_DEPTH + 1));
    let mut here = Id::root(Root::Other);
    for level in 0..MAX_DEPTH {
        here = here.child(0);
        assert_eq!(b.folder(&here).unwrap().title, format!("Level {level}"));
    }
    assert!(matches!(b.node(&here.child(0)), Some(Node::Page(p)) if p.url == "https://leaf.test/"));

    // List tags that are never closed, in numbers: nothing is kept waiting for them.
    let unclosed = "<DL><p>".repeat(200_000);
    let before = std::time::Instant::now();
    assert_eq!(Bookmarks::from_html(&unclosed), (Bookmarks::default(), 0));
    assert!(before.elapsed().as_secs() < 5);
    // A comment that never ends swallows everything after it.
    assert_eq!(
        Bookmarks::from_html("<DL><p><!-- <DT><A HREF=\"https://x.test/\">X</A>"),
        (Bookmarks::default(), 0)
    );
    // An `>` inside quotes does not end the tag, and a tag that never ends is not read.
    let (b, _) = Bookmarks::from_html("<DL><p><DT><A HREF=\"https://x.test/\" TITLE=\"x>y\">X</A>");
    assert_eq!(b.other.children, [page("https://x.test/", "X", 0)]);
    assert_eq!(
        Bookmarks::from_html("<DL><p><DT><A HREF=\"https://x.test/\" TITLE=\"x>y"),
        (Bookmarks::default(), 0)
    );
    let (b, _) = Bookmarks::from_html("<DL><p><DT><A HREF=\"https://x.test/?a&gt;b\" TITLE=\"x>y\">X</A>");
    assert_eq!(b.other.children, [page("https://x.test/?a>b", "X", 0)]);
}

#[test]
fn entities_are_decoded_or_left_alone() {
    let html = "<DL><p><DT><A HREF=\"https://x.test/?a=1&amp;b=2\">&amp; &lt; &gt; &quot; &apos; &#65; &#x42; &#x1F600; &nope; & &# &amp;nothing</A></DL><p>";
    let (b, rejected) = Bookmarks::from_html(html);
    assert_eq!(rejected, 0);
    assert_eq!(
        b.other.children,
        [page("https://x.test/?a=1&b=2", "& < > \" ' A B 😀 &nope; & &# &nothing", 0)]
    );
    // A number that is no character gives the replacement character, not an error.
    let (b, _) =
        Bookmarks::from_html("<DL><p><DT><A HREF=\"https://x.test/\">&#xZZ; &#x110000; &#99999999999;</A>");
    assert_eq!(b.other.children, [page("https://x.test/", "\u{FFFD} \u{FFFD} \u{FFFD}", 0)]);
}

#[test]
fn importing_merges_without_replacing_anything() {
    let mut b = sample();
    let other = Id::root(Root::Other);
    let before = b.clone();
    let items = vec![
        page("https://other.test/", "Already there, kept", 99),
        page("https://new.test/", "New", 8),
        folder("OTHER", vec![page("https://in.test/", "In", 9)]),
        folder(
            "News",
            vec![
                page("https://news.test/", "Another news", 0),
                folder("Deep", vec![page("https://x.test/", "X", 0)]),
            ],
        ),
    ];
    assert_eq!(b.merge(&other, &items), 4);
    // The page that was there is untouched, the folder with the same name is used, and
    // the tree grew by one page, one folder and three pages inside it.
    assert_eq!(b.other.children[0], before.other.children[0]);
    assert_eq!(
        b.other.children[1..],
        [
            page("https://new.test/", "New", 8),
            folder("OTHER", vec![page("https://in.test/", "In", 9)]),
            folder(
                "News",
                vec![
                    page("https://news.test/", "Another news", 0),
                    folder("Deep", vec![page("https://x.test/", "X", 0)])
                ]
            ),
        ]
    );
    assert_eq!(b.bar, before.bar);
    // The same file again adds nothing.
    let again = b.clone();
    assert_eq!(b.merge(&other, &items), 0);
    assert_eq!(b, again);
    // Merging into nowhere adds nothing either.
    assert_eq!(b.merge(&Id::root(Root::Other).child(99), &items), 0);
}
