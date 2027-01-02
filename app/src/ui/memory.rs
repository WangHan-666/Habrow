//! How much memory each tab uses, for the hover text of the tabs.
//!
//! Nothing is measured until the mouse rests on a tab.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::{Duration, Instant},
};

use webview2_com::{GetProcessExtendedInfosCompletedHandler, Microsoft::Web::WebView2::Win32::*};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND},
        System::{ProcessStatus::*, Threading::*},
    },
    core::{BOOL, Interface, Result},
};

use super::{App, tips, with};

#[derive(Clone, Copy, Default)]
struct Use {
    bytes: usize,
    /// One of the processes also shows another tab of this window.
    shared: bool,
}

thread_local! {
    static MEASURED: RefCell<HashMap<u64, Use>> = RefCell::new(HashMap::new());
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
}

// TEMPORARY: which call the browser dies in.
fn trace(step: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("habrow-trace.txt");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{step}");
    }
}

impl App {
    /// The line under a tab's title, if `control` is a tab. Also asks for fresh numbers.
    pub(super) fn memory_line(&self, control: HWND) -> Option<String> {
        let tab = self.tabs.iter().find(|t| t.button == control && !t.settings)?;
        if tab.view.is_none() {
            return Some("Not loaded".to_string());
        }
        let environment = self.environment.as_ref().and_then(|e| e.cast::<ICoreWebView2Environment13>().ok());
        let Some(environment) = environment else {
            return Some("Memory: not available".to_string());
        };
        // Updating the tip asks for its text again, which must not measure again at once.
        if ASKED.get().is_none_or(|at| at.elapsed() > Duration::from_secs(2)) {
            ASKED.set(Some(Instant::now()));
            trace("asking");
            let handler = GetProcessExtendedInfosCompletedHandler::create(Box::new(|result, found| {
                trace("answered");
                result?;
                if let Some(found) = found {
                    trace("tab frames");
                    let frames = with(|app| app.tab_frames()).unwrap_or_default();
                    trace(&format!("measuring {frames:?}"));
                    MEASURED.set(measure(&found, &frames)?);
                    trace("updating tip");
                    tips::update();
                    trace("done");
                }
                Ok(())
            }));
            // SAFETY: the environment is alive and the handler is a valid COM object.
            let asked = unsafe { environment.GetProcessExtendedInfos(&handler) };
            trace(&format!("asked {asked:?}"));
        }
        Some(MEASURED.with_borrow(|m| match m.get(&tab.id) {
            Some(used) => {
                let shared = if used.shared { " (shared with other tabs)" } else { "" };
                format!("Memory: {} MB{shared}", used.bytes.div_ceil(1024 * 1024))
            }
            None => "Memory: checking…".to_string(),
        }))
    }

    /// The id of each tab's top frame, with the tab's id.
    fn tab_frames(&self) -> HashMap<u32, u64> {
        self.tabs
            .iter()
            .filter_map(|tab| {
                let view = tab.view.as_ref()?.cast::<ICoreWebView2_20>().ok()?;
                let mut frame = 0;
                // SAFETY: the view is alive and `frame` is a valid place for the id.
                unsafe { view.FrameId(&mut frame) }.ok()?;
                Some((frame, tab.id))
            })
            .collect()
    }
}

/// Adds up, for each tab, the processes that render any of its frames.
fn measure(
    found: &ICoreWebView2ProcessExtendedInfoCollection,
    tabs: &HashMap<u32, u64>,
) -> Result<HashMap<u64, Use>> {
    let mut totals: HashMap<u64, Use> = HashMap::new();
    // SAFETY: every call is on an object WebView2 just handed over, with valid out pointers.
    unsafe {
        let mut count = 0;
        found.Count(&mut count)?;
        for index in 0..count {
            trace(&format!("process {index} of {count}"));
            let process = found.GetValueAtIndex(index)?;
            let info = process.ProcessInfo()?;
            let mut kind = COREWEBVIEW2_PROCESS_KIND::default();
            info.Kind(&mut kind)?;
            if kind != COREWEBVIEW2_PROCESS_KIND_RENDERER {
                continue;
            }
            trace("renderer: frames");
            let mut owners = Vec::new();
            let frames = process.AssociatedFrameInfos()?.GetIterator()?;
            let mut more = BOOL::default();
            frames.HasCurrent(&mut more)?;
            while more.as_bool() {
                let mut frame = frames.GetCurrent()?.cast::<ICoreWebView2FrameInfo2>()?;
                trace("parent");
                // A frame inside a page counts for the tab that shows the page.
                while let Ok(parent) = frame.ParentFrameInfo() {
                    frame = parent.cast()?;
                }
                trace("frame id");
                let mut id = 0;
                frame.FrameId(&mut id)?;
                if let Some(&tab) = tabs.get(&id)
                    && !owners.contains(&tab)
                {
                    owners.push(tab);
                }
                trace("next");
                frames.MoveNext(&mut more)?;
            }
            if owners.is_empty() {
                continue;
            }
            let mut pid = 0;
            info.ProcessId(&mut pid)?;
            let bytes = private_memory(pid as u32);
            for &tab in &owners {
                let used = totals.entry(tab).or_default();
                used.bytes += bytes;
                used.shared |= owners.len() > 1;
            }
        }
    }
    Ok(totals)
}

/// What Task Manager shows for a process: its private working set. Older Windows cannot tell
/// that apart, and then it is everything the process has committed for itself.
fn private_memory(pid: u32) -> usize {
    // SAFETY: the handle is closed below, and each structure is as large as `cb` says.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return 0;
        };
        let mut new = PROCESS_MEMORY_COUNTERS_EX2::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let bytes = if GetProcessMemoryInfo(process, (&raw mut new).cast(), size).is_ok() {
            new.PrivateWorkingSetSize
        } else {
            let mut old = PROCESS_MEMORY_COUNTERS_EX::default();
            let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let read = GetProcessMemoryInfo(process, (&raw mut old).cast(), size);
            if read.is_ok() { old.PrivateUsage } else { 0 }
        };
        let _ = CloseHandle(process);
        bytes
    }
}
