# Habrow

Habrow is a web browser for Windows 10 and 11. Its interface is native Win32, written in Rust
without a UI framework, and pages are shown by Microsoft Edge WebView2. Each tab has its own
WebView2, and each window is its own process.

Habrow is meant to be lightweight, private, secure and fast. The rules that make it so live in
a crate of their own, `core`, which has no dependency on Windows and is tested without it.

## Features

### Browsing

- Tabs: reorder, pin, duplicate, mute, close others, reopen the tab closed last, and drag a tab
  into another window or out into a window of its own.
- Resting the mouse on a tab shows how much memory its page uses.
- Forced dark mode for a site that only has a light look, from the menu. The choice is kept per
  site.
- A site can be opened as an app, in a window without tabs or toolbar, with a shortcut on the
  desktop.
- Full screen (F11, and pages that ask for it), zoom per tab, and an address bar that marks
  encrypted pages and says "Not secure" on pages that are not.
- Address bar suggestions from visited pages and from the bookmarks bar. Nothing typed is sent
  anywhere until you press Enter.
- Search engine: DuckDuckGo (the default), Google or Bing.
- Bookmarks in two roots, a bar and "Other bookmarks", with folders. The bar is shown on the new
  tab page and offered in the address bar. Bookmarks can be imported from and exported to the
  HTML file every browser writes.
- History, grouped by day, with a search and "Clear last hour" and "Clear last 24 hours".
- Downloads with pause, resume and cancel. Files that can run code are never opened by Habrow
  itself.

### Privacy and security

- Private windows (`Ctrl+Shift+N`) keep no history, session, download list or log, and their site
  data stays in memory. See [docs/privacy.md](docs/privacy.md) for what they do and do not keep.
- Every permission is asked: the camera, the microphone, the location, notifications and the
  rest. An answer is kept for one site only, and can be forgotten again on the Site permissions
  page.
- Pages cannot open local files or start other programs unless a click or a key of yours caused
  it, and a program is started only after WebView2's own confirmation. A pop-up without a click
  is dropped. What a page may do is listed in [docs/security.md](docs/security.md).
- A page that stops working is loaded again; one that keeps failing is left to you. If the web
  engine itself stops, Habrow offers to restart and put your tabs back.
- Secure DNS (DNS over HTTPS): Cloudflare, Google, Quad9, AdGuard or a server of your own.
- "Clear cookies and cache" deletes the cookies, site storage and disk cache of a profile.
- Habrow itself has no accounts and no telemetry, and it asks WebView2 not to upload crash data.
  A log file on your own disk records event names and counts, never an address or anything you
  typed. WebView2 is a Microsoft component with data practices of its own; see
  [docs/privacy.md](docs/privacy.md).

### Ad blocker

- EasyList and EasyPrivacy, downloaded from easylist.to and refreshed every four days, plus your
  own rules in `custom.txt`.
- Each list can be switched off. The Ad blocker page of the settings shows how many ads and
  trackers were blocked and how many page elements were hidden.
- Blocking can be turned off for one site, for good or until Habrow starts again.
- Elements are hidden as a page changes, not only when it has loaded. A page cannot put its own
  text into a style sheet.

### Session and data

- Startup: open the new tab page, continue where you left off, or open specific pages.
- Tabs are saved while Habrow runs. With "Continue where you left off" chosen, the tabs that
  were open in windows that have since closed are put back at start, together in one window.
- Settings, history, bookmarks and permissions are small text files you can read. Every file is
  replaced in one step, so a crash cannot leave half of one.
- Tabs in the background that have not been used for five minutes are paused, unless they are
  loading or playing sound.

## Screenshots

Images are captured by `scripts/screenshot.ps1` and `scripts/features.ps1` on each CI run and
uploaded from there as the `screenshots` artifact. No images are kept in this repository.

## Requirements

- Windows 10 or Windows 11, 64-bit (x64).
- The Microsoft Edge WebView2 Runtime. Windows 11 has it; on Windows 10 download it from
  <https://developer.microsoft.com/microsoft-edge/webview2/>. If it is missing, Habrow says so
  and shows that address.

## Build from source

You need Rust (edition 2024), the Visual Studio Build Tools with the C++ workload, and the
WebView2 Runtime to run the result. Then:

```
cargo build --release
```

The browser is `target\release\habrow.exe`. The details, the tests and the installer are in
[docs/build.md](docs/build.md).

## Where data is stored

Everything Habrow keeps is in `%LOCALAPPDATA%\Habrow`. The environment variable
`HABROW_DATA_DIR` names another folder. Nothing in this list is uploaded by Habrow.

| File | What it holds |
| --- | --- |
| `settings.txt` | Search engine, theme, ad blocker on or off, pausing of background tabs, secure DNS, what opens at start |
| `history.txt` | Visited pages with their title and time, the newest 2000 |
| `bookmarks.txt` | The bookmarks tree |
| `permissions.txt` | The answers you gave to permission prompts, per site |
| `allow.txt` | The sites the ad blocker is turned off for |
| `downloads.txt` | Finished downloads, as file and address |
| `session-<pid>.txt` | What one window has open, written while it runs and read back at the next start |
| `log.txt` | Event names with counts, at most 256 KiB |
| `filters\` | The two filter lists, your `custom.txt`, which lists are on (`lists.txt`), the state of the last update (`status.txt`) and the compiled engine (`engine.bin`, `engine.stamp`) |
| `profile\` | The WebView2 profile: cookies, site storage and cache of normal windows |
| `shortcuts.txt` | The shortcuts of version 0.1.0. Read once to fill the bookmarks bar, then left alone |

Private windows write none of the history, session, download list, log, permission or
`allow.txt` files. Settings and bookmarks you change in a private window are saved.

## Keyboard shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+T | New tab |
| Ctrl+Shift+N | New private window |
| Ctrl+W | Close tab |
| Ctrl+Shift+T | Reopen closed tab |
| Ctrl+Tab | Next tab |
| Ctrl+Shift+Tab | Previous tab |
| Ctrl+L | Address bar |
| Ctrl+R or F5 | Reload |
| Ctrl+F5 or Ctrl+Shift+R | Reload without the cache |
| Alt+Left | Back |
| Alt+Right | Forward |
| Ctrl+J | Downloads |
| Ctrl+D | Bookmark this page |
| Ctrl+Shift+A | Ad blocker on/off for this site |
| Ctrl+H | History |
| Ctrl+M | Mute tab |
| F11 | Full screen |
| Ctrl+Shift+PageUp / PageDown | Move tab |
| Ctrl+Shift+Delete | Clear cookies and cache |
| Ctrl+Plus / Minus / 0 or Ctrl+scroll | Zoom |

The same list is on the Keyboard shortcuts page of the settings (`habrow://settings`).

## Status and limitations

Habrow is at version 0.2.0. It is built and tested on Windows in CI. Some parts, permission
prompts and crash recovery among them, are not exercised by any test;
[docs/testing.md](docs/testing.md) lists them.

Known limitations:

- Each window builds its own copy of the ad blocking engine, so many open windows use more
  memory.
- Tabs put back at start are loaded again from their address. The back and forward history of a
  tab, form entries and scroll positions are not kept.
- There are no browser extensions and no synchronisation between devices.

## Licence

No licence has been chosen yet. Until one is, all rights stay with the author.

## Contributing

Code conventions, the toolchain and how to run the tests are in
[docs/build.md](docs/build.md).
