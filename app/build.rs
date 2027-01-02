// Embeds the Common Controls v6 manifest so controls use the modern Windows style, and the
// program's icon.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=habrow.ico");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
        let icon = fs::read("habrow.ico").expect("app/habrow.ico");
        let file = Path::new(&env::var("OUT_DIR").expect("OUT_DIR")).join("icon.res");
        fs::write(&file, resources(&icon)).expect("icon.res");
        // The linker takes a compiled resource file as it is.
        println!("cargo:rustc-link-arg-bins={}", file.display());
    }
}

/// A `.res` file holding the pictures of an `.ico` and the group, numbered 1, that lists
/// them. Written here so that no resource compiler is needed.
fn resources(ico: &[u8]) -> Vec<u8> {
    const ICON: u16 = 3;
    const GROUP: u16 = 14;
    let word = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]);
    let long = |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
    let mut out = Vec::new();
    // Every .res file starts with an empty resource.
    entry(&mut out, 0, 0, &[]);
    let count = word(4);
    let mut group = [0u16, 1, count].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
    for i in 0..count {
        let at = 6 + 16 * usize::from(i);
        let (size, offset) = (long(at + 8), long(at + 12));
        entry(&mut out, ICON, i + 1, &ico[offset..offset + size]);
        // As in the file, except that the offset gives way to the picture's number.
        group.extend_from_slice(&ico[at..at + 12]);
        group.extend_from_slice(&(i + 1).to_le_bytes());
    }
    entry(&mut out, GROUP, 1, &group);
    out
}

fn entry(out: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    let flags: u16 = if kind == 0 { 0 } else { 0x1030 };
    let language: u16 = if kind == 0 { 0 } else { 0x0409 };
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for number in [0xFFFF, kind, 0xFFFF, name] {
        out.extend(u16::to_le_bytes(number));
    }
    out.extend(0u32.to_le_bytes());
    out.extend(flags.to_le_bytes());
    out.extend(language.to_le_bytes());
    out.extend([0; 8]);
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}
