//! Colours, fonts and drawing. Paint state is kept apart from the browser state
//! because Windows can ask for a repaint in the middle of a state change.

use std::{cell::RefCell, collections::HashMap};

use browser_core::settings::Theme;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*, GdiPlus::*},
        System::{Com::IStream, Registry::*},
        UI::{Controls::*, Input::KeyboardAndMouse::GetFocus, WindowsAndMessaging::*},
    },
    core::{GUID, HSTRING, w},
};

/// Segoe MDL2 Assets code points, present on Windows 10 and 11.
pub mod glyph {
    pub const HISTORY: &str = "\u{E81C}";
    pub const LAUNCH: &str = "\u{E8A7}";
    pub const FOLDER_OPEN: &str = "\u{E838}";
    pub const APPEARANCE: &str = "\u{E790}";
    pub const SPEED: &str = "\u{EC4A}";
    pub const GLOBE: &str = "\u{E774}";
    pub const INFO: &str = "\u{E946}";
    pub const HOME: &str = "\u{E80F}";
    pub const FIT: &str = "\u{E9A6}";
    pub const PRIVATE: &str = "\u{E727}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const CUT: &str = "\u{E8C6}";
    pub const PASTE: &str = "\u{E77F}";
    pub const DELETE: &str = "\u{E74D}";
    pub const SELECT_ALL: &str = "\u{E8B3}";
    pub const PIN: &str = "\u{E718}";
    pub const STAR: &str = "\u{E734}";
    pub const COPY: &str = "\u{E8C8}";
    pub const VOLUME: &str = "\u{E767}";
    pub const MUTE: &str = "\u{E74F}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const ZOOM_IN: &str = "\u{E8A3}";
    pub const ZOOM_OUT: &str = "\u{E71F}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const OPEN: &str = "\u{E8A5}";
    pub const PAUSE: &str = "\u{E769}";
    pub const BACK: &str = "\u{E72B}";
    pub const FORWARD: &str = "\u{E72A}";
    pub const RELOAD: &str = "\u{E72C}";
    pub const STOP: &str = "\u{E711}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const ADD: &str = "\u{E710}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const MAXIMIZE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const LOCK: &str = "\u{E72E}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const SEARCH: &str = "\u{E721}";
}

/// Colours are 0xRRGGBB.
#[derive(Clone, Copy)]
pub struct Palette {
    pub strip: u32,
    pub bar: u32,
    pub field: u32,
    pub page: u32,
    /// Background of the settings page, and the cards on it.
    pub canvas: u32,
    pub card: u32,
    pub text: u32,
    pub muted: u32,
    pub faint: u32,
    pub hover: u32,
    pub pressed: u32,
    pub accent: u32,
    /// Soft accent behind the selected section.
    pub tint: u32,
}

const LIGHT: Palette = Palette {
    strip: 0xDEE1E6,
    bar: 0xFFFFFF,
    field: 0xF1F3F4,
    page: 0xFFFFFF,
    canvas: 0xF8F9FA,
    card: 0xFFFFFF,
    text: 0x202124,
    muted: 0x5F6368,
    faint: 0xBDC1C6,
    hover: 0xE8EAED,
    pressed: 0xCDD0D5,
    accent: 0x1A73E8,
    tint: 0xD3E3FD,
};

const DARK: Palette = Palette {
    strip: 0x202124,
    bar: 0x35363A,
    field: 0x202124,
    page: 0x2B2C2F,
    canvas: 0x202124,
    card: 0x2D2E31,
    text: 0xE8EAED,
    muted: 0x9AA0A6,
    faint: 0x5F6368,
    hover: 0x48494D,
    pressed: 0x5A5B60,
    accent: 0x8AB4F8,
    tint: 0x394457,
};

