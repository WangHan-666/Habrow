//! What is chosen for one site: forced dark mode, and opening it as an app of its own.

use std::{collections::BTreeSet, path::Path, sync::OnceLock};

use browser_core::{adblock::site_host, settings::is_page_url, webapp};
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, Interface, Result},
};

use super::{App, error_box, store};
use crate::theme;

const DARK_FILE: &str = "dark-sites.txt";

/// The address this process shows as an app of its own, without tabs or toolbar.
pub fn app_url() -> Option<&'static str> {
    static URL: OnceLock<Option<String>> = OnceLock::new();
    URL.get_or_init(|| {
        let url = std::env::args().skip(1).find_map(|a| Some(a.strip_prefix("--app=")?.to_string()))?;
        is_page_url(&url).then_some(url)
    })
    .as_deref()
}

/// Starts another Habrow with `argument`.
pub fn start(argument: &str) -> bool {
    let started =
        std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(argument).spawn());
    started.is_ok()
}

pub fn load_dark(data_dir: &Path) -> BTreeSet<String> {
    let text = store::read(&data_dir.join(DARK_FILE)).unwrap_or_default();
    text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()
}

fn host(url: &str) -> Option<String> {
    Some(site_host(url)?.trim_start_matches("www.").to_string())
}

fn icon_file(data_dir: &Path, host: &str) -> std::path::PathBuf {
    let name: String = host
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    data_dir.join("apps").join(format!("{name}.ico"))
}

/// Gives an app window the icon of its site, as saved when its shortcut was made.
pub fn set_window_icon(window: HWND, data_dir: &Path) {
    let Some(host) = app_url().and_then(host) else { return };
    let path = HSTRING::from(icon_file(data_dir, &host).as_path());
    // SAFETY: loads a file into an icon that lives as long as the process.
    unsafe {
        if let Ok(icon) = LoadImageW(None, &path, IMAGE_ICON, 0, 0, LR_LOADFROMFILE | LR_DEFAULTSIZE) {
            for size in [ICON_SMALL, ICON_BIG] {
                let (size, icon) = (WPARAM(size as usize), LPARAM(icon.0 as isize));
                SendMessageW(window, WM_SETICON, Some(size), Some(icon));
            }
        }
    }
}

impl App {
    fn active_host(&self) -> Option<String> {
        let tab = self.tabs.get(self.active).filter(|t| !t.settings)?;
        host(&tab.page.borrow().url)
    }

    /// Whether the page in front is forced dark, or `None` when it is no site's page.
    pub(super) fn dark_here(&self) -> Option<bool> {
        Some(self.dark_sites.contains(&self.active_host()?))
    }

    pub(super) fn toggle_dark(&mut self) {
        let Some(host) = self.active_host() else { return };
        if !self.dark_sites.remove(&host) {
            self.dark_sites.insert(host);
        }
        // A private window keeps the choice only until it closes.
        if !self.private {
            let text: String = self.dark_sites.iter().map(|h| format!("{h}\n")).collect();
            if store::write(&self.data_dir.join(DARK_FILE), &text).is_err() {
                error_box("Could not save the dark mode choice");
            }
        }
        self.apply_dark();
    }

    /// Brings every page in line with the choice for its site.
    pub(super) fn apply_dark(&mut self) {
        for tab in &mut self.tabs {
            let Some(view) = &tab.view else { continue };
            let wanted = host(&tab.page.borrow().url).is_some_and(|h| self.dark_sites.contains(&h));
            // Said again while wanted: a page from another site may have a new renderer.
            if !wanted && !tab.dark {
                continue;
            }
            tab.dark = wanted;
            let options = if wanted { r#"{"enabled":true}"# } else { "{}" };
            let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
            // SAFETY: the view is alive and the strings are copied before the call returns.
            let _ = unsafe {
                view.CallDevToolsProtocolMethod(
                    &HSTRING::from("Emulation.setAutoDarkModeOverride"),
                    &HSTRING::from(options),
                    &handler,
                )
            };
        }
    }

    /// Puts a shortcut to the page in front on the desktop, and opens it as an app.
    pub(super) fn open_as_app(&self) {
        let Some(tab) = self.tabs.get(self.active).filter(|t| !t.settings) else { return };
        let url = tab.page.borrow().url.clone();
        let Some(host) = host(&url).filter(|_| is_page_url(&url) && !url.contains([' ', '"'])) else {
            error_box("Only a web page can be opened as an app");
            return;
        };
        let icon = icon_file(&self.data_dir, &host);
        let _ = std::fs::create_dir_all(self.data_dir.join("apps"));
        let picture = icon.with_extension("png");
        theme::save_icon(tab.button, &picture);
        let made = std::fs::read(&picture).ok().and_then(|png| webapp::ico(&png));
        let _ = std::fs::remove_file(&picture);
        if let Some(bytes) = made {
            let _ = std::fs::write(&icon, bytes);
        }
        let argument = format!("--app={url}");
        if let Err(error) = shortcut(&webapp::file_name(&tab.title, &host), &argument, &icon) {
            error_box(&format!("Could not put a shortcut on the desktop: {}", error.message()));
        }
        if !start(&argument) {
            error_box("Could not open the app window");
        }
    }
}

/// Writes `name.lnk` on the desktop. A file of that name that is there already is kept.
fn shortcut(name: &str, argument: &str, icon: &Path) -> Result<()> {
    let exe = std::env::current_exe().map_err(|_| windows::core::Error::from_thread())?;
    // SAFETY: COM is initialised on this thread, every string outlives its call, and the
    // folder's path is freed once it has been copied.
    unsafe {
        let found = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
        let desktop = found.to_string();
        CoTaskMemFree(Some(found.0.cast()));
        let desktop = std::path::PathBuf::from(desktop.unwrap_or_default());
        let mut file = desktop.join(format!("{name}.lnk"));
        if file.exists() {
            file = desktop.join(format!("{name} (Habrow).lnk"));
        }
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_path()))?;
        link.SetArguments(&HSTRING::from(argument))?;
        if icon.exists() {
            link.SetIconLocation(&HSTRING::from(icon), 0)?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(file.as_path()), true)
    }
}
