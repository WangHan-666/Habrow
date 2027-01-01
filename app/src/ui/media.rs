//! What happens when a page's renderer or the whole web engine dies, and pages that fill
//! the whole window.

use std::collections::HashMap;

use browser_core::{
    logging::{Event, Level, Time},
    navigation::{self, Verdict},
    recovery::{Action, Recovery},
};

use super::*;

/// Per tab: how often its page failed lately, whether its page fills the window, and
/// whether the page it is loading is the reload that was asked for.
#[derive(Default)]
struct State {
    recovery: Recovery,
    fullscreen: bool,
    reloaded: bool,
}

thread_local! {
    static TABS: RefCell<HashMap<u64, State>> = RefCell::new(HashMap::new());
    /// Set once the web engine died, so that the user is asked about it once.
    static ENGINE_DEAD: Cell<bool> = const { Cell::new(false) };
    /// Set while the window fills the screen because a page asked for it.
    static FOR_PAGE: Cell<bool> = const { Cell::new(false) };
}

/// The renderer of the page in tab `tab` died. The page is loaded again as long as that
/// does not keep happening. Then the user is asked what to do, if the tab is being shown;
/// an unseen tab only says so in its title.
pub fn process_failed(tab: u64) {
    let action = TABS.with_borrow_mut(|tabs| tabs.entry(tab).or_default().recovery.failed(time()));
    let shown = |app: &mut App| {
        app.tabs
            .iter()
            .find(|t| t.id == tab)
            .map(|t| (t.page.borrow().url.clone(), app.tabs.get(app.active).is_some_and(|t| t.id == tab)))
    };
    let Some((url, active)) = with(shown).flatten() else {
        return;
    };
    // Nothing is loaded again but the address the tab shows, and only one a page may
    // open by itself.
    let mut recovered =
        (action == Action::Reload && navigation::check(&url, false) == Verdict::Allow) && reload(tab, true);
    if !recovered
        && active
        && let Some(window) = with(|app| app.window)
    {
        let answer = dialog::ask(
            window,
            "Page crashed",
            "This page ran into a problem and stopped. Its content may be lost.",
            &["Reload page", "Close tab"],
            0,
        );
        recovered = answer == Some(0) && reload(tab, false);
        if answer == Some(1) {
            with(|app| {
                if let Some(index) = app.tabs.iter().position(|t| t.id == tab) {
                    app.close_tab(index);
                }
            });
        }
    }
    if !recovered {
        // Left as it is, with the name that says why.
        with(|app| {
            if let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) {
                t.title = "Page crashed".into();
            }
            app.refresh();
        });
    }
    log::write(Level::Warn, Event::PageFailed { recovered });
}

/// Loads the address the tab shows again. `ours` marks the reload as the browser's own.
fn reload(tab: u64, ours: bool) -> bool {
    if ours {
        TABS.with_borrow_mut(|tabs| {
            if let Some(state) = tabs.get_mut(&tab) {
                state.reloaded = true;
            }
        });
    }
    with(|app| {
        let Some(tab) = app.tabs.iter().find(|t| t.id == tab) else { return false };
        let Some(view) = tab.view.as_ref() else { return false };
        crate::web::ours(&tab.page);
        unsafe { view.Reload() }.is_ok()
    }) == Some(true)
}

/// The web engine itself died, so no page can be shown until Habrow starts again.
pub fn engine_failed() {
    if ENGINE_DEAD.replace(true) {
        return;
    }
    log::write(Level::Error, Event::EngineFailed);
    let (Some(window), Some(private)) = (with(|app| app.window), with(|app| app.private)) else {
        return;
    };
    let answer = dialog::ask(
        window,
        "Habrow",
        "The web engine stopped, so pages cannot be shown.\n\nRestart Habrow?",
        &["Restart", "Stay"],
        0,
    );
    if answer == Some(0) && restart(private) {
        unsafe {
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return;
    }
    with(|app| {
        for tab in app.tabs.iter_mut().filter(|t| t.view.is_some()) {
            tab.title = "Page crashed".into();
        }
        app.refresh();
    });
}

/// Starts another Habrow, private as this one is and with this window's tabs to put back,
/// and reports whether it could.
fn restart(private: bool) -> bool {
    // Written before the new process starts to read it. A private window has no file.
    let replaced = with(|app| app.flush_for_restart()).flatten();
    let started = std::env::current_exe().and_then(|exe| {
        let mut command = std::process::Command::new(exe);
        if private {
            command.arg("--private");
        }
        if let Some(pid) = replaced {
            command.arg(format!("--restart-of={pid}"));
        }
        command.spawn()
    });
    if let Err(error) = started {
        error_box(&format!("Could not restart Habrow: {error}"));
        return false;
    }
    true
}

/// The page in tab `tab` fills the window (`on`), or stopped doing so.
pub fn set_fullscreen(tab: u64, on: bool) {
    if is_fullscreen(tab) == on {
        return;
    }
    TABS.with_borrow_mut(|tabs| {
        if on {
            tabs.entry(tab).or_default().fullscreen = true;
        } else if let Some(state) = tabs.get_mut(&tab) {
            state.fullscreen = false;
        }
    });
    if let Some(window) = with(|app| app.window) {
        sync_fullscreen(window);
    }
    with(|app| app.layout());
}

/// Makes the window fill the screen while the page in front asks for that, and brings it
/// back afterwards. A window the user had put in full screen with F11 stays as it is. Moving
/// the window sends it messages, so this runs while the state is not borrowed.
pub(super) fn sync_fullscreen(window: HWND) {
    let shown = with(|app| app.tabs.get(app.active).map(|t| t.id)).flatten();
    let wanted = shown.is_some_and(is_fullscreen);
    // SAFETY: reads the style of our own window.
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32;
    // Full screen is the window without its frame, see `toggle_fullscreen`.
    let filling = style & WS_OVERLAPPEDWINDOW.0 == 0;
    if wanted && !filling {
        FOR_PAGE.set(true);
        window::toggle_fullscreen(window);
    } else if !wanted && FOR_PAGE.replace(false) && filling {
        window::toggle_fullscreen(window);
    }
}

/// Whether the page in tab `tab` fills the window. `App::layout` then shows the page and
/// nothing else.
pub fn is_fullscreen(tab: u64) -> bool {
    TABS.with_borrow(|tabs| tabs.get(&tab).is_some_and(|s| s.fullscreen))
}

/// A navigation of the page in tab `tab` ended well.
/// A navigation of the page in tab `tab` ended well. `user` says whether the user started
/// it: only then do earlier failures no longer count. A page that sends itself somewhere
/// between failures must not be reloaded without end.
pub fn navigated(tab: u64, user: bool) {
    TABS.with_borrow_mut(|tabs| {
        let Some(state) = tabs.get_mut(&tab) else { return };
        // The reload that was asked for proves nothing: the page may die again once loaded.
        if std::mem::take(&mut state.reloaded) || !user {
            return;
        }
        state.recovery.reset();
    });
}

/// The tab is gone: nothing is kept for it.
pub fn forget(tab: u64) {
    TABS.with_borrow_mut(|tabs| tabs.remove(&tab));
}

fn time() -> Time {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