#[derive(Clone, Copy, Default)]
pub struct Fonts {
    pub ui: HFONT,
    pub field: HFONT,
    pub icon: HFONT,
    pub small_icon: HFONT,
    pub heading: HFONT,
    pub badge: HFONT,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    /// Round icon button on the toolbar.
    Tool,
    /// Icon button on the tab strip.
    Strip,
    Caption,
    CaptionClose,
    Tab {
        active: bool,
        pinned: bool,
        sound: Sound,
        /// Shows the native settings page, so it has no site icon.
        settings: bool,
        /// A line after a pinned tab, between it and an inactive neighbour.
        divider: bool,
    },
    /// An address bar suggestion. The text is `title<TAB>url`.
    Suggestion {
        selected: bool,
    },
    /// A downloaded file in the drop-down menu.
    FileItem {
        icon: isize,
        percent: Option<u8>,
    },
    MenuItem {
        icon: &'static str,
        hint: &'static str,
    },
    /// The zoom level in the address bar.
    Chip,
    /// The toolbar button, with the percentage of the running download.
    Download(Option<u8>),
    TabClose {
        active: bool,
        divider: bool,
    },
    Shield,
    /// The three dot button.
    Menu,
    /// A shortcut on the new tab page.
    Tile,
    /// The "+" tile of the new tab page.
    AddTile,
    /// A button of a dialog; the one Enter presses is filled.
    DialogButton {
        primary: bool,
    },
    /// A section in the settings sidebar.
    Nav {
        selected: bool,
        icon: &'static str,
    },
    /// A line of a settings card.
    Row {
        kind: Row,
        first: bool,
        last: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Sound {
    #[default]
    Silent,
    Playing,
    Muted,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Row {
    Switch(bool),
    Choice(bool),
    Link,
    /// A downloaded file, with how far it is while under way.
    File(isize, Option<u8>),
    /// Text only. A tab splits it into two columns.
    Info,
}

#[derive(Clone)]
pub struct Look {
    pub role: Role,
    pub text: String,
}

/// What the window itself paints, behind the controls.
#[derive(Clone, Default, PartialEq)]
pub struct Scene {
    pub strip_height: i32,
    pub bar_height: i32,
    pub pill: RECT,
    /// The "Private" badge; empty in a normal window.
    pub private: RECT,
    /// Glyph and label at the start of the address bar.
    pub security: (&'static str, &'static str),
    pub new_tab: bool,
    /// The search box filters the history list.
    pub filter: bool,
    pub search_pill: RECT,
    /// The two text boxes, to draw a ring around the one being typed in.
    pub address: isize,
    pub search: isize,
    /// Where a private window says what it does not keep.
    pub note: RECT,
    /// Heading of the settings section, empty on other pages.
    pub section: &'static str,
    pub sidebar_title: RECT,
    pub section_title: RECT,
}

pub struct Paint {
    pub palette: Palette,
    pub fonts: Fonts,
    pub dpi: i32,
    pub looks: HashMap<isize, Look>,
    /// The two buttons of the tab under the mouse.
    pub hover: [isize; 2],
    /// Site icons by tab button. Each bitmap is owned by this map.
    icons: HashMap<isize, *mut GpBitmap>,
    pub scene: Scene,
    field_brush: HBRUSH,
}

thread_local! {
    pub static PAINT: RefCell<Paint> = RefCell::new(Paint {
        palette: LIGHT,
        fonts: Fonts::default(),
        dpi: 96,
        looks: HashMap::new(),
        hover: [0; 2],
        icons: HashMap::new(),
        scene: Scene::default(),
        field_brush: HBRUSH::default(),
    });
}

pub fn start() {
    let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
    let mut token = 0;
    // Without GDI+ only the rounded shapes are missing. It lives as long as the process.
    let _ = unsafe { GdiplusStartup(&mut token, &input, std::ptr::null_mut()) };
}

/// Replaces the site icon of a tab button. `None` or unreadable data removes it.
pub fn set_icon(button: HWND, stream: Option<IStream>) {
    let mut bitmap = std::ptr::null_mut();
    if let Some(stream) = stream
        && unsafe { GdipCreateBitmapFromStream(&stream, &mut bitmap) } != Ok
    {
        bitmap = std::ptr::null_mut();
    }
    PAINT.with_borrow_mut(|p| {
        let key = button.0 as isize;
        let old = if bitmap.is_null() { p.icons.remove(&key) } else { p.icons.insert(key, bitmap) };
        if let Some(old) = old {
            let _ = unsafe { GdipDisposeImage(old.cast()) };
        }
    });
    let _ = unsafe { InvalidateRect(Some(button), None, false) };
}

/// Writes the site icon a button shows to `path`, as a PNG. A button without one writes
/// nothing.
pub fn save_icon(button: HWND, path: &std::path::Path) {
    // The GDI+ encoder for PNG.
    const PNG: GUID = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
    PAINT.with_borrow(|p| {
        let Some(&bitmap) = p.icons.get(&(button.0 as isize)) else { return };
        // SAFETY: a bitmap this map owns, and a name and an encoder that outlive the call.
        let _ = unsafe { GdipSaveImageToFile(bitmap.cast(), &HSTRING::from(path), &PNG, std::ptr::null()) };
    });
}

fn image(dc: HDC, bitmap: *mut GpBitmap, area: RECT) {
    unsafe {
        let mut graphics = std::ptr::null_mut();
        if GdipCreateFromHDC(dc, &mut graphics) != Ok {
            return;
        }
        let _ = GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let _ = GdipDrawImageRectI(graphics, bitmap.cast(), area.left, area.top, w, h);
        let _ = GdipDeleteGraphics(graphics);
    }
}

fn system_is_dark() -> bool {
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut light as *mut u32).cast()),
            Some(&mut size),
        )
    };
    result == ERROR_SUCCESS && light == 0
}

pub fn apply_theme(window: HWND, theme: Theme) {
    let dark = match theme {
        Theme::System => system_is_dark(),
        Theme::Light => false,
        Theme::Dark => true,
    };
    PAINT.with_borrow_mut(|p| {
        p.palette = if dark { DARK } else { LIGHT };
        unsafe {
            let _ = DeleteObject(p.field_brush.into());
            p.field_brush = CreateSolidBrush(color(p.palette.field));
        }
    });
    let value = windows::core::BOOL::from(dark);
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&value as *const windows::core::BOOL).cast(),
            size_of_val(&value) as u32,
        )
    };
}

