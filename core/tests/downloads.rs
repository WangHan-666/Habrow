use browser_core::browsing::is_risky;
use browser_core::downloads::{Safety, classify, display_name, file_name, in_folder, safe_name};

/// Every extension that makes a file Dangerous, repeated here so that a change to the
/// list is a change to this test.
const DANGEROUS: [&str; 88] = [
    "appinstaller",
    "application",
    "appref-ms",
    "appx",
    "appxbundle",
    "accde",
    "bat",
    "chm",
    "cmd",
    "com",
    "cpl",
    "diagcab",
    "deskthemepack",
    "diagpkg",
    "exe",
    "gadget",
    "hta",
    "img",
    "inf",
    "ins",
    "iso",
    "jar",
    "js",
    "jse",
    "jnlp",
    "kext",
    "lnk",
    "mde",
    "msc",
    "msstyles",
    "msi",
    "msix",
    "msixbundle",
    "msu",
    "msh",
    "msh1",
    "msh10",
    "msh11",
    "msh12",
    "msh13",
    "msh1xml",
    "msh2",
    "msh2xml",
    "msh3xml",
    "msh4xml",
    "msh5xml",
    "msh6xml",
    "mshxml",
    "msp",
    "mst",
    "pif",
    "ps1",
    "ps2",
    "ps2xml",
    "psc1",
    "ppam",
    "psc2",
    "py",
    "pyc",
    "pyo",
    "pyw",
    "pyz",
    "pyzw",
    "reg",
    "scf",
    "scr",
    "sct",
    "settingcontent-ms",
    "shb",
    "shs",
    "url",
    "vb",
    "themepack",
    "vbe",
    "vbs",
    "vhd",
    "vhdx",
    "vsmacros",
    "webpnp",
    "website",
    "wll",
    "ws",
    "wsc",
    "wsf",
    "wsh",
    "xlam",
    "xll",
    "xbap",
];

const CAUTION: [&str; 14] =
    ["7z", "bz2", "docm", "gz", "htm", "html", "pptm", "rar", "svg", "tar", "xhtml", "xlsm", "xz", "zip"];

#[test]
fn programs_are_dangerous_however_they_are_written() {
    for ext in DANGEROUS {
        for name in [format!("setup.{ext}"), format!("setup.{}", ext.to_uppercase())] {
            assert_eq!(classify(&name), Safety::Dangerous, "{name}");
            assert!(is_risky(&name), "{name}");
        }
        // A double extension does not make the last one go away.
        assert_eq!(classify(&format!("invoice.pdf.{ext}")), Safety::Dangerous, "{ext}");
    }
    for name in ["setup.exe.", "setup.exe ", "setup.EXE. ", "setup.exe. . ", ".exe"] {
        assert_eq!(classify(name), Safety::Dangerous, "{name}");
        assert!(is_risky(name), "{name}");
    }
}

#[test]
fn carriers_are_a_caution_and_the_rest_is_safe() {
    for ext in CAUTION {
        for name in
            [format!("photos.{ext}"), format!("photos.{}", ext.to_uppercase()), format!("photos.{ext}. ")]
        {
            assert_eq!(classify(&name), Safety::Caution, "{name}");
            // Caution is still a file Habrow may open, after asking.
            assert!(!is_risky(&name), "{name}");
        }
    }
    let safe = [
        "report.pdf",
        "photo.JPG",
        "notes.txt",
        "book.epub",
        "song.mp3",
        "video.mp4",
        "image.png",
        "日本語.pdf",
        "résumé.docx",
        "data.csv",
        "README",
        ".gitignore",
        "exe",
    ];
    for name in safe {
        assert_eq!(classify(name), Safety::Safe, "{name}");
        assert!(!is_risky(name), "{name}");
    }
}

