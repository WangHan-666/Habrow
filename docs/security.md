# Security

This page describes what Habrow tries to protect you from, how it does it, and what it does not
try to do. Habrow makes no claim of an audit or a certification. Which of the controls below
have been exercised, and on what machine, is stated in [testing.md](testing.md).

## Threat model

The browser sits between two sides it does not control. On one side is web content: pages written
by anyone, running scripts that anyone wrote. On the other side is your computer: your files, your
programs, your camera and microphone, and the files in which Habrow itself keeps what it knows
about you. The job of the browser is to keep the first side from reaching the second without your
decision.

**What Habrow defends against**

- *Web content reaching native code.* Every page runs inside WebView2, which is a separate
  engine with its own sandbox. The native code of Habrow (Win32 and COM, in Rust) talks to the
  page only through a small number of channels, and it treats everything that comes through them
  as untrusted. The one channel where a page sends text to Habrow of its own accord is validated
  before anything is done with it.
- *Web content opening local files.* A page cannot take its tab to a `file:` address. Only an
  address you typed opens a local file.
- *Web content starting other programs.* A page cannot launch another program on your computer
  without a click or key of yours, and the program's launch then asks for confirmation.
- *Web content using sensitive devices without consent.* The camera, the microphone, the
  location and everything else are asked for, one site at a time, and the careful answer is the
  default.
- *Web content steering the browser.* Pages may only navigate within web pages and their own
  documents. Pop-ups need a click. A page cannot close a tab it did not open.
- *Files in the data folder.* Every file Habrow reads is treated as untrusted input, because a
  program running under your account can change it. Damaged lines are dropped, never guessed at,
  and files that could steer the browser at start (sessions, startup pages, bookmarks, moved
  tabs) accept web addresses only.
- *Other programs talking to Habrow's window.* Another program can send the messages Windows
  lets any program send. The one that carries a tab between windows is checked before it is
  believed.
- *A file that runs code.* A downloaded file that Windows would run or install is never opened by
  Habrow itself, and a name cannot hide its real extension.
- *A page that keeps crashing.* Recovery has a limit, so that a page cannot keep the browser busy
  for good.
- *A dialog answered by accident.* A dialog ignores input for a short moment after it appears,
  and Enter never chooses the less careful answer unless you asked for the request.

**What Habrow does not defend against**

- *Malware on your machine.* A program running under your Windows account can read, change or
  delete everything in `%LOCALAPPDATA%\Habrow`, replace the files, and send messages to the
  window. The data folder is not encrypted. The checks on incoming messages and files stop
  accidents and a forged tab of the wrong kind; they do not stop a program that already runs as
  you.
- *A compromised WebView2 runtime.* Habrow's security rests on WebView2's. If the engine is
  compromised from inside a page, the page is inside WebView2's sandbox with whatever that
  sandbox allows, and nothing in Habrow adds to that boundary.
- *Physical access* to an unlocked computer, or someone who has your Windows account.
- *The content of pages themselves.* Phishing, misleading text and scams are on the page and in
  your hands. Habrow shows whether a page is encrypted and leaves Microsoft Defender SmartScreen
  at its default.
- *A network that watches you.* Habrow can encrypt name lookups (secure DNS) and shows when a
  page is not encrypted; the content of the connection is the website's responsibility.

## The controls

### Navigation allow-list

`core/src/navigation.rs` (`check`), used in `app/src/web.rs` on every `NavigationStarting`.

A page may take its tab to `http:`, `https:`, its own `blob:` and `filesystem:` documents, and
`about:blank` and `about:srcdoc`. Everything else is cancelled: `javascript:`, `data:`,
`vbscript:`, `shell:`, `search:`, `view-source:`, other programs' schemes and anything unknown.
Leading whitespace and control characters are ignored the way browsers ignore them; a control
character inside what would be a scheme keeps it from matching an allowed one.

What you type in the address bar goes through `core/src/omnibox.rs` first: input with a scheme
other than `http`, `https`, `file` and `about` is searched, never executed, `javascript:` and
`data:` included.

### The typed-address rule for `file:`

`app/src/web.rs` (`Page::typed`, `note_typed`, `ours`), `app/src/ui/tabs.rs` (`App::navigate`).

The check in `navigation::check` lets a `file:` address through only when it was typed. "Typed"
means: you gave the address to the address bar (`App::navigate` notes it right before the
navigation), an address on the command line (`controller_ready` notes it), or the browser itself
went back, forward or reloaded (`ours` marks the navigation, so that a page you opened on purpose
can be returned to). The note is used up by the one navigation it names; a page that sends the
tab to a local file later does not get it. Such an attempt is cancelled and written to the log
as `local_file_blocked`.