fn font(height: i32, face: windows::core::PCWSTR) -> HFONT {
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            face,
        )
    }
}

pub fn set_dpi(dpi: i32) -> Fonts {
    let px = |v: i32| v * dpi / 96;
    let fonts = Fonts {
        ui: font(px(13), w!("Segoe UI")),
        field: font(px(15), w!("Segoe UI")),
        icon: font(px(15), w!("Segoe MDL2 Assets")),
        small_icon: font(px(10), w!("Segoe MDL2 Assets")),
        heading: font(px(20), w!("Segoe UI Semibold")),
        badge: font(px(10), w!("Segoe UI Semibold")),
    };
    PAINT.with_borrow_mut(|p| {
        let old = std::mem::replace(&mut p.fonts, fonts);
        p.dpi = dpi;
        for f in [old.ui, old.field, old.icon, old.small_icon, old.heading, old.badge] {
            let _ = unsafe { DeleteObject(f.into()) };
        }
    });
    fonts
}

fn color(rgb: u32) -> COLORREF {
    COLORREF((rgb >> 16) | (rgb & 0xFF00) | ((rgb & 0xFF) << 16))
}

fn fill(dc: HDC, area: RECT, rgb: u32) {
    unsafe {
        let brush = CreateSolidBrush(color(rgb));
        FillRect(dc, &area, brush);
        let _ = DeleteObject(brush.into());
    }
}

/// Antialiased rounded rectangle. `bottom` rounds the lower corners too.
fn round(dc: HDC, r: RECT, radius: i32, rgb: u32, bottom: bool) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let d = (radius * 2).min(w).min(h).max(1);
    unsafe {
        let mut graphics = std::ptr::null_mut();
        if GdipCreateFromHDC(dc, &mut graphics) != Ok {
            return;
        }
        let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        let mut path = std::ptr::null_mut();
        let mut brush = std::ptr::null_mut();
        let _ = GdipCreatePath(FillModeAlternate, &mut path);
        let _ = GdipCreateSolidFill(0xFF00_0000 | rgb, &mut brush);
        let _ = GdipAddPathArcI(path, r.left, r.top, d, d, 180.0, 90.0);
        let _ = GdipAddPathArcI(path, r.right - d, r.top, d, d, 270.0, 90.0);
        if bottom {
            let _ = GdipAddPathArcI(path, r.right - d, r.bottom - d, d, d, 0.0, 90.0);
            let _ = GdipAddPathArcI(path, r.left, r.bottom - d, d, d, 90.0, 90.0);
        } else {
            let _ = GdipAddPathArcI(path, r.right - 1, r.bottom - 1, 1, 1, 0.0, 90.0);
            let _ = GdipAddPathArcI(path, r.left, r.bottom - 1, 1, 1, 90.0, 90.0);
        }
        let _ = GdipFillPath(graphics, brush.cast(), path);
        let _ = GdipDeleteBrush(brush.cast());
        let _ = GdipDeletePath(path);
        let _ = GdipDeleteGraphics(graphics);
    }
}

/// The curve at the foot of the tab in front: a square beside its edge at `x`, on the
/// side `side` points to, in the toolbar's colour with a quarter circle of the strip cut out.
fn flare(dc: HDC, x: i32, bottom: i32, size: i32, side: i32, c: Palette) {
    let far = x + side * size;
    let square = RECT { left: x.min(far), top: bottom - size, right: x.max(far), bottom };
    fill(dc, square, c.bar);
    let circle = RECT { left: far - size, top: bottom - 2 * size, right: far + size, bottom };
    // SAFETY: the clip is set on a saved state of the context, which is restored at once.
    unsafe {
        let saved = SaveDC(dc);
        IntersectClipRect(dc, square.left, square.top, square.right, square.bottom);
        round(dc, circle, size, c.strip, true);
        let _ = RestoreDC(dc, saved);
    }
}

fn text(dc: HDC, value: &str, mut area: RECT, font: HFONT, rgb: u32, format: DRAW_TEXT_FORMAT) {
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    unsafe {
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, color(rgb));
        DrawTextW(dc, &mut wide, &mut area, format | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        SelectObject(dc, old);
    }
}

fn inset(r: RECT, by: i32) -> RECT {
    RECT { left: r.left + by, top: r.top + by, right: r.right - by, bottom: r.bottom - by }
}

