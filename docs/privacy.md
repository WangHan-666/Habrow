# Privacy

This page says what Habrow keeps on your computer, what leaves it, and who else is involved.
It describes the code in this repository.

## The short version

Habrow has no accounts and no telemetry. It does not check for updates, it does not upload
crash data, and it does not send anywhere what you type, the pages you visit or the files you
download. What it keeps is in one folder on your disk, in text files you can read and delete.

Four kinds of connection leave your computer:

1. The websites you open, and whatever those websites load themselves.
2. Searches, which go to the search engine you chose.
3. Downloads of the two filter lists, from `easylist.to`.
4. Names to look up, which go to the secure DNS provider if you chose one.

A fifth party is built in: pages are shown by Microsoft Edge WebView2, which is a Microsoft
component with data practices of its own. [WebView2](#webview2) says what Habrow sets and where
Microsoft describes the rest.

## What is stored on disk

Everything is in `%LOCALAPPDATA%\Habrow` (or the folder named by `HABROW_DATA_DIR`).
[architecture.md](architecture.md#data-files) lists every file with its format.

| File | What it holds |
| --- | --- |
| `history.txt` | The pages you visited, with their titles and times |
| `bookmarks.txt` | Your bookmarks |
| `downloads.txt` | The files you downloaded, with their addresses |
| `session-<pid>.txt` | The tabs each window had open |
| `permissions.txt` | The answers you gave to permission prompts |
| `allow.txt` | The sites you turned the ad blocker off for |
| `settings.txt` | Your settings, including the address of a custom DNS server if you gave one |
| `filters\custom.txt` | Your own filtering rules |
| `log.txt` | Event names and counts; see [The log file](#the-log-file) |
| `profile\` | Cookies, site storage and cache, kept by WebView2 |

None of these files is uploaded by Habrow. Each window is its own process, so they are shared
between windows through a lock, but never with another computer.

To remove what is stored, close Habrow and delete the folder, or delete single files:

- History: the History page (`Ctrl+H`) can clear all of it, the last hour or the last 24 hours,
  or one visit at a time.
- Cookies, site storage and cache: "Clear cookies and cache" in the menu
  (`Ctrl+Shift+Delete`).
- Permission answers: "Forget all permissions" on the Site permissions page.
- The tab sessions: deleted at the next start, after the tabs have been put back if you chose
  "Continue where you left off".

## The log file

`log.txt` is for finding out what went wrong. Every window writes to the same file and it is not
deleted at exit, so it has to be safe to keep. The rule is stated at the top of
`core/src/logging.rs`:

> Every window writes to the same file and it outlives the session, so it holds event names and
> coarse facts only: never an address, a search, a page title, a file name or anything typed. A
> new kind of event is a new variant of `Event`, which is how nothing free-form reaches the disk.

The log can therefore contain: the time of an event, its level, the name of the event, and the
few fields an event has. Those fields are counts and switches (how many tabs were put back, how
many filter lists were refreshed, whether a page was reloaded), the kind of a permission that was
asked for and whether it was allowed, and the fixed name of a file that could not be written.
An I/O error is named by its kind (`not_found`, `permission_denied`, ...), never by its message,
because a message can contain a path.

The log cannot contain: an address, a page title, a search, the name of a downloaded file,
anything typed, a process number or a path. The file is cut to its last lines once it passes
256 KiB, so it does not grow without end. A private window writes nothing to it.

## What leaves the machine

### Websites

A page is loaded by WebView2 as any browser loads it: the site sees the request, and anything
the page itself loads goes to wherever the page sends it. Habrow blocks requests that the filter
lists match and cancels navigations that are not web pages; it does not otherwise change what a
site can learn from a request. Suggestions under the address bar come only from your history and
bookmarks bar; nothing typed there leaves the computer until you press Enter.

### Filter lists

With the Ad blocker on, a filter list is downloaded again from `easylist.to` when the copy on
disk is four days old or more. It is a plain download of a text file (`easylist.txt` and
`easyprivacy.txt`), made by Windows. Habrow adds nothing to the request. The request does not
carry your history, settings or anything else from the data folder. With all lists switched off,
nothing is downloaded.

### Searches

What you type in the address bar or the new tab page and do not resolve to an address is sent to
the search engine chosen on the Search engine page: DuckDuckGo (the default), Google or Bing.
The engine's own privacy policy applies from there.

### Secure DNS

By default, names are looked up through the system's resolver. On the Secure DNS page you can
choose Cloudflare, Google, Quad9, AdGuard or a server of your own. The choice is written into the
WebView2 profile and takes effect after a restart. From then on the names of the sites you open
are sent to that provider over HTTPS, so it sees them, while the network between you and the
provider does not. If the provider cannot be reached, sites do not load. The address of a custom
server is kept in `settings.txt`.

## WebView2

Pages are not drawn by Habrow. They are shown by Microsoft Edge WebView2, a runtime from
Microsoft that is installed on your computer and updated by Microsoft, not by Habrow.

When Habrow creates the WebView2 environment (`create_environment` in `app/src/web.rs`), it sets
three options. Without them, WebView2 keeps whatever its own defaults are.

| Option | What it does |
| --- | --- |
| `AllowSingleSignOnUsingOSPrimaryAccount` = false | Websites are not signed into with your Windows account. |
| `IsCustomCrashReportingEnabled` = true | Crash data of WebView2 is not sent to Microsoft's crash endpoint. |
| `AreBrowserExtensionsEnabled` = false | Browser extensions cannot run. Habrow has no way to manage them. |

The second and third options exist only in newer versions of the runtime. On an older one the
calls fail and are skipped, and the runtime's defaults apply.

Everything else is WebView2's own behaviour. Microsoft describes it in
[Data and privacy in WebView2](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy).
According to that page, WebView2 collects diagnostic data that it needs to stay secure and up to
date, whatever the Windows diagnostic setting is, and it names Microsoft Defender SmartScreen
among the features that collect and send information to Microsoft. Habrow does not switch
SmartScreen off. WebView2 is governed by Microsoft's terms, not by this document.

## Private windows

A private window (`Ctrl+Shift+N`) is marked "(Private)" in its title bar. In it:

- Pages are shown in WebView2's private mode, which keeps cookies and site storage in memory.
  They are gone when the window closes.
- Nothing is written to `history.txt`, `downloads.txt`, `log.txt`, `allow.txt` or a session file.
  Sites you turned the ad blocker off for, and permission answers, last until the window closes.
- The window starts empty. It does not put back the tabs of normal windows, and it never does so
  at start.
- A normal tab cannot be moved into it.

A private window is not a new profile:

- It reads your settings and your bookmarks, like a normal window does.
- Settings and bookmarks you change in it are saved, like in any window.
- Files you download stay on disk.
- Websites, your network provider and the search engine still see the connection, as with any
  browser. Private means Habrow keeps no record, not that the site does not know you are there.

## Permissions

A page gets nothing sensitive without an answer from you. The prompt offers "Allow once",
"Always allow on this site" and "Block". Enter presses "Allow once" only when the request
followed your click or key press; otherwise Enter and Escape both block. A request in a tab that
is not being shown, or in a minimised window, is refused rather than guessed at.

"Always allow on this site" keeps the answer in `permissions.txt` for that one site (the scheme,
the host and the port, so `example.com` and `shop.example.com` are two sites). The Site
permissions page lists the sites with saved answers and forgets them, one site or all at once. Autoplay and automatic downloads are marked as low risk in the prompt; they
are asked about like the others until you save an answer.

## Summary

| | Normal window | Private window |
| --- | --- | --- |
| History | kept | not kept |
| Session file | written | not written |
| Download list | kept | not kept |
| Log | written | not written |
| Permission answers | kept per site | until the window closes |
| Ad blocker exceptions | kept per site | until the window closes |
| Settings and bookmarks you change | saved | saved |
| Downloaded files | stay on disk | stay on disk |
| Cookies and site storage | in `profile\` | in memory |