### External programs

`app/src/web.rs` (`add_LaunchingExternalUriScheme`).

A page that asks to open an address of another program's scheme (`mailto:`, and whatever else is
registered on the machine) is stopped unless a click or a key of yours caused the request; the
attempt is logged as `external_program_blocked`. With a click or a key, WebView2's own
confirmation is left to ask you. The event needs a WebView2 runtime that has it; on an older one
Habrow cannot add this check and WebView2's own behaviour is the only guard.

### Pop-ups and closing tabs

`app/src/web.rs` (`add_NewWindowRequested`, `add_WindowCloseRequested`), `app/src/ui/mod.rs`
(`open_popup`, `close_requested`).

A pop-up requested without a click or a key is dropped. One requested with opens in a new tab,
marked as opened by a script. `window.close` closes only such a tab; any other tab stays, because
otherwise a page could make it disappear.

### Permissions

`core/src/permissions.rs`, `app/src/ui/permissions.rs`, `app/src/web.rs`
(`add_PermissionRequested`, `permission_kind`).

Nothing sensitive is allowed without your answer. A request is answered with a saved answer for
its site, or with a prompt; it is refused without a prompt when the tab is not being shown or the
window is minimised, and refused at once when WebView2 gives no deferral to wait for an answer.
A kind of permission this version does not know is asked about as "a feature Habrow does not
know" and never remembered. In the prompt, Enter presses "Allow once" only when the request
followed your click or key press and no key or mouse button is still held; otherwise Enter and
Escape both press "Block". Only "Always allow on this site" changes what is saved, and it saves
for one site: the scheme, the host and the port. A site is spelled as the address spells it (the
host in ASCII), so a look-alike domain is shown as it was typed.

### Downloads

`core/src/downloads.rs`, `app/src/ui/actions.rs` (`takes_over`, `download_action`,
`confirm_open_file`), `app/src/web.rs` (`add_DownloadStarting`).

Every download is made by WebView2. Habrow takes a download away from WebView2's own panel only
when the file cannot run code (`classify` says `Safe` or `Caution`) *and* it lies directly in
your Downloads folder (`in_folder`; `Downloads2` or a subfolder does not count). Everything else
keeps WebView2's panel and its warnings. A finished download opens on a click. A file that
Windows runs or installs (`Dangerous`, 88 extensions, disk images included) is opened only after
"Yes" in a message box whose default answer is "No", and Windows may then ask as well; other
files, archives among them, open at once. Deleting a download moves the file to the Recycle Bin,
and where there is none Windows asks first. The classification
looks at the file name only, ignores trailing dots and spaces as Windows does, and is not fooled
by a right-to-left mark or a Cyrillic letter in the extension; names are shown with such
characters removed (`display_name`). A download that is still being written cannot be opened
from the recent-downloads menu. Two events reach the log: `download_dangerous` and
`download_opened_after_warning`.

### Crash recovery

`core/src/recovery.rs`, `app/src/ui/media.rs`.

When the renderer of a page dies, the page is loaded again, at most twice inside sixty seconds.
Only the address the tab shows is loaded, and only if a page would be allowed to go there by
itself; nothing else is re-run. Beyond the limit, or in a tab that is being shown, the user
decides between "Reload page" and "Close tab"; an unseen tab is titled "Page crashed". When the
web engine itself dies, the window offers to restart Habrow. The session is written first, and
the new process is started with `--restart-of=<pid>` so that it reads that one session file and
no other. A private window restarts empty, without a file. A page that sends itself somewhere
between failures does not reset the count; only a navigation you started does.

### `WM_COPYDATA` between windows

`app/src/ui/drag.rs` (`receive`, `send`), `core/src/tabs.rs` (`can_move`, `unpack_tab`).

A tab dragged onto another window is handed over with `WM_COPYDATA`. Any program can send that
message to a Habrow window, so the receiver believes it only after checking: a fixed marker in
`dwData`, a length of 1 to 32 769 bytes, a non-null pointer, valid UTF-8, a first byte that says
whether the tab is private, which must equal the kind of the receiving window, and an address
that passes `can_move`: empty (the new tab page) or a web page, at most 32 KiB, without control
characters. Anything else is ignored. The tab is not opened inside the message handler but on a
message posted afterwards, because WebView2 must not be called while another process waits.

### Messages from the page

