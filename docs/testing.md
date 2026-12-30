# Testing

Habrow is tested in three layers. The first two run on any machine; the third needs Windows.

| Layer | What runs | Where it runs | What it proves |
| --- | --- | --- | --- |
| 1. Core tests | `cargo test --locked -p browser-core` | Linux, macOS, Windows | The rules in `core` behave as their tests say, on text and numbers |
| 2. Cross-target check | `cargo check` and `cargo clippy` for `x86_64-pc-windows-msvc` | Linux, macOS, Windows | Every line of `app`, including its one integration test, compiles for Windows and passes the lints |
| 3. Windows | `cargo test`, three PowerShell scripts, the release build | Windows with the WebView2 Runtime | The browser links, starts, and does what the scripts check |

Layers 1 and 2 can prove nothing about how the browser behaves. The code of `app` calls Win32 and
WebView2, and a call that compiles can still do the wrong thing when it runs.

## Status of version 0.2.0

**Layers 1 and 2 have been run and pass. Layer 3 has not been run at all.** Everything in the
`app` crate has been type-checked and linted for the Windows target on a Linux machine
(rustc 1.101.0) and nothing more. No part of `app` has been run on Windows in the work that
produced this version, and no window of it has been opened.

That means the first run of the Windows job in CI is a real verification step, not a formality.
It is the first time these features run at all:

- Permission prompts: every kind, the three buttons, which button Enter presses, answers saved
  per site, a request refused in a tab that is not shown, and the Site permissions page. No
  script exercises them.
- Crash recovery: the reload after a page's renderer stops, the "Page crashed" dialog, and the
  restart after the web engine stopped. No script exercises it.
- Full screen, by F11 and by a page. No script exercises it.
- Session restore and the Startup page: continuing, specific pages, adding and removing a page.
  No script exercises them.
- The bookmark manager: Ctrl+D, folders, editing, importing and exporting, the tiles on the new
  tab page, and the move of the old shortcuts to the bar. No script checks any of it.
- History by day, "Clear last hour", "Clear last 24 hours" and deleting one visit. The feature
  script checks only that the history lists a page and that a search with no result says so.
- The Ad blocker page: the switches of the lists, editing and removing custom rules, and pausing
  blocking on a site. No script exercises them.
- Live cosmetic filtering: elements that a page adds after it has loaded. The feature script
  checks hiding at load only.
- The log file. No script reads it.
- Shortcuts no script sends: Ctrl+Shift+T, Ctrl+M, Ctrl+Shift+PageDown, Ctrl+Shift+Delete,
  Ctrl+0, Ctrl+F5 and F11.
- The integration test `app/tests/blocking.rs` and the three scripts themselves, which have not
  been run at all in this work.