/// Custom draw for one of our buttons. They stay real buttons, so keyboard
/// focus and screen readers keep working. Returns false to use the default.
pub fn draw_button(draw: &NMCUSTOMDRAW) -> bool {
    PAINT.with_borrow(|p| {
        let Some(look) = p.looks.get(&(draw.hdr.hwndFrom.0 as isize)) else { return false };
        let (dc, r, c) = (draw.hdc, draw.rc, p.palette);
        let px = |v: i32| v * p.dpi / 96;
        let state = draw.uItemState;
        let hot = state.0 & CDIS_HOT.0 != 0;
        let down = state.0 & CDIS_SELECTED.0 != 0;
        let disabled = state.0 & CDIS_DISABLED.0 != 0;
        let focused = state.0 & CDIS_FOCUS.0 != 0 && state.0 & CDIS_SHOWKEYBOARDCUES.0 != 0;
        let center = DT_CENTER;
        match look.role {
            Role::Tool | Role::Strip => {
                let back = if matches!(look.role, Role::Tool) { c.bar } else { c.strip };
                fill(dc, r, back);
                if (hot || down || focused) && !disabled {
                    round(dc, r, px(16), if down { c.pressed } else { c.hover }, true);
                }
                text(dc, &look.text, r, p.fonts.icon, if disabled { c.faint } else { c.muted }, center);
            }
            Role::Caption | Role::CaptionClose => {
                let close = matches!(look.role, Role::CaptionClose);
                let (back, ink) = match (hot || down || focused, close) {
                    (true, true) => (0xE81123, 0xFFFFFF),
                    (true, false) => (c.hover, c.text),
                    _ => (c.strip, c.text),
                };
                fill(dc, r, back);
                text(dc, &look.text, r, p.fonts.small_icon, ink, center);
            }
            Role::Tab { active, .. } | Role::TabClose { active, .. } => {
                fill(dc, r, c.strip);
                let key = draw.hdr.hwndFrom.0 as isize;
                let hovered = p.hover.contains(&key);
                // The title and close buttons are drawn as one tab. The one in front runs into
                // the toolbar below it; one under the mouse floats above it.
                let closing = matches!(look.role, Role::TabClose { .. });
                let pinned = matches!(look.role, Role::Tab { pinned: true, .. });
                let edge = px(if active { 8 } else { 4 });
                let mut shape = RECT {
                    left: if closing { r.left - px(12) } else { r.left + edge },
                    right: if closing || pinned { r.right - edge } else { r.right + px(12) },
                    ..r
                };
                if active {
                    round(dc, shape, px(10), c.bar, false);
                    let foot = px(8);
                    if !closing {
                        flare(dc, shape.left, r.bottom, foot, -1, c);
                    }
                    if closing || pinned {
                        flare(dc, shape.right, r.bottom, foot, 1, c);
                    }
                } else if hovered || focused {
                    shape.top += px(1);
                    shape.bottom -= px(5);
                    round(dc, shape, px(8), c.hover, true);
                }
                // What a tab holds sits a little above the middle, clear of the toolbar.
                let face = RECT { bottom: r.bottom - px(3), ..r };
                let line = || {
                    let x = r.right - 1;
                    fill(
                        dc,
                        RECT { left: x, top: r.top + px(9), right: r.right, bottom: r.bottom - px(12) },
                        c.faint,
                    );
                };
                match look.role {
                    Role::TabClose { divider, .. } => {
                        // Clear of the tab's edge and foot.
                        let cross = RECT { right: face.right - px(6), ..face };
                        if hot || down || focused {
                            let middle = ((cross.left + cross.right) / 2, (cross.top + cross.bottom) / 2);
                            let dot = RECT {
                                left: middle.0 - px(10),
                                top: middle.1 - px(10),
                                right: middle.0 + px(10),
                                bottom: middle.1 + px(10),
                            };
                            round(dc, dot, px(10), c.pressed, true);
                        }
                        // Shown on the active tab and the one under the mouse.
                        if active || hovered || focused {
                            text(dc, glyph::CLOSE, cross, p.fonts.small_icon, c.muted, center);
                        }
                        if divider {
                            line();
                        }
                    }
                    Role::Tab { pinned, sound, settings, divider, .. } => {
                        let ink = if active { c.text } else { c.muted };
                        let speaker = match sound {
                            Sound::Silent => None,
                            Sound::Playing => Some(glyph::VOLUME),
                            Sound::Muted => Some(glyph::MUTE),
                        };
                        let site = p.icons.get(&(draw.hdr.hwndFrom.0 as isize)).filter(|_| !settings);
                        let fallback = if settings { glyph::SETTINGS } else { glyph::GLOBE };
                        let middle = (face.top + face.bottom) / 2;
                        let sounding = if matches!(sound, Sound::Playing) { c.accent } else { ink };
                        let square = |left: i32| RECT {
                            left,
                            top: middle - px(8),
                            right: left + px(16),
                            bottom: middle + px(8),
                        };
                        let draw_site = |area: RECT| match site {
                            Some(&bitmap) => image(dc, bitmap, area),
                            None => text(dc, fallback, area, p.fonts.icon, c.muted, center),
                        };
                        if pinned {
                            let area = square((r.left + r.right) / 2 - px(8));
                            match speaker {
                                Some(icon) => text(dc, icon, face, p.fonts.icon, sounding, center),
                                None => draw_site(area),
                            }
                            if divider {
                                line();
                            }
                        } else {
                            let mut label = RECT { left: r.left + px(18), ..face };
                            // A very narrow tab keeps its room for the title.
                            if r.right - r.left > px(56) {
                                draw_site(square(r.left + px(18)));
                                label.left = r.left + px(42);
                            }
                            // The sound icon sits next to the site icon.
                            if let Some(icon) = speaker {
                                let area = square(label.left);
                                text(dc, icon, area, p.fonts.icon, sounding, center);
                                label.left = area.right + px(6);
                            }
                            text(dc, &look.text, label, p.fonts.ui, ink, DT_LEFT | DT_END_ELLIPSIS);
                        }
                    }
                    _ => {}
                }
            }
            Role::Menu => {
                fill(dc, r, c.bar);
                if hot || down || focused {
                    round(dc, r, px(16), if down { c.pressed } else { c.hover }, true);
                }
                let (x, y, size) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2, px(4));
                for offset in [-px(6), 0, px(6)] {
                    let dot = RECT {
                        left: x - size / 2,
                        top: y + offset - size / 2,
                        right: x + size / 2,
                        bottom: y + offset + size / 2,
                    };
                    round(dc, dot, size / 2, c.muted, true);
                }
            }
            Role::Tile => {
                fill(dc, r, c.page);
                if hot || down || focused {
                    round(dc, r, px(8), if down { c.pressed } else { c.hover }, true);
                }
                let x = (r.left + r.right) / 2;
                let circle =
                    RECT { left: x - px(24), top: r.top + px(10), right: x + px(24), bottom: r.top + px(58) };
                round(dc, circle, px(24), c.field, true);
                if let Some(&bitmap) = p.icons.get(&(draw.hdr.hwndFrom.0 as isize)) {
                    let middle = (circle.top + circle.bottom) / 2;
                    let area = RECT {
                        left: x - px(12),
                        top: middle - px(12),
                        right: x + px(12),
                        bottom: middle + px(12),
                    };
                    image(dc, bitmap, area);
                } else {
                    let initial: String = look.text.chars().take(1).flat_map(char::to_uppercase).collect();
                    text(dc, &initial, circle, p.fonts.field, c.muted, center);
                }
                let label =
                    RECT { left: r.left + px(6), top: circle.bottom + px(6), right: r.right - px(6), ..r };
                text(dc, &look.text, label, p.fonts.ui, c.text, DT_CENTER | DT_END_ELLIPSIS);
            }
            Role::AddTile => {
                fill(dc, r, c.page);
                if hot || down || focused {
                    round(dc, r, px(8), if down { c.pressed } else { c.hover }, true);
                }
                let x = (r.left + r.right) / 2;
                let circle =
                    RECT { left: x - px(24), top: r.top + px(10), right: x + px(24), bottom: r.top + px(58) };
                round(dc, circle, px(24), c.field, true);
                text(dc, glyph::ADD, circle, p.fonts.icon, c.muted, center);
                let label =
                    RECT { left: r.left + px(6), top: circle.bottom + px(6), right: r.right - px(6), ..r };
                text(dc, &look.text, label, p.fonts.ui, c.muted, DT_CENTER | DT_END_ELLIPSIS);
            }
            Role::DialogButton { primary } => {
                fill(dc, r, c.card);
                let pressed = down || hot;
                if focused {
                    round(dc, r, px(8), c.text, true);
                }
                let shape = if focused { inset(r, px(2)) } else { r };
                let (back, ink) = match (primary, pressed) {
                    (true, _) => (c.accent, c.page),
                    (false, true) => (c.pressed, c.text),
                    (false, false) => (c.hover, c.text),
                };
                round(dc, shape, px(8), back, true);
                text(dc, &look.text, r, p.fonts.ui, ink, center);
            }
            Role::Nav { selected, icon } => {
                fill(dc, r, c.canvas);
                if selected || hot || down || focused {
                    round(dc, r, px(18), if selected { c.tint } else { c.hover }, true);
                }
                let area = RECT { left: r.left + px(14), right: r.left + px(34), ..r };
                let label = RECT { left: area.right + px(14), ..r };
                let ink = if selected { c.accent } else { c.text };
                text(dc, icon, area, p.fonts.icon, if selected { c.accent } else { c.muted }, center);
                text(dc, &look.text, label, p.fonts.ui, ink, DT_LEFT | DT_END_ELLIPSIS);
            }
            Role::Row { kind, first, last } => {
                fill(dc, r, c.canvas);
                let clickable = kind != Row::Info;
                let back = if clickable && (hot || down || focused) { c.hover } else { c.card };
                // The rows of a card join into one rounded shape.
                let mut shape = r;
                if !first {
                    shape.top -= px(12);
                }
                if !last {
                    shape.bottom += px(12);
                }
                round(dc, shape, px(10), back, true);
                if !first {
                    fill(
                        dc,
                        RECT { left: r.left + px(20), bottom: r.top + 1, right: r.right - px(20), ..r },
                        c.hover,
                    );
                }
                let area = RECT { left: r.left + px(20), right: r.right - px(20), ..r };
                if let Row::File(icon, percent) = kind {
                    file_entry(dc, p, area, r.right, icon, &look.text, percent);
                    return true;
                }
                let (label, value) = look.text.split_once('\t').unwrap_or((&look.text, ""));
                let room = RECT { right: area.right - px(56), ..area };
                // A long title stops before the value, and the value before the arrow.
                let label_area =
                    if value.is_empty() { room } else { RECT { right: area.right - px(180), ..area } };
                // Notes and headings are quieter than the rows that can be clicked.
                let ink = if kind == Row::Info && value.is_empty() { c.muted } else { c.text };
                text(dc, label, label_area, p.fonts.ui, ink, DT_LEFT | DT_END_ELLIPSIS);
                // The value stops before whatever is drawn at the end of the row.
                let taken = match kind {
                    Row::Link => px(28),
                    Row::Switch(_) => px(52),
                    Row::Choice(_) => px(30),
                    Row::Info | Row::File(..) => 0,
                };
                let value_area = RECT { right: area.right - taken, ..area };
                text(dc, value, value_area, p.fonts.ui, c.muted, DT_RIGHT);
                let y = (r.top + r.bottom) / 2;
                let at = |left: i32, right: i32, half: i32| RECT {
                    left: area.right - px(left),
                    top: y - px(half),
                    right: area.right - px(right),
                    bottom: y + px(half),
                };
                match kind {
                    Row::Switch(on) => {
                        round(dc, at(36, 0, 8), px(8), if on { c.accent } else { c.faint }, true);
                        let knob = if on { at(18, -2, 10) } else { at(38, 18, 10) };
                        round(dc, knob, px(10), if on { c.accent } else { c.muted }, true);
                    }
                    Row::Choice(on) => {
                        round(dc, at(18, 0, 9), px(9), if on { c.accent } else { c.muted }, true);
                        round(dc, at(16, 2, 7), px(7), back, true);
                        if on {
                            round(dc, at(13, 5, 4), px(4), c.accent, true);
                        }
                    }
                    Row::Link => text(dc, glyph::FORWARD, area, p.fonts.small_icon, c.muted, DT_RIGHT),
                    Row::Info | Row::File(..) => {}
                }
            }
            Role::FileItem { icon, percent } => {
                fill(dc, r, c.card);
                if hot || down || focused {
                    let shape = RECT { left: r.left + px(5), right: r.right - px(5), ..r };
                    round(dc, shape, px(8), c.hover, true);
                }
                let area = RECT { left: r.left + px(12), right: r.right - px(14), ..r };
                file_entry(dc, p, area, r.right, icon, &look.text, percent);
            }
            Role::MenuItem { icon, hint } => {
                fill(dc, r, c.card);
                if hot || down || focused {
                    let shape = RECT { left: r.left + px(5), right: r.right - px(5), ..r };
                    round(dc, shape, px(8), c.hover, true);
                }
                let area = RECT { left: r.left + px(14), right: r.left + px(34), ..r };
                text(dc, icon, area, p.fonts.icon, c.muted, center);
                let hint_room = if hint.is_empty() { px(14) } else { px(96) };
                let label = RECT { left: area.right + px(14), right: r.right - hint_room, ..r };
                text(dc, &look.text, label, p.fonts.ui, c.text, DT_LEFT | DT_END_ELLIPSIS);
                text(dc, hint, RECT { right: r.right - px(16), ..r }, p.fonts.ui, c.muted, DT_RIGHT);
            }
            Role::Suggestion { selected } => {
                fill(dc, r, c.card);
                if selected || hot || down {
                    let shape = RECT { left: r.left + px(5), right: r.right - px(5), ..r };
                    round(dc, shape, px(8), c.hover, true);
                }
                let area = RECT { left: r.left + px(14), right: r.left + px(34), ..r };
                text(dc, glyph::GLOBE, area, p.fonts.icon, c.muted, center);
                let (title, url) = look.text.split_once('\t').unwrap_or((&look.text, ""));
                let (left, right) = (area.right + px(14), r.right - px(16));
                let middle = (r.top + r.bottom) / 2;
                let upper = RECT { left, right, top: r.top + px(4), bottom: middle + px(1) };
                let lower = RECT { left, right, top: middle - px(1), bottom: r.bottom - px(4) };
                text(dc, title, upper, p.fonts.ui, c.text, DT_LEFT | DT_END_ELLIPSIS);
                text(dc, url, lower, p.fonts.ui, c.muted, DT_LEFT | DT_END_ELLIPSIS);
            }
            Role::Chip => {
                fill(dc, r, c.field);
                round(dc, r, px(12), if hot || down || focused { c.pressed } else { c.hover }, true);
                text(dc, &look.text, r, p.fonts.ui, c.text, center);
            }
            Role::Download(progress) => {
                fill(dc, r, c.bar);
                if hot || down || focused {
                    round(dc, r, px(16), if down { c.pressed } else { c.hover }, true);
                }
                let ink = if progress.is_some() { c.accent } else { c.muted };
                text(dc, &look.text, r, p.fonts.icon, ink, center);
                if let Some(percent) = progress {
                    let track = RECT {
                        left: r.left + px(6),
                        top: r.bottom - px(5),
                        right: r.right - px(6),
                        bottom: r.bottom - px(2),
                    };
                    round(dc, track, px(1), c.faint, true);
                    let done = (track.right - track.left) * i32::from(percent) / 100;
                    round(dc, RECT { right: track.left + done.max(px(3)), ..track }, px(1), c.accent, true);
                }
            }
            Role::Shield => {
                fill(dc, r, c.bar);
                if hot || down || focused {
                    round(dc, r, px(14), c.hover, true);
                }
                let icon = RECT { right: r.right - px(4), bottom: r.bottom - px(4), ..r };
                text(dc, glyph::SHIELD, icon, p.fonts.icon, c.accent, center);
                // The count sits on the icon's lower corner. Large numbers are cut short;
                // the button's accessible name keeps the exact one.
                let many = look.text.parse::<u32>().is_ok_and(|n| n > 99);
                let count = if many { "99+".to_string() } else { look.text.clone() };
                let wide = px(8 + 5 * count.len() as i32).max(px(14));
                let badge = RECT {
                    left: r.right - wide,
                    top: r.bottom - px(15),
                    right: r.right,
                    bottom: r.bottom - px(2),
                };
                let paint = if count == "Off" { c.muted } else { c.accent };
                round(dc, badge, px(6), paint, true);
                text(dc, &count, badge, p.fonts.badge, c.page, center);
            }
        }
        true
    })
}

