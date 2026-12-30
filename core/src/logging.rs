//! Lines for the browser's log file. Every window writes to the same file and it outlives
//! the session, so it holds event names and coarse facts only: never an address, a search,
//! a page title, a file name or anything typed. A new kind of event is a new variant of
//! [`Event`], which is how nothing free-form reaches the disk.

/// Seconds since 1970, UTC.
pub type Time = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

/// Something that happened. Fields are counts, switches and fixed names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Started,
    /// WebView2 could not be created; the user was told to repair the runtime.
    WebViewUnavailable,
    /// A page's renderer failed. `recovered` if it was reloaded, else the user was told.
    PageFailed {
        recovered: bool,
    },
    /// The web engine itself failed; the user was asked to restart.
    EngineFailed,
    /// A process the pages depend on died, but not a renderer or the engine. WebView2
    /// starts it again by itself.
    ProcessFailed,
    PermissionShown,
    /// What the user answered to a permission prompt. `kind` is the WebView2 kind's name.
    PermissionAnswered {
        kind: &'static str,
        allowed: bool,
    },
    /// A page asked to start another program without the user asking for it.
    ExternalProgramBlocked,
    /// A page sent the tab to a local file without the user asking for it.
    LocalFileBlocked,
    /// A download that can run code was handed to WebView2's own safety prompts
    /// (`dangerous`), or one that may contain programs was opened after a warning.
    DownloadDangerous,
    DownloadOpenedAfterWarning,
    /// `ok` of `total` filter lists were refreshed; the rest keep their old copy.
    FiltersUpdated {
        ok: usize,
        total: usize,
    },
    /// The filter lists could not be read at all, so nothing is being blocked.
    FiltersMissing,
    /// The filter engine was built from the lists.
    FiltersBuilt,
    SessionSaved,
    SessionRestored {
        tabs: usize,
    },
    /// The saved session could not be understood and was ignored.
    SessionDiscarded,
    BookmarksImported {
        count: usize,
    },
    /// A file in the data directory could not be written. `file` is its fixed name.
    SaveFailed {
        file: &'static str,
    },
    /// Another window held the data files for too long.
    DataBusy,
}

impl Event {
    fn name(self) -> &'static str {
        match self {
            Event::Started => "started",
            Event::WebViewUnavailable => "webview_unavailable",
            Event::PageFailed { .. } => "page_failed",
            Event::EngineFailed => "engine_failed",
            Event::ProcessFailed => "process_failed",
            Event::PermissionShown => "permission_shown",
            Event::PermissionAnswered { .. } => "permission_answered",
            Event::ExternalProgramBlocked => "external_program_blocked",
            Event::LocalFileBlocked => "local_file_blocked",
            Event::DownloadDangerous => "download_dangerous",
            Event::DownloadOpenedAfterWarning => "download_opened_after_warning",
            Event::FiltersUpdated { .. } => "filters_updated",
            Event::FiltersMissing => "filters_missing",
            Event::FiltersBuilt => "filters_built",
            Event::SessionSaved => "session_saved",
            Event::SessionRestored { .. } => "session_restored",
            Event::SessionDiscarded => "session_discarded",
            Event::BookmarksImported { count: _ } => "bookmarks_imported",
            Event::SaveFailed { .. } => "save_failed",
            Event::DataBusy => "data_busy",
        }
    }

    fn fields(self) -> String {
        let pairs: [(&str, String); 2] = match self {
            Event::PageFailed { recovered } => [("recovered", recovered.to_string()), ("", String::new())],
            Event::PermissionAnswered { kind, allowed } => {
                [("kind", kind.to_string()), ("allowed", allowed.to_string())]
            }
            Event::FiltersUpdated { ok, total } => [("ok", ok.to_string()), ("total", total.to_string())],
            Event::SessionRestored { tabs } => [("tabs", tabs.to_string()), ("", String::new())],
            Event::BookmarksImported { count } => [("count", count.to_string()), ("", String::new())],
            Event::SaveFailed { file } => [("file", file.to_string()), ("", String::new())],
            _ => [("", String::new()), ("", String::new())],
        };
        pairs
            .iter()
            .filter(|(key, _)| !key.is_empty())
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// One line of the log, ending in a newline: `time<TAB>level<TAB>event<TAB>fields`.
pub fn line(time: Time, level: Level, event: Event) -> String {
    let fields = event.fields();
    let space = if fields.is_empty() { "" } else { "\t" };
    format!("{time}\t{}\t{}{space}{fields}\n", level.name(), event.name())
}

/// The kind of an I/O error as a fixed word, for the log. The message of an I/O error
/// can contain a path, so it is not used.
pub fn kind(error: &std::io::Error) -> &'static str {
    use std::io::ErrorKind::*;
    match error.kind() {
        NotFound => "not_found",
        PermissionDenied => "permission_denied",
        AlreadyExists => "already_exists",
        InvalidData => "invalid_data",
        TimedOut => "timed_out",
        WriteZero => "write_zero",
        StorageFull => "storage_full",
        _ => "other",
    }
}

/// `text` shortened to its last lines once it grows past `max` bytes, so the file cannot
/// grow without end. Lines are never cut in half.
pub fn rotated(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    // Not necessarily on a character boundary, so move up to the next one.
    let mut from = text.len() - max;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let tail = &text[from..];
    match tail.find('\n') {
        Some(newline) if newline + 1 < tail.len() => tail[newline + 1..].to_string(),
        // Nothing whole fits: start over rather than keep a partial line.
        _ => String::new(),
    }
}
