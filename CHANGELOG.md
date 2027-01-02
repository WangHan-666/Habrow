# Changelog

All notable changes to Habrow are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.2.0] - Unreleased

### Added

- Habrow has its own icon.
- Downloads show the icon Windows has for each file, with buttons to open it, show it in its
  folder and delete it. A click opens the file; only programs are asked about first.
- Downloads show the kind of file, its size and where it came from, in the menu and on their page.
- "Force dark mode on this site" in the menu, kept per site.
- "Open this site as an app" in the menu: a window of its own and a desktop shortcut.
- Resting the mouse on a tab shows how much memory its page uses.
- Permission prompts. A page gets the camera, the microphone, the location, notifications, the
  clipboard, automatic downloads, sensors, fonts, MIDI devices, files, window control or autoplay
  only after an answer of "Allow once" or "Always allow on this site". An answer that is kept is
  for one site only, and the Site permissions page lists and forgets them.
- Crash recovery. A page whose renderer stopped is loaded again, at most twice a minute; then the
  user is asked to reload or close the tab. When the web engine itself stops, Habrow offers to
  restart and put the tabs back.
- Full screen: F11, and pages that ask for it.
- Session restore with a Startup page: open the new tab page, continue where you left off, or
  open specific pages. Each window writes its session while it runs, and a private window writes
  none.
- A bookmark manager with a bar and "Other bookmarks", folders, editing, import from and export
  to the HTML format of other browsers. It replaces the eight fixed shortcuts; the shortcuts of
  0.1.0 become the bar at the first start.
- History grouped by day ("Today", "Yesterday", then dates), a search, deleting single visits,
  and clearing the last hour or the last 24 hours.
- An Ad blocker page in the settings: counters for ads, trackers and hidden elements, a switch
  for each list, custom rules in a file the user edits, and turning blocking off for one site for
  good or until the next start.
- Live cosmetic filtering: elements that a page adds after it has loaded are hidden too.
- A Secure DNS page: DNS over HTTPS with Cloudflare, Google, Quad9, AdGuard or a server of the
  user's choice.
- A log file, `log.txt`, with event names and counts only. A private window writes nothing to it.
- Keyboard shortcuts for tabs, zoom, full screen, downloads, history, bookmarks and clearing site
  data. The list is on the Keyboard shortcuts page of the settings.

### Changed

- Download safety. Habrow opens a downloaded file itself only when it cannot run code and lies
  directly in the Downloads folder; everything else keeps WebView2's own panel and warnings.
  Files that may contain programs ask before they are opened, and names are shown without the
  characters that can hide an extension.
- Navigation and protocols. A page may only take its tab to web pages and to documents of its
  own. `javascript:`, `data:`, `vbscript:`, `shell:`, `search:`, `view-source:` and unknown
  schemes are cancelled. A page may start another program only after a click or a key, and
  WebView2 then asks for confirmation. A pop-up without a click is dropped.
- Files in the data directory are written in one step (a temporary file, then a rename), under a
  lock that all Habrow windows share.

### Fixed

- A cached ad blocking engine was used after a list had been downloaded again or switched on or
  off. It is now used only when it was built from exactly the lists on disk.
- The bookmarks bar that a private window makes from the old `shortcuts.txt` was written to the
  shared bookmarks file. It now stays in memory, and the window keeps it while it runs.
- A download that was still being written could be opened from the recent-downloads menu. Only a
  finished download opens now.

## [0.1.0]

First public snapshot.
