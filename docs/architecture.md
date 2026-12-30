# Architecture

Habrow is a Cargo workspace with two crates. Everything that decides *what* the browser does
lives in `core`, which does not know about Windows. Everything that *does* it lives in `app`,
which is Win32 and WebView2 and nothing else.

```
core/    browser-core   platform-independent rules, text formats and the ad blocking engine
app/     habrow         Win32 window, toolbar, settings pages, WebView2 (Windows only)
scripts/                PowerShell scripts that drive the release build in CI
installer/              the Inno Setup script
```

There are no other dependencies of the browser's own besides the `adblock` crate (the engine
behind the filter lists), `webview2-com` and `windows` (the bindings), `serde_json` and `url`.

## The `core` crate

Each module holds one rule and the tests for it (`core/tests`). A rule goes here when it can be
written as a function of text and numbers: it can then be tested on any machine, and the `app`
crate is left with only the wiring. Every function here is total: damaged or hostile input gives
a default or an error, never a panic.

- **`adblock`** builds the filter engine from the lists and answers the two questions the browser
  asks: may this request go ahead (`Blocker::should_block`) and what should be hidden on this
  page (`Blocker::cosmetic`). It keeps the per-site exceptions, the statistics, and the two
  scripts that run in the page to report class and id names. `names_from_report` checks what a
  page posts back: a report is used only if it is an object with `c` and `i` arrays of strings,
  at most 20 000 names and at most 1 MiB, and the names are only looked up in the engine, so no
  text of the page can reach a style sheet. The module also saves and loads the engine (`HAB1`
  cache format).
- **`bookmarks`** is the bookmark tree with its two roots, its limits (2000 items, folders eight
  deep), the text format it is kept in, and the import and export of the Netscape HTML format
  that other browsers write. `from_shortcuts` turns the flat list of version 0.1.0 into the bar.
- **`browsing`** holds the small rules that fit nowhere else: which files can run code
  (`is_risky`, which asks `downloads`), how a size is shown, the zoom steps, and `dns_preference`,
  which edits the JSON of the web engine's "Local State" file to select a DNS over HTTPS server
  without touching any other setting.
- **`downloads`** sorts a file name into `Safe`, `Caution` or `Dangerous` (`classify`) by its
  extension, ignoring what Windows ignores (trailing dots and spaces, right-to-left marks), and
  gives the forms a name may be shown or saved under (`display_name`, `safe_name`) and the test
  for "directly inside the Downloads folder" (`in_folder`).
- **`history`** is the list of visited pages (2000 at most), with the rules for recording,
  retitling, clearing from a moment on (`clear_since`), grouping neighbours into days
  (`day_ranges`) and searching.