`core/src/adblock.rs` (`names_from_report`, `kept`, `apply_script`, `OBSERVER_SCRIPT`,
`COLLECT_NAMES`), `app/src/web.rs` (`add_WebMessageReceived`, `MAX_MESSAGES`).

The generic hiding rules of the filter lists depend on the class and id names a page uses. Two
scripts collect those names and the page posts them to Habrow. The page writes that text, so
`names_from_report` accepts it only as an object whose `c` and `i` are arrays of strings and
nothing else, with at most 20 000 names in all and at most 1 MiB in size; the same object sent
as a string is accepted too, which is how WebView2 hands over a string message. The names are
then only used to look up rules: a rule is returned for a name only if a list has one that starts
with it, so the page cannot put its own text into a style sheet. Selectors that a list could abuse
(those with a brace, `<` or a comment marker) are dropped, and every rule is written on its own
so that one the browser rejects does not take the others with it. The rules go into a constructed
style sheet (`CSSStyleSheet`), not into a `<style>` element. Habrow accepts at most 50 such
messages per page. The collector script reads only `id` and `class` attributes, no text, and the
observer stops by itself after a minute or 20 messages.

### Files in the data folder

`core/src/session.rs`, `core/src/settings.rs` (`is_page_url`, `is_dns_template`),
`core/src/bookmarks.rs` (`is_web`, `parse`, `from_html`), `core/src/permissions.rs` (`Store::parse`),
`core/src/rules.rs`, `app/src/filters.rs`, `app/src/ui/store.rs`.

The data folder is input like any other. Rules that keep it from steering the browser: a session
file is read only with its header line, and a tab is restored only if its address is a web page;
a startup page must be a web address that names a host; a bookmark must be a web address; a
custom DNS server must be an `https` address; a saved permission answer must be in the form the
browser itself writes. Files are capped when read (the filter lists at 16 MiB, the custom rules at
2 MiB, an imported bookmark file at 16 MiB, the small settings files at 64 KiB, the cached engine
at 256 MiB). Files are replaced in one step, by writing a temporary file and renaming it, so
that a crash cannot leave half of one. The files that Habrow's windows share are read and
written under a lock shared by all of them, so that no window reads half of a file.

History, the download list, permissions and the log are read, changed and written back within
one turn of that lock, so that no window undoes another's change to them. The bookmarks file,
the list of ad blocker exceptions and the settings file are written whole instead. Before it
changes the bookmarks or the exceptions, a window reads the file again, so that a change made
in another window before that is kept; the settings are taken in when a window is activated.
Two changes made at the very same instant can still lose one of them. A filter list download
replaces the old copy only if it looks like a filter list, and the engine cache is trusted only
when a stamp shows it was built from exactly the lists on disk.

### Dialogs

`app/src/ui/dialog.rs`.

A dialog does nothing with a click or key during the first 400 ms, so that a press meant for the
page a moment earlier cannot answer a question nobody has read. The careful button is the default
unless the request came from the user. A dialog runs its own message loop, so it is shown only
while no part of the window's state is borrowed (see
[architecture.md](architecture.md#nothing-borrowed-across-a-dialog)); that is what keeps a window
responsive and a command from acting on state it has not read.

### Private windows

`app/src/web.rs` (`start_controller`), `app/src/ui/mod.rs` (`run`), and the `private` checks in
`ui/session.rs`, `ui/actions.rs`, `ui/permissions.rs`, `ui/commands.rs`, `ui/log.rs`.

A private window asks WebView2 for a controller in private mode. If that fails, the error is
reported; Habrow never opens a normal page in its place. A private window writes no history,
session, download list, log or site exception, and keeps permission answers in memory. See
[privacy.md](privacy.md#private-windows).

### WebView2 environment options

`app/src/web.rs` (`create_environment`).

Signing into sites with the Windows account is switched off, browser extensions are switched off,
and WebView2's own crash reporting is replaced so that crash data is not uploaded. The last two
are skipped on a runtime too old to know them.

### The log

`core/src/logging.rs`, `app/src/ui/log.rs`.

The log holds event names and counts only. It cannot hold an address, a title, a file name or
anything typed, so it cannot become a record of what you did. See
[privacy.md](privacy.md#the-log-file).

## Reporting an issue

If you find a way for a web page, a file in the data folder or another program to do something
this page says it cannot do, please do not open a public issue. Open a private security advisory
on the repository instead, and describe the steps, the version of Habrow (the About page of the
settings shows it) and, if you can find it, the version of the Microsoft Edge WebView2 Runtime
that is installed.
