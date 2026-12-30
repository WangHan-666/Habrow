//! Download safety: which files the browser may open itself, how their names are shown
//! and which names Habrow may give a file it creates. Pure rules, so they are tested
//! without Windows.

/// What can happen when the user opens a downloaded file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Safety {
    Safe,
    /// Harmless itself, but it can carry programs that run once it is unpacked, or it runs
    /// script when opened outside the browser.
    Caution,
    /// Windows runs code when it is opened. The browser never opens it itself.
    Dangerous,
}

/// Extensions of files Windows runs or installs when they are opened. Some need a program
/// such as Python installed, which is no reason to open them unasked. Disk images count
/// as well: mounting one is how what is on it gets run.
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

/// What cannot run anything itself but often carries programs that do, or runs script when
/// opened outside the browser.
const CAUTION: [&str; 14] =
    ["7z", "bz2", "docm", "gz", "htm", "html", "pptm", "rar", "svg", "tar", "xhtml", "xlsm", "xz", "zip"];

/// Longest name Habrow gives a file, in characters.
const MAX_NAME: usize = 120;

/// Names Windows gives to devices, with or without an extension.
const DEVICES: [&str; 22] = [
    "AUX", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "CON", "LPT1", "LPT2",
    "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "NUL", "PRN",
];

/// The file's name: everything after the last separator, as it is written. Trailing dots
/// and spaces are left alone here; [`classify`] is what ignores them.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// What opening `name_or_path` can do. Only the file's name counts: a folder named
/// `tools.exe` says nothing about the file inside it.
pub fn classify(name_or_path: &str) -> Safety {
    // Windows ignores trailing dots and spaces when it opens a file.
    let name = file_name(name_or_path).trim_end_matches(['.', ' ']);
    if name.contains(hides_extension) {
        return Safety::Dangerous;
    }
    let extension = name.rsplit_once('.').map_or("", |(_, ext)| ext).to_ascii_lowercase();
    // ASCII only: no other letter is part of a program's extension, so a look-alike such
    // as `EXЕ` with a Cyrillic Е is not one, in Windows either.
    if DANGEROUS.contains(&extension.as_str()) {
        Safety::Dangerous
    } else if CAUTION.contains(&extension.as_str()) {
        Safety::Caution
    } else {
        Safety::Safe
    }
}

/// The name as lists and dialogs show it: nothing in it can stand for a column break,
/// stay invisible or reorder the text, so the extension the user reads is the one
/// Windows would open.
pub fn display_name(name: &str) -> String {
    name.chars()
        .filter_map(|c| match c {
            '\t' => None,
            // Marks the trick instead of letting it hide the extension.
            c if hides_extension(c) => Some('\u{FFFD}'),
            // These only order text: without them it reads in its true order.
            c if is_bidi(c) => None,
            c if c.is_control() => Some(' '),
            c => Some(c),
        })
        .collect()
}

/// A name Habrow itself may give a new file, such as an export: nothing Windows refuses
/// or reads as a device, the extension kept whole and the whole at most [`MAX_NAME`]
/// characters long.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || is_bidi(c) || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim_end_matches(['.', ' ']);
    let (stem, extension) = match cleaned.rsplit_once('.') {
        Some((stem, extension)) => (stem, format!(".{extension}")),
        None => (cleaned, String::new()),
    };
    let room = MAX_NAME.saturating_sub(extension.chars().count());
    let mut safe: String = stem.chars().take(room).collect();
    // An "extension" as long as a whole name is cut like the stem.
    safe.extend(extension.chars().take(MAX_NAME));
    // The cut may have landed just after a space.
    let mut safe = safe.trim_end_matches(['.', ' ']).to_string();
    if safe.is_empty() {
        return "file".into();
    }
    // `NUL.txt` and `CON` are devices to Windows, whatever the letter case.
    if is_device(safe.split('.').next().unwrap_or_default()) {
        safe.insert(0, '_');
    }
    safe
}

/// Whether `path` lies directly inside `folder`, whatever the letter case and the
/// separators, so `Downloads2` or a subfolder of `Downloads` does not pass.
pub fn in_folder(path: &str, folder: &str) -> bool {
    let name = file_name(path);
    if name.is_empty() {
        return false;
    }
    same_folder(&path[..path.len() - name.len()], folder)
}

/// Makes the text after it read from right to left, so `invoice<RLO>fdp.exe` looks like
/// `invoiceexe.pdf`: an override, or an isolate that can do the same with mixed text.
fn hides_extension(c: char) -> bool {
    matches!(c, '\u{202D}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// A character that only directs the order of bidirectional text.
fn is_bidi(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// `stem` is one of [`DEVICES`]: Windows would open the device, not a file.
fn is_device(stem: &str) -> bool {
    // Windows also reads COM¹, COM² and COM³ as ports.
    let plain: String = stem
        .trim_end_matches(' ')
        .chars()
        .map(|c| match c {
            '¹' => '1',
            '²' => '2',
            '³' => '3',
            c => c,
        })
        .collect();
    DEVICES.iter().any(|device| plain.eq_ignore_ascii_case(device))
}

/// Compares two folder paths as Windows does: letter case and separators do not matter.
fn same_folder(a: &str, b: &str) -> bool {
    let key = |folder: &str| folder.trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    let (a, b) = (key(a), key(b));
    !a.is_empty() && a == b
}