- **`logging`** is the vocabulary of the log: the `Event` enum, its fixed names, the line format
  and the rule that keeps the file small (`rotated`). See [privacy.md](privacy.md#the-log-file).
- **`navigation`** decides whether a navigation goes ahead (`check`): web pages, `blob:` and
  `filesystem:` documents of a page, `about:blank` and `about:srcdoc`; a `file:` address only
  when the user typed it. Everything else is cancelled.
- **`omnibox`** turns address bar text into an address: a URL as typed, a host completed with
  `https://` (and `http://` for `localhost`, `127.0.0.1` and `[::1]`), or a search. Text with
  another scheme, `javascript:` and `data:` included, is searched and never executed.
- **`permissions`** names the kinds a page can ask for, the three decisions, the site an address
  belongs to (`origin`: scheme, host and port) and the store of saved answers (500 at most, the
  oldest forgotten first, the header line `permissions v1`).
- **`recovery`** counts renderer failures and says whether to reload a page or to tell the user:
  two reloads inside sixty seconds, then the user decides.
- **`rules`** covers everything around the lists: which lists there are (`LISTS`: EasyList,
  EasyPrivacy, the custom rules), which lines of a custom list can be used (`check`, `parse`)
  and which are counted as rejected, the `lists.txt` switches, the `status.txt` the dashboard
  reads, and the `stamp` that records exactly what an engine was built from.
- **`session`** is what a window had open: the file format (the header line `habrow session 1`,
  up to 200 tabs), the rule that only web pages are kept, and `merge`, which puts the sessions of
  several windows into one, pinned tabs first.
- **`settings`** is `Settings` and its file: the search engine, the theme, the ad blocker switch,
  the pausing of background tabs, secure DNS (with `is_dns_template`, which only keeps an
  `https` address) and what opens at start (with `is_page_url`, which only keeps a web address
  that names a host). Unknown or damaged lines keep the default. The `Shortcut` functions of
  version 0.1.0 remain because the address bar uses the type for its hints.
- **`suggest`** ranks visited pages and bookmarks bar pages against what was typed.
- **`tabs`** holds the rules for dragging tabs: where a tab lands (`drop_index`), which addresses
  may move between windows (`can_move`: web pages and the empty new tab page), and the packing
  of a moved tab (`pack_tab`, `unpack_tab`), which refuses a tab of the other kind of window.

## The `app` crate

The crate compiles only on Windows (`#[cfg(windows)]`); on another system `main` prints that
Habrow runs on Windows only. `build.rs` embeds the Common Controls v6 manifest.

- **`main.rs`** starts `ui::run` and shows an error box if it fails.
- **`web.rs`** owns WebView2. `create_environment` sets the privacy options of the environment;
  `create_controller` makes one WebView2 per tab, in private mode for a private window; `attach`
  registers every event handler: request filtering, navigation checks, hiding, page titles,
  pop-ups, downloads, favicons, permissions, external protocols, process failures, full screen,
  the page messages with element names, and the keys that are browser shortcuts. It also holds
  `Page`, the facts about a page that the request filter reads on its hot path, `try_suspend`,
  `set_muted` and `clear_site_data`.
- **`filters.rs`** is the filter loader, which runs on a thread of its own: it reads the lists,
  trusts the cached engine only when the stamp matches, downloads lists that are older than four
  days, builds the engine, writes `engine.bin`, `engine.stamp` and `status.txt`, and hands the
  engine to the window. See [The thread model](#the-thread-model).
- **`theme.rs`** is colours, fonts, glyphs and drawing: the palette for the light and dark
  themes, the `PAINT` state that drawing reads (kept apart from the browser state because Windows
  asks for a repaint in the middle of a state change), and the custom drawing of every button.
- **`ui/mod.rs`** holds the window's state (`App`, `Tab`), the command ids, the keyboard
  shortcuts (`KEYS`, `shortcut`), `with`, the entry points WebView2 callbacks call
  (`environment_ready`, `controller_ready`, `set_loading`, `set_title`, ...), and `run`, which
  reads the settings, creates the window and runs the message loop.
- **`ui/window.rs`** is the window class and its procedure: the frame without a title bar, the
  layout of every control, the painting of the toolbar and tab strip, `WM_COMMAND` and the
  `WM_APP` messages, the confirmation before cookies are cleared, and F11.
- **`ui/commands.rs`** decides what a command does. `App::command` runs while the state is
  borrowed; `run_command` runs before any borrow and is where every command that opens a dialog,
  a menu or another process goes.
- **`ui/actions.rs`** owns downloads (the list, polling WebView2, the menu of a download, which
  files Habrow may open itself), the saving of history, zoom, and the per-tab actions (move, pin,
  duplicate, close others, mute).
- **`ui/adblock.rs`** is the Ad blocker page: its rows, the switches of the lists, the custom
  rules file, pausing blocking on a site, and the handover of a rebuilt engine to the window.
- **`ui/bookmarks.rs`** is the Bookmarks page, Ctrl+D, the dialogs that add, edit and delete, the
  import and export, the tiles of the new tab page, and the migration from `shortcuts.txt`.
- **`ui/permissions.rs`** answers a permission request: the saved answer, or the prompt with its
  three buttons, or nothing when the request cannot be shown knowingly. It also serves the Site
  permissions page and `permissions.txt`.
- **`ui/session.rs`** writes and reads the session files, puts tabs back at start, and is the
  Startup page.
- **`ui/media.rs`** handles a renderer that dies (`process_failed`), the web engine that dies
  (`engine_failed`, with the restart), and whether a page fills the window.
- **`ui/pages.rs`** is the settings page with its twelve sections and the rows of each; the
  downloads, history and bookmarks lists are sections of it. It also turns times into local text.
- **`ui/history.rs`** names the days above the history and clears the last hour or day.
- **`ui/drag.rs`** drags a tab along the strip, hands it to another window with `WM_COPYDATA`,
  or opens it in a window of its own.
- **`ui/dialog.rs`** and **`ui/menu.rs`** are the browser's own dialogs and drop-down menu, drawn
  like the rest and made of real buttons so the keyboard and screen readers can use them.
- **`ui/suggest.rs`** is the list under the address bar; **`ui/address_bar.rs`** the address and
  search boxes with their own menu; **`ui/tips.rs`** the tooltips; **`ui/tabs.rs`** the tab
  buttons and the opening, closing, activating and pausing of tabs.
- **`ui/store.rs`** is the only way to the shared files: a mutex named by all Habrow processes,
  and reads, writes and read-modify-writes that replace a file in one step.
- **`ui/log.rs`** writes `log.txt`.
- **`tests/blocking.rs`** runs the real browser against a local server and checks that a request
  the engine blocks never reaches it. It needs Windows.

## The thread model

### One UI thread

Everything in `ui` runs on the thread that owns the window. COM is started as a single-threaded
apartment, which is what makes WebView2 deliver its events on that thread, and every piece of
state is a `thread_local`. There is no locking inside a window.

The state is reached only through `with(f)`, which borrows `APP` with `try_borrow_mut`. A Win32
call made inside `f` can send a message back to our own window synchronously, so the window
procedure runs again inside `f`; that nested call must not borrow the state a second time.
`with` therefore returns `None` instead of waiting or panicking, and every caller has to accept
`None` as "not now". `WM_SIZE` is the one place that retries: it sets a timer for 30 ms and lays
out again when it fires.

### Nothing borrowed across a dialog

A dialog (`dialog::ask`, `dialog::prompt`, a message box, a file dialog) and the drop-down menu
run a message loop of their own. While one is open, the window procedure keeps answering, and a
command it starts calls `with` again. A borrow held across the dialog would make every such call
return `None`, so that nothing the user does meanwhile has any effect. The rule is:

- A command that opens a dialog, a menu or another process runs from `run_command`, which the
  window procedure calls before any borrow is taken.
- It reads what it needs with `with`, shows the dialog, and changes the state with a second
  `with` afterwards.
- When the need for a dialog is discovered while the state is borrowed, the command posts itself
  to the window with `PostMessageW` and returns; the posted message arrives in `run_command`.
  `OPEN_CAUTION_FILE`, `DNS_TEMPLATE` and `session::STARTUP_ADD` work this way. They post to the
  window directly because the helper `post` needs the state to find the window.
- The same holds for `SendMessageTimeoutW` to another window, which can message us while it waits:
  `drag::send` and `drag::detach` run outside `with`, and a tab received from another window is
  queued and opened on the posted `ARRIVAL` message.

### The filter loader thread

Building the engine from EasyList and EasyPrivacy takes seconds, so it never happens on the UI
thread.

1. `run` makes an `mpsc` channel and gives one end to `adblock::handover`, which stores it with
   the window handle in the thread-local `HANDOVER`.
2. `run` starts a thread that calls `filters::load` with the `filters` directory. The loader takes
   the process-wide `LOADING` mutex (one load at a time, because two would write the same
   temporary files), starts COM for itself (the download call needs it), reads the lists and
   either trusts `engine.bin` or builds the engine again.
3. The loader calls `ready(blocker)` on its own thread. `ready` sends the blocker through the
   channel and posts `ENGINE_READY` to the window. It passes only the engine: nothing of the UI
   is touched, and nothing is borrowed.
4. On `ENGINE_READY` the UI thread runs `App::engine_ready`. It takes every delivery from the
   channel, drops the ones older than the newest (`adblock::takes` compares the generation number
   of the rebuild), reads `allow.txt` into the blocker, carries the statistics of the old one
   over, and stores it in `BLOCKER`.
5. A list switched on or off, or custom rules changed, calls `App::rebuild`, which starts
   `filters::reload` on another thread with a new generation number. The engine arrives the same
   way, through `ENGINE_READY`. A rebuild that started before one already in use is dropped when
   it arrives.

The request path (`should_block`, `cosmetic`) runs on the UI thread inside WebView2's events. It
reads `BLOCKER` and the tab's `Page`, which is kept apart from `App` so that it never contends
with a borrow of the state.

The loader logs through `ui::log::write`. The log's data directory is kept in a process-wide
`OnceLock`, so the loader can write from its own thread; it takes the shared data lock to do so.

### Which state is per tab

One `thread_local` is keyed by tab: `media::TABS`, a map from the tab id to its failure count,
whether it fills the window, and whether a reload was the browser's own. It is cleared when the
tab closes (`media::forget`).

Everything else belongs to the window, which is the process: `APP` (the state), `BLOCKER` and
`ADBLOCK_ON` (the engine and its switch), `HANDOVER`, `GENERATION` and `SEEN` (the loader),
`ANSWERS` (permissions), `WRITTEN` and `HANDED_OVER` (the session), `DRAG` and `ARRIVED` (tabs
being moved), `MIDDLE_PRESSED`, `BEFORE_FULL_SCREEN`, `SELECT_ON_RELEASE`, `RECENT` (the open
downloads menu), the open dialog, menu and suggestion list, the tooltip, and `PAINT` (drawing).

## Data files

All files are in `%LOCALAPPDATA%\Habrow` unless `HABROW_DATA_DIR` says otherwise. Text files are
UTF-8. The ones that hold records have one record per line with tab-separated fields, and start
with a header line that names the format and its version when there can be more than one. Files
are replaced in one step through `ui/store.rs` (a temporary
file `name.part<pid>`, then a rename) under the mutex `Local\HabrowData`, which every Habrow
window takes in turn, waiting at most two seconds for. A leftover `.part` file is the sign of a
crash during a write and is ignored.

| File | Written by | Format | Migration and damage |
| --- | --- | --- | --- |
| `settings.txt` | `App::save_settings` | `key=value` lines: `search`, `theme`, `adblock`, `suspend`, `dns`, `startup`, and `dns_template` and `startup_pages` when in use. No header. | Unknown keys and values keep the default. A damaged file leaves the ad blocker on. |
| `history.txt` | `App::edit_history` (read-modify-write) | One visit per line: `time`, address, title. Newest last. No header. | A line that does not parse is dropped. At most 2000 visits. |
| `downloads.txt` | `App::save_downloads` (read-modify-write) | `path`, address, one finished download per line. No header. | A line without a tab is ignored. |
| `bookmarks.txt` | `bookmarks::save` | Header `habrow bookmarks 1`. A folder is `F`, title; a page is `B`, address, title, time added; one tab per level of depth. | Text without the header is no bookmark file. A line that cannot be understood is left out. |
| `shortcuts.txt` | nobody since 0.2.0 | Address, title, one per line. | Read once, when `bookmarks.txt` is missing or empty, to fill the bar. The file itself is left alone. |
| `permissions.txt` | `permissions::save` (read-modify-write) | Header `permissions v1`. One answer per line: site, kind, decision, time. | A damaged line, an unknown kind or an "ask" is left out. At most 500 answers. |
| `allow.txt` | `App::save_allowlist` | One host per line: the sites the ad blocker is off for. No header. | Read directly, without the store. Empty lines are ignored. |
| `session-<pid>.txt` | `App::flush_session` | Header `habrow session 1`. `window` with its rectangle and state, `active` with the tab in front, one `tab` line per tab with its state, address and title. | A file with another header is deleted and logged as `session_discarded`. A damaged line is left out. At most 200 tabs. |
| `log.txt` | `log::write` (read-modify-write) | `time`, level, event name, fields. No header. | Cut to its last whole lines once past 256 KiB. Never written by a private window. |
| `filters/easylist.txt`, `filters/easyprivacy.txt` | the loader thread | The filter lists as downloaded. | A download is kept only if it starts with `[Adblock` and is longer than 10 000 bytes; otherwise the earlier copy stays in use. |
| `filters/custom.txt` | the user, in any editor; `App::clear_custom_rules` writes the commented header | One rule per line, in the syntax of ABP and uBlock Origin. | Lines longer than 512 bytes, unusable lines and rules beyond 10 000 are not loaded and are counted as rejected. |
| `filters/lists.txt` | `App::toggle_list` | `name=on` or `name=off` per list. No header. | A missing, unknown or damaged entry means on. |
| `filters/status.txt` | the loader thread | One line per list: name, state (`ok`, `failed`, `unchanged`, `missing`), time, and for the custom list the rejected and kept counts. | Written after every load; only the dashboard reads it. |
| `filters/engine.bin` | the loader thread | `HAB1`, the size of the engine, the engine, then the tracker engine if there is one. | Used only while `engine.stamp` matches; otherwise built again. |
| `filters/engine.stamp` | the loader thread | `habrow-engine-1`, then name, on or off, length and a hash of each list. | Written after `engine.bin`, so a crash in between leaves a stamp that does not match and a rebuild. |
| `profile/` | WebView2 | The user data folder of WebView2: cookies, site storage, cache. | Habrow edits one key in `profile/EBWebView/Local State` for secure DNS and replaces that file in one step. |

## Messages and command ids

### `WM_APP` messages

Posted messages never carry a pointer; what they need is already in the thread-local state or
travels in `wparam`.

| Message | Value | Posted by | Handled by |
| --- | --- | --- | --- |
| `ENGINE_READY` | `WM_APP + 1` | the filter loader, after it sent an engine | `App::engine_ready` |
| `APPLY_THEME` | `WM_APP + 2` | the theme choice and `reload_shared` | `theme::apply_theme` |
| `INPUT_LEFT` | `WM_APP + 3` | the address and search boxes when they lose the focus | `window::input_left` |
| `suggest::PICKED` | `WM_APP + 4` | a row of the suggestion list | `App::navigate` with the row's address in `wparam` |
| `RELOAD_SHARED` | `WM_APP + 5` | `WM_ACTIVATE` | `App::reload_shared` |
| `SITE_DATA_CLEARED` | `WM_APP + 6` | `web::clear_site_data` when it is done | a message box; `wparam` says whether it worked |
| `drag::DROPPED` | `WM_APP + 7` | a tab button when a drag ends | `drag::dropped` |
| `drag::ARRIVAL` | `WM_APP + 8` | `drag::receive` for a tab from another window | `drag::open_arrived` |

### Command ids

Commands travel as the `id` of a `WM_COMMAND` message. The window procedure passes a command to
`run_command` only when its id is at least 100 (`BACK`): lower ids are what `IsDialogMessage`
sends for Enter, Escape and the controls created with id 0.

| Range | Meaning |
| --- | --- |
| 100–125 | The toolbar, the tab strip and the window buttons: Back, Forward, Reload, Downloads, New tab, Close tab, the shield, Focus address, Next and Previous tab, Select and Close a tab, Minimize, Maximize, Exit, the menu, Bookmark this page, Keyboard shortcuts, Ad blocker switch, Open and Remove a tile, Settings, Suspend switch, Open downloads folder |
| 130–132 | The search engine choices, one id per entry of `Search::ALL` |
| 140–142 | The theme choices, one per entry of `Theme::ALL` |
| 160–165 | The tab menu: Reload, Duplicate, Pin, Mute, Close others, Close |
| 166–168 | Zoom in, zoom out, zoom reset |
| 169–179 | History and downloads: History, a download row, Clear history, a history row, Delete visit, then Open, Show in folder, Pause, Resume, Cancel and Remove for a download |
| 180–185 | The secure DNS choices, one per entry of `Dns::ALL` |
| 190–196 | The five newest downloads in the toolbar menu (`RECENT_FILE + index`), then Show all downloads |
| 200–215 | The text box menu (200–205), New private window, Clear cookies and cache, Move tab to new window, Move tab left and right, Open a file after a warning (211), Hard reload, Full screen, Reopen closed tab, Ask for a custom DNS server (215) |
| 230–241 | The sections of the settings page, `SECTION + index` into `pages::SECTIONS` |
| 300–301 | Site permissions: forget all, forget one site |
| 310–316 | The Ad blocker page: a switch per list (`ADBLOCK_LIST + index`), Edit custom rules, Remove custom rules, Pause or resume on this site, Turn on or off for this site |
| 320–321 | History: Clear last hour, Clear last 24 hours |
| 330–334 | The Startup page: the three choices, Add a page, Remove a page |
| 340–348 | The Bookmarks page: a row, Add bookmark, New folder, Import, Export, Edit, Delete, Open in new tab, Move to the other root |

A new command takes the next free id in its range. A settings row that only displays something
is created with id 0 and sends no command.

## Known limitations

- **One engine per process.** Each window is its own process and loads its own copy of the
  filter engine, some tens of megabytes. The cache in `engine.bin` saves the build time, not the
  memory.
- **Tabs are restored by address only.** A session keeps the address, the title and whether a
  tab was pinned. The back and forward history of a tab, what was typed into it and where it was
  scrolled are lost.
- **The request path is on the UI thread.** Every request of every page is decided on the thread
  that also draws the window, inside the `WebResourceRequested` event. The cost of the engine is
  measured by `core/tests/bench.rs` and `core/tests/adblock_bench.rs` with lists of a realistic
  size; those measurements are marked `#[ignore]` and are not part of the default test run.
