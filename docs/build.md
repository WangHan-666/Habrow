# Building and developing

## Toolchain

- **Rust**, stable, with edition 2024. The workspace has two crates, `core` and `app`, and
  nothing else is needed to type-check them.
- **Visual Studio Build Tools** with the "Desktop development with C++" workload, which brings
  the MSVC linker, and a **Windows SDK**. They are needed to *build* `app`, which links against
  the Windows libraries.
- **The Microsoft Edge WebView2 Runtime**, to run the browser. Windows 11 has it; otherwise
  download it from <https://developer.microsoft.com/microsoft-edge/webview2/>.
- **Python 3**, on the path, only for `scripts/features.ps1`, which starts a local web server.
- **Inno Setup 6**, only to build the installer. The script uses `x64compatible`, which needs
  version 6.3 or later.

On Linux or macOS the `core` crate can be tested, and the whole workspace can be type-checked
and linted for the Windows target, but nothing of `app` can be built or run. See
[testing.md](testing.md).

## Commands

```
cargo build --release
```

builds both crates. The browser is `target\release\habrow.exe`, the only file the CI scripts run.
The release profile in `Cargo.toml` turns on link-time
optimisation, uses one code-generation unit and strips symbols, so a release build takes a while.

`cargo build` (the debug profile) puts the browser in `target\debug\habrow.exe`. It starts in the
same way and uses the same data folder.

The browser takes these arguments:

| Argument | Meaning |
| --- | --- |
| `--private` | A private window. See [privacy.md](privacy.md#private-windows). |
| `--new-window` | Start empty. Without it, and without an address, a window puts back what was open before, when the Startup setting says so. |
| `--at=x,y` | Place the window so that the point `x,y` on screen is where a dragged tab was let go. Habrow uses this itself for a tab dragged out of a window. |
| `--restart-of=<pid>` | Put back only the session of the process with this number. Habrow uses this itself after the web engine stopped. |
| anything else | A web address to open. The window starts with it in a tab. |

## The data directory

Habrow keeps everything in `%LOCALAPPDATA%\Habrow`. The folder and its files are described in
[architecture.md](architecture.md#data-files). Three environment variables change how it
behaves; they exist for the test scripts.

| Variable | Meaning |
| --- | --- |
| `HABROW_DATA_DIR` | Another data directory instead of `%LOCALAPPDATA%\Habrow`. Set it to keep a test run away from your own data. Without it, and without `LOCALAPPDATA`, Habrow uses a folder named `Habrow` in the current directory. |
| `HABROW_DNS_TEMPLATE` | The address of a DNS over HTTPS server that takes the place of the Secure DNS setting for this run, whatever `settings.txt` says. It is written into the WebView2 profile when the window starts, before the web engine reads it, as the setting would be. The feature script sets it to an unreachable server and to a real one to prove that the setting is obeyed. |
| `HABROW_SUSPEND_SECS` | How many seconds a tab must be out of sight before it is paused. The default is 300 (five minutes). A value that is not a number keeps the default. The CPU script sets it to 30 so that it need not wait five minutes. |

## Tests

The three ways of testing, the exact commands and what each one covers are in
[testing.md](testing.md). In short:

```
cargo test --locked -p browser-core
cargo check --locked --target x86_64-pc-windows-msvc --workspace --all-targets
cargo clippy --locked --target x86_64-pc-windows-msvc --workspace --all-targets -- -D warnings
```

run on any system with the Windows target installed (`rustup target add
x86_64-pc-windows-msvc`), and on Windows:

```
cargo test --locked
cargo build --release --locked
.\scripts\cpu.ps1
.\scripts\features.ps1
.\scripts\screenshot.ps1
```

run the browser itself. The scripts expect the release build in `target\release`.

## The installer

The installer is described by `installer/habrow.iss`, an Inno Setup script. Build the browser
first, then compile the script from the repository root:

```
cargo build --release
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" installer\habrow.iss
```

The result is `target\installer\habrow-<version>-setup.exe`, with the version read from
`app\Cargo.toml`. The installer copies `habrow.exe` into the folder the user chooses
(`%LOCALAPPDATA%\Programs\Habrow` by default, because the installer never asks for administrator
rights), adds a Start Menu entry, an optional desktop icon and an uninstall entry.

Two things are deliberately not configured in the script:

- **Code signing.** The installer and the browser it contains are unsigned. Windows SmartScreen
  will warn about them. Signing must be added before any public distribution; the script says
  where.
- **The WebView2 Runtime** is not bundled. The browser reports it when it is missing.

The installer is not built in CI.

## Code conventions

- **Rules go in `core`, wiring goes in `app`.** A decision that can be written as a function of
  text and numbers belongs in `core`, with its tests in `core/tests`. Then it runs on any machine
  and `app` is left with only the calls to Windows and WebView2.
- **Functions in `core` do not panic on any input.** Damaged or hostile input gives a default, an
  error or a rejected count. The crate reads no file, no clock and no environment variable: time
  and text are passed in. The few functions that take a position in a list, such as
  `History::remove`, say in their comment that the position must be one of the list's.
- **Doc comments say why.** A module comment (`//!`) says what the module owns and the rules it
  follows. A function comment says what a caller must know: the edge cases, what is refused and
  what happens on failure. A comment inside the code explains a decision, not what the next line
  obviously does.
- **Every `unsafe` block has a `// SAFETY:` comment** that states why the call is sound: which
  precondition holds, who owns the memory, who allocated a string and who frees it.
- **No `unwrap` and no `expect` outside tests.** Use `unwrap_or`, `map_or`, `ok_or` and `?`. An
  error the user must see goes to a message box; an error on a background path goes to the log.
- **Everything from outside is untrusted**: files in the data directory, text sent by a page,
  messages from other programs. Each is read by a parser that drops what it cannot understand,
  within a size limit, and is never used as a command or as text that is shown without checks.
- **Log events are not free text.** A new kind of event is a new variant of `Event` in
  `core/src/logging.rs`, with fields that are counts, switches and fixed names.
- **Files are written through `ui/store.rs`**, which replaces a file in one step and under the
  lock all Habrow windows share. Data files are text, tab-separated, and start with a header line
  that names the format and its version when there can be more than one.
- **No dialog while the window's state is borrowed.** See
  [architecture.md](architecture.md#nothing-borrowed-across-a-dialog).
- **No new dependency without discussion.** The workspace depends on five crates; each one is
  code that runs in the browser's process.
- **Formatting and lints are gates.** Run `cargo fmt --all` before committing (`rustfmt.toml`
  sets a line width of 110), and keep `cargo clippy --locked --target x86_64-pc-windows-msvc
  --workspace --all-targets -- -D warnings` and its native counterpart for `core` clean. CI runs
  both.
- **The version** is in both `Cargo.toml` files and must be the same in both. After changing it,
  run `cargo update -p habrow -p browser-core --offline` so that `Cargo.lock` follows, and add a
  section to `CHANGELOG.md`.