/// Paints the window behind the controls, off screen first to avoid flicker.
pub fn paint_window(client: RECT, screen: HDC) {
    PAINT.with_borrow(|p| unsafe {
        let (width, height) = (client.right, client.bottom);
        if width <= 0 || height <= 0 {
            return;
        }
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(dc, bitmap.into());
        let (c, s) = (p.palette, &p.scene);
        let px = |v: i32| v * p.dpi / 96;
        let bar_bottom = s.strip_height + s.bar_height;

        fill(dc, client, if s.section.is_empty() { c.page } else { c.canvas });
        fill(dc, RECT { bottom: s.strip_height, ..client }, c.strip);
        fill(dc, RECT { top: s.strip_height, bottom: bar_bottom, ..client }, c.bar);
        fill(dc, RECT { top: bar_bottom - 1, bottom: bar_bottom, ..client }, c.hover);

        let focus = GetFocus().0 as isize;
        // A field with a ring in the given colour, two pixels wide when typed in.
        let boxed = |area: RECT, radius: i32, typing: bool, edge: u32| {
            round(dc, area, radius, if typing { c.accent } else { edge }, true);
            let ring = if typing { px(2) } else { 1 };
            round(dc, inset(area, ring), radius - ring, c.field, true);
        };
        boxed(s.pill, px(17), focus == s.address, c.field);
        let private = s.private.right > s.private.left;
        if private {
            round(dc, s.private, px(12), c.tint, true);
            text(dc, "Private", s.private, p.fonts.ui, c.accent, DT_CENTER);
        }
        let (icon, label) = s.security;
        let icon_area = RECT { left: s.pill.left + px(8), right: s.pill.left + px(30), ..s.pill };
        text(dc, icon, icon_area, p.fonts.icon, c.muted, DT_CENTER);
        let label_area = RECT { left: icon_area.right + px(4), right: icon_area.right + px(84), ..s.pill };
        text(dc, label, label_area, p.fonts.ui, c.muted, DT_LEFT);

        if !s.section.is_empty() {
            text(dc, "Settings", s.sidebar_title, p.fonts.heading, c.text, DT_LEFT);
            text(dc, s.section, s.section_title, p.fonts.heading, c.text, DT_LEFT);
        }

        if s.filter {
            boxed(s.search_pill, px(18), focus == s.search, c.hover);
            let right = s.search_pill.left + px(36);
            let icon_area = RECT { left: s.search_pill.left + px(8), right, ..s.search_pill };
            text(dc, glyph::SEARCH, icon_area, p.fonts.icon, c.muted, DT_CENTER);
        }

        if s.new_tab && private {
            let note = "History and site data are not kept. Downloaded files stay.";
            text(dc, note, s.note, p.fonts.ui, c.muted, DT_CENTER);
        }

        let _ = BitBlt(screen, 0, 0, width, height, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
    });
}

/// The face of a dialog: its background and border, and a rounded box for each text field,
/// ringed in the accent colour where the focus is.
pub fn paint_dialog(dc: HDC, client: RECT, fields: &[RECT], typing: Option<usize>, dpi: i32) {
    PAINT.with_borrow(|p| {
        let c = p.palette;
        let px = |v: i32| v * dpi / 96;
        fill(dc, client, c.card);
        // SAFETY: a brush made here, used once and deleted.
        unsafe {
            let brush = CreateSolidBrush(color(c.hover));
            FrameRect(dc, &client, brush);
            let _ = DeleteObject(brush.into());
        }
        for (i, &area) in fields.iter().enumerate() {
            let active = typing == Some(i);
            round(dc, area, px(10), if active { c.accent } else { c.faint }, true);
            let ring = if active { px(2) } else { 1 };
            round(dc, inset(area, ring), px(10) - ring, c.field, true);
        }
    });
}

/// Background, border and separators of the drop-down menu.
/// The buttons drawn at the end of a finished download, and what a click there means.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum FileHit {
    /// Anywhere else on the entry opens the file as well.
    #[default]
    Open,
    Show,
    Delete,
}