#[test]
fn only_the_name_counts_and_windows_ignores_what_follows_it() {
    let dangerous = [r"C:\x\setup.exe", "C:/x/setup.exe", r"C:\x.exe\photo.exe", r"\\sv\share\setup.exe."];
    for name in dangerous {
        assert_eq!(classify(name), Safety::Dangerous, "{name}");
        assert!(is_risky(name), "{name}");
    }
    let safe = [r"C:\x.exe\photo.jpg", r"C:\x.exe\photo", "exe", r"C:\Downloads\", "", " ", "setup.exe.pdf "];
    for name in safe {
        assert_eq!(classify(name), Safety::Safe, "{name:?}");
        assert!(!is_risky(name), "{name:?}");
    }
    assert_eq!(classify(r"C:\Downloads\photos.ZIP "), Safety::Caution);
}

#[test]
fn hidden_extensions_are_dangerous() {
    let tricks = [
        "invoice\u{202E}fdp.exe",
        "invoice\u{202D}fdp.exe",
        "invoice\u{202E}pdf",
        "\u{2066}invoice.pdf",
        "in\u{2067}voice.pdf",
        "in\u{2068}voice.pdf",
        "invoice\u{2069}.pdf",
        r"C:\Downloads\invoice\u{202E}fdp.exe",
    ];
    for name in tricks {
        assert_eq!(classify(name), Safety::Dangerous, "{name:?}");
        assert!(is_risky(name), "{name:?}");
    }
    // Letters that only look like the extension's are not ones Windows runs.
    for name in ["a.EX\u{0415}", "a.ＥＸＥ", "a.ex\u{00A0}e"] {
        assert_eq!(classify(name), Safety::Safe, "{name:?}");
    }
    // Only a dot or a space at the end is ignored, not a no-break space.
    assert_eq!(classify("a.exe\u{00A0}"), Safety::Safe);
}

#[test]
fn shown_names_cannot_break_columns_or_reorder() {
    assert_eq!(display_name("a\tb"), "ab");
    assert_eq!(display_name("a\nb\rc\u{0}d"), "a b c d");
    assert_eq!(display_name("a\u{200F}b\u{202B}c\u{202C}d\u{061C}"), "abcd");
    assert_eq!(display_name("invoice\u{202E}fdp.exe"), "invoice\u{FFFD}fdp.exe");
    assert_eq!(display_name("invoice\u{2066}fdp.exe\u{2069}"), "invoice\u{FFFD}fdp.exe\u{FFFD}");
    assert_eq!(display_name("日本語.pdf"), "日本語.pdf");
    assert_eq!(display_name(""), "");
}

#[test]
fn file_name_is_the_raw_last_part() {
    assert_eq!(file_name(r"C:\Downloads\setup.exe. "), "setup.exe. ");
    assert_eq!(file_name("C:/Downloads/a.pdf"), "a.pdf");
    assert_eq!(file_name("a.pdf"), "a.pdf");
    assert_eq!(file_name(r"C:\Downloads\"), "");
    assert_eq!(file_name(""), "");
}

#[test]
fn safe_names_keep_their_extension_and_offend_nobody() {
    assert_eq!(safe_name("report.pdf"), "report.pdf");
    assert_eq!(safe_name("日本語.pdf"), "日本語.pdf");
    assert_eq!(safe_name(r#"a<b>c:d"e/f\g|h?i*j.pdf"#), "a_b_c_d_e_f_g_h_i_j.pdf");
    assert_eq!(safe_name("a\tb\nc.pdf"), "a_b_c.pdf");
    assert_eq!(safe_name("a\u{200F}b\u{202E}c.pdf"), "a_b_c.pdf");
    assert_eq!(safe_name("report.pdf... "), "report.pdf");
    assert_eq!(safe_name("report..pdf.."), "report..pdf");
    assert_eq!(safe_name(".pdf"), ".pdf");
    assert_eq!(safe_name("... "), "file");
    assert_eq!(safe_name(""), "file");
    assert_eq!(safe_name("<>"), "__");
}

#[test]
fn device_names_are_avoided() {
    for name in
        ["CON", "nul.txt", "Aux.log", "com1.csv", "LPT9.png", "prn.", "NUL ", "con.x.y", "com¹.txt", "lpt²"]
    {
        assert!(safe_name(name).starts_with('_'), "{name}: {}", safe_name(name));
    }
    assert_eq!(safe_name("nul.txt"), "_nul.txt");
    for name in ["console.txt", "nulture.txt", "com10.txt", "com.txt", "con-st.pdf"] {
        assert_eq!(safe_name(name), name);
    }
}

#[test]
fn long_names_are_cut_not_their_extension() {
    let long = format!("{}.pdf", "a".repeat(200));
    let safe = safe_name(&long);
    assert_eq!(safe.chars().count(), 120);
    assert!(safe.ends_with(".pdf"), "{safe}");

    let wide = format!("{}.pdf", "日".repeat(200));
    let safe = safe_name(&wide);
    assert_eq!(safe.chars().count(), 120);
    assert!(safe.ends_with(".pdf"));

    assert_eq!(safe_name(&"日".repeat(150)), "日".repeat(120));
    // An "extension" as long as a whole name is cut too.
    assert_eq!(safe_name(&format!("a.{}", "b".repeat(200))).chars().count(), 120);
    // The cut may land just after a space or a dot.
    assert_eq!(safe_name(&format!("{} x", "a".repeat(119))), "a".repeat(119));
    assert_eq!(safe_name(&format!("{}.x", "a".repeat(119))), format!("{}.x", "a".repeat(118)));
}

#[test]
fn only_the_downloads_folder_itself_counts() {
    let folder = r"C:\Users\Me\Downloads";
    for path in
        [r"C:\Users\Me\Downloads\a.pdf", r"c:\users\me\downloads\A.PDF", "C:/Users/Me/Downloads/a.pdf"]
    {
        assert!(in_folder(path, folder), "{path}");
        assert!(in_folder(path, r"C:\Users\Me\Downloads\"), "{path}");
        assert!(in_folder(path, "c:/users/me/downloads/"), "{path}");
    }
    for path in [
        r"C:\Users\Me\Downloads2\a.pdf",
        r"C:\Users\Me\Downloads\sub\a.pdf",
        r"C:\Users\Me\a.pdf",
        r"C:\Users\Me\Downloads",
        r"C:\Users\Me\Downloads\",
        "a.pdf",
        "",
    ] {
        assert!(!in_folder(path, folder), "{path:?}");
    }
    assert!(!in_folder("a.pdf", ""));
}