What the feature script does check is listed under [Layer 3](#layer-3-windows). A pass of that
list on the first Windows run says those parts work; it says nothing about the list above. When
something above has been run by hand on Windows and found to work, move it to the list below.

## Layer 1: core tests

```
cargo test --locked -p browser-core
```

The tests are in `core/tests`, one file per module. There are 112 test functions; 6 of them are
measurements marked `#[ignore]`, so 106 run by default. They need nothing but Rust: no network,
no WebView2, no Windows.

| File | What it tests |
| --- | --- |
| `core.rs` | The engine (blocking, the site exceptions, saving and loading), the address bar, the shortcuts, the classification of risky files, sizes and zoom, the DNS preference, hiding rules, suggestions and where a dragged tab lands |
| `security.rs` | Which navigations are allowed and the `file:` rule, permission kinds, origins and the saved answers, and the recovery of a page that keeps failing |
| `adblock_rules.rs` | Custom rules (which are kept, which are rejected), the list switches, the status file, the engine stamp, the statistics, the page scripts and the checking of what a page reports |
| `adblock_bench.rs` | Measurements of the engine with synthetic lists of a realistic size (not run by default) |
| `bench.rs` | Measurements of the hot paths (not run by default) |
| `bookmarks.rs` | The tree and its limits, the text file, which files are taken for bookmarks files, the HTML import and export, the move from the old shortcuts |
| `downloads.rs` | The classification of file names, shown names, safe names, the Downloads folder |
| `history.rs` | Recording, clearing from a moment on, grouping by day, searching |
| `logging.rs` | The fixed event names and fields, the size limit of the log, the naming of I/O errors |
| `session.rs` | The session file, damaged files, which tabs are kept, merging the sessions of several windows, the startup settings, what a startup page may be and the address it is saved as, and the address of a custom DNS server |

The measurements are run on demand, in the release profile because a debug build would say
nothing about speed:

```
cargo test --release -p browser-core --test bench -- --ignored --nocapture
cargo test --release -p browser-core --test adblock_bench -- --ignored --nocapture
```

Each prints one `BENCH` line. Compare runs on the same machine only.

## Layer 2: cross-target check

On Linux or macOS, install the Windows target once. No linker is needed, because nothing is
linked:

```
rustup target add x86_64-pc-windows-msvc
cargo fmt --all -- --check
cargo check --locked --target x86_64-pc-windows-msvc --workspace --all-targets
cargo clippy --locked --target x86_64-pc-windows-msvc --workspace --all-targets -- -D warnings
cargo clippy --locked -p browser-core --all-targets -- -D warnings
```

`--all-targets` includes the tests, so `app/tests/blocking.rs` is checked too even though it can
only run on Windows. The last command lints `core` on the host, where a few lints behave
differently from the cross target. `--locked` makes the commands fail if `Cargo.lock` does not
match the manifests.

## Layer 3: Windows

Needs Windows 10 or 11, the WebView2 Runtime, and a desktop session: the scripts send keys and
clicks to a real window. Run them from the repository root, in PowerShell, after a release build.
The feature script also needs Python 3 on the path and a network connection for its secure DNS
cases.

```
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
.\scripts\cpu.ps1
.\scripts\features.ps1
.\scripts\screenshot.ps1
```

These are the steps of the `windows` job in `.github/workflows/ci.yml`.

**`cargo test --locked`** runs the core tests again and, besides them, the one integration test of
the `app` crate, `app/tests/blocking.rs`. That test starts the real `habrow.exe` against a local
web server, with a temporary data directory and a filter list written for the test, and checks
that a request the engine blocks never reaches the server while the page otherwise loads.

**`scripts/cpu.ps1`** measures the processor use of the browser and of its WebView2 processes when
nothing happens: at a first start, at a second start and with a page open. It then opens a tab
that keeps busy, hides it and waits (`HABROW_SUSPEND_SECS` is set to 30 for this), and fails if the
paused tab still uses more than 5 percent of one core.

**`scripts/features.ps1`** drives the release build the way a person would, against a local web
server: keys, mouse clicks and window messages. It writes a line `FEATURE ok` or `FEATURE FAIL` for
each check and captures screenshots into `screenshots\`. It checks:

- The text box menu (Cut, Paste, Select all), the address bar (a click selects all, a click on the
  page cancels typing), and tooltips.
- The new tab page search box.
- Tabs: Duplicate, the middle button, Pin, Mute, the Escape key, and zooming with Ctrl and the
  mouse wheel.
- Downloads: a file is downloaded, the downloads popup opens and goes away after a minimize, the
  downloads page lists the file, and the panel WebView2 shows for a program closes on minimize.
- History: a visited page is listed; a search with no result says "No matches".
- Hiding rules take effect on a page that forbids styles, for a generic rule and a rule for the
  site.
- A normal window keeps site data between visits.
- A private window: its title, that it does not see the site data of the normal window, that its
  pages are not in the history file, and that its site data is gone after it closes.
- Suggestions: typing offers visited pages, the arrow keys and Enter open one, a click opens one,
  Escape closes the list, and pages from a private window are not offered.
- Dragging tabs: reordering, Escape during a drag, Ctrl+Shift+PageUp, dragging a tab out into a
  window of its own, dragging it into another window, and "Move to new window" in the menu. Two
  windows keep what each visits.
- A normal tab is not moved into a private window.
- "Clear cookies and cache": it asks first, "No" keeps the data, "Yes" removes it, and the history
  stays.
- Secure DNS: an unreachable server means a page does not load; a real one means it does.

The script downloads two files into your Downloads folder (`habrow-data.bin` and
`habrow-setup.exe`) and leaves them there. It starts and stops the browser several times, so do
not run it while you are using Habrow yourself.

**`scripts/screenshot.ps1`** checks that the layout follows the window: the Close button must sit
at the right edge after a maximize and a restore. It checks that the light theme is applied by
reading a pixel of the captured screen. It captures the menu, the downloads page, the new tab page
in the dark theme and the settings page in both themes into `screenshots\`, and prints small
copies of them into the log.

CI uploads `screenshots\` as the `screenshots` artifact and `target\release\habrow.exe` as
`habrow-windows-x64`.

## What no layer covers

- No test compares the pixels of the window with a picture of how it should look. The screenshots
  are for people to look at.
- No test measures memory use.
- The filter engine is measured with synthetic lists, not with EasyList and EasyPrivacy
  themselves.
- Nothing tests an upgrade from a 0.1.0 data folder other than the core tests of the move from
  `shortcuts.txt`.