/// Width of one button, and the room to the right of the last one, at 96 DPI.
const FILE_BUTTON: i32 = 36;
const FILE_EDGE: i32 = 14;

/// Which of a download's buttons the mouse is on. From the keyboard, with the mouse
/// elsewhere, it is `Open`.
pub fn file_hit(control: HWND) -> FileHit {
    let dpi = PAINT.with_borrow(|p| p.dpi);
    let px = |v: i32| v * dpi / 96;
    let (mut at, mut area) = (POINT::default(), RECT::default());
    // SAFETY: both calls fill the structures they are given, for any window handle.
    let found = unsafe {
        GetCursorPos(&mut at).is_ok()
            && ScreenToClient(control, &mut at).as_bool()
            && GetClientRect(control, &mut area).is_ok()
    };
    if !found || at.x < 0 || at.x >= area.right || at.y < 0 || at.y >= area.bottom {
        return FileHit::Open;
    }
    match area.right - px(FILE_EDGE) - at.x {
        from_end if (0..px(FILE_BUTTON)).contains(&from_end) => FileHit::Delete,
        from_end if (px(FILE_BUTTON)..px(2 * FILE_BUTTON)).contains(&from_end) => FileHit::Show,
        _ => FileHit::Open,
    }
}

/// A file's own icon, then its name over what is known about it (the two are split by a
/// tab in `label`). While it is still arriving there is a bar; afterwards there are
/// buttons to open it, show it in its folder and delete it, ending at `end`.
fn file_entry(dc: HDC, p: &Paint, mut area: RECT, end: i32, icon: isize, label: &str, percent: Option<u8>) {
    let (c, px) = (p.palette, |v: i32| v * p.dpi / 96);
    let middle = (area.top + area.bottom) / 2;
    let square =
        RECT { left: area.left, top: middle - px(18), right: area.left + px(36), bottom: middle + px(18) };
    // SAFETY: the icon is one Windows gave out and is kept while the process runs.
    let drawn = icon != 0
        && unsafe {
            let icon = HICON(icon as *mut _);
            let (x, y) = (square.left + px(2), square.top + px(2));
            DrawIconEx(dc, x, y, icon, px(32), px(32), 0, None, DI_NORMAL).is_ok()
        };
    if !drawn {
        round(dc, square, px(8), c.tint, true);
        text(dc, glyph::OPEN, square, p.fonts.icon, c.accent, DT_CENTER);
    }
    if percent.is_none() {
        let first = end - px(FILE_EDGE) - px(3 * FILE_BUTTON);
        for (i, button) in [glyph::LAUNCH, glyph::FOLDER_OPEN, glyph::DELETE].into_iter().enumerate() {
            let left = first + px(FILE_BUTTON) * i as i32;
            let spot = RECT { left, right: left + px(FILE_BUTTON), ..area };
            text(dc, button, spot, p.fonts.icon, c.muted, DT_CENTER);
        }
        area.right = first - px(6);
    }
    let (name, detail) = label.split_once('\t').unwrap_or((label, ""));
    let left = square.right + px(12);
    let lift = if percent.is_some() { px(4) } else { 0 };
    let upper = RECT { left, right: area.right, top: middle - px(19) - lift, bottom: middle + px(1) - lift };
    let lower = RECT { left, right: area.right, top: middle - px(1) - lift, bottom: middle + px(19) - lift };
    text(dc, name, upper, p.fonts.ui, c.text, DT_LEFT | DT_END_ELLIPSIS);
    text(dc, detail, lower, p.fonts.ui, c.muted, DT_LEFT | DT_END_ELLIPSIS);
    if let Some(percent) = percent {
        let track = RECT { left, right: area.right, top: middle + px(18), bottom: middle + px(22) };
        round(dc, track, px(2), c.faint, true);
        let done = (track.right - track.left) * i32::from(percent) / 100;
        round(dc, RECT { right: track.left + done.max(px(4)), ..track }, px(2), c.accent, true);
    }
}

pub fn paint_menu(dc: HDC, client: RECT, lines: &[i32]) {
    PAINT.with_borrow(|p| {
        let c = p.palette;
        fill(dc, client, c.card);
        let edge = 12 * p.dpi / 96;
        for &y in lines {
            let line = RECT { left: edge, top: y, right: client.right - edge, bottom: y + 1 };
            fill(dc, line, c.hover);
        }
        unsafe {
            let brush = CreateSolidBrush(color(c.hover));
            FrameRect(dc, &client, brush);
            let _ = DeleteObject(brush.into());
        }
    });
}

/// Colours for the two text boxes.
pub fn edit_colors(dc: HDC) -> HBRUSH {
    PAINT.with_borrow(|p| unsafe {
        SetTextColor(dc, color(p.palette.text));
        // Both boxes sit on a rounded field.
        SetBkColor(dc, color(p.palette.field));
        p.field_brush
    })
}
