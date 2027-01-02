//! One WebView2 per tab: creation, events and request blocking.

use std::{cell::RefCell, rc::Rc};

use browser_core::{
    adblock::{COLLECT_NAMES, OBSERVER_SCRIPT, apply_script, evaluated, evaluation},
    logging::{Event, Level},
    navigation,
    permissions::Kind,
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{Foundation::HWND, System::Com::IStream},
    core::{BOOL, HSTRING, Interface, PWSTR, Result, w},
};

use crate::ui;

/// Page facts the request filter needs, kept apart from the UI state so the
/// hot path never contends with it.
#[derive(Default)]
pub struct Page {
    /// URL of the current top-level page.
    pub url: String,
    /// Target of the latest top-level navigation.
    pub target: String,
    /// The address the user just submitted from the address bar, until the navigation
    /// it starts begins. It is the only way a local file is opened.
    pub typed: Option<String>,
    /// The next navigation was started by the browser itself (reload, back, forward), so it
    /// may return to a local file the user opened on purpose.
    pub ours: bool,
    /// Whether the navigation under way was started by the user.
    pub user: bool,
    /// Names the page has posted since it started loading; bounded, for a page may post freely.
    pub messages: u32,
    pub blocked: u32,
}

/// Notes that the user gave `url` to the address bar. Call it right before `Navigate`
/// with the same address.
pub fn note_typed(page: &Rc<RefCell<Page>>, url: &str) {
    page.borrow_mut().typed = Some(url.to_string());
}

pub fn create_environment(data_dir: &str) -> Result<()> {
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|result, env| {
        match (result, env) {
            (Ok(()), Some(env)) => ui::environment_ready(env),
            (result, _) => ui::webview_failed(result.err()),
        }
        Ok(())
    }));
    // A privacy browser does not sign the user into sites with their Windows account.
    // Without the options, WebView2 keeps whatever its own defaults are.
    let options = CoreWebView2EnvironmentOptions::default();
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let options = unsafe {
        // Nor upload crash data, nor run browser extensions that Habrow has no way to
        // manage. Those two are best effort: the runtime may be older than them.
        options.SetAllowSingleSignOnUsingOSPrimaryAccount(false).ok().map(|()| options).inspect(|options| {
            if let Ok(more) = options.cast::<ICoreWebView2EnvironmentOptions3>() {
                let _ = more.SetIsCustomCrashReportingEnabled(true);
            }
            if let Ok(more) = options.cast::<ICoreWebView2EnvironmentOptions6>() {
                let _ = more.SetAreBrowserExtensionsEnabled(false);
            }
        })
    };
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(None, &HSTRING::from(data_dir), options.as_ref(), &handler)
    }
}

/// With `private`, the page's cookies and storage are kept in memory only.
pub fn create_controller(
    env: &ICoreWebView2Environment,
    parent: HWND,
    tab: u64,
    private: bool,
) -> Result<()> {
    let handler =
        CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            match (result, controller) {
                (Ok(()), Some(controller)) => ui::controller_ready(tab, controller),
                (result, _) => ui::webview_failed(result.err()),
            }
            Ok(())
        }));
    start_controller(env, parent, private, &handler)
}

fn start_controller(
    env: &ICoreWebView2Environment,
    parent: HWND,
    private: bool,
    handler: &ICoreWebView2CreateCoreWebView2ControllerCompletedHandler,
) -> Result<()> {
    unsafe {
        if !private {
            return env.CreateCoreWebView2Controller(parent, handler);
        }
        // Errors are reported, never answered with a normal profile instead.
        let env = env.cast::<ICoreWebView2Environment10>()?;
        let options = env.CreateCoreWebView2ControllerOptions()?;
        options.SetIsInPrivateModeEnabled(true)?;
        env.CreateCoreWebView2ControllerWithOptions(parent, &options, handler)
    }
}

/// Deletes cookies, site storage and the disk cache of the normal or the private
/// profile. The profile is only reachable through a view, so one is made for
/// this and closed afterwards. `done` is told whether it worked.
pub fn clear_site_data(
    env: &ICoreWebView2Environment,
    parent: HWND,
    private: bool,
    done: impl Fn(bool) + Clone + 'static,
) {
    let report = done.clone();
    let handler =
        CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            let (Ok(()), Some(controller)) = (result, controller) else {
                report(false);
                return Ok(());
            };
            if clear_profile(&controller, report.clone()).is_err() {
                let _ = unsafe { controller.Close() };
                report(false);
            }
            Ok(())
        }));
    if start_controller(env, parent, private, &handler).is_err() {
        done(false);
    }
}

fn clear_profile(controller: &ICoreWebView2Controller, done: impl Fn(bool) + 'static) -> Result<()> {
    unsafe {
        controller.SetIsVisible(false)?;
        let view = controller.CoreWebView2()?.cast::<ICoreWebView2_13>()?;
        let profile = view.Profile()?.cast::<ICoreWebView2Profile2>()?;
        let owner = controller.clone();
        let handler = ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
            let _ = owner.Close();
            done(result.is_ok());
            Ok(())
        }));
        profile.ClearBrowsingData(
            COREWEBVIEW2_BROWSING_DATA_KINDS(
                COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0,
            ),
            &handler,
        )
    }
}

/// Runs `script` in the page and hands its value to `then`. Never use
/// `ExecuteScript` for this; see `adblock::evaluation`.
fn run_script(view: &ICoreWebView2, script: &str, then: impl FnOnce(String) + 'static) {
    let done = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, answer| {
        if result.is_ok() {
            then(evaluated(&answer));
        }
        Ok(())
    }));
    let parameters = HSTRING::from(evaluation(script));
    let _ = unsafe { view.CallDevToolsProtocolMethod(w!("Runtime.evaluate"), &parameters, &done) };
}

/// Hides what the filter lists say to hide on the current page. Rules for the
/// site are added `first`; generic ones depend on the names the page uses, so
/// this runs again when the page has finished loading.
fn hide_ads(view: &ICoreWebView2, first: bool) {
    let url = text(|v| unsafe { view.Source(v) });
    let Some(cosmetic) = ui::cosmetic(&url) else { return };
    if first && !cosmetic.css.is_empty() {
        ui::adblock::note_hidden(cosmetic.rule_count());
        run_script(view, &apply_script(&cosmetic.css), |_| ());
    }
    let page = view.clone();
    run_script(view, COLLECT_NAMES, move |names| {
        // The tab may have moved on while the page was answering.
        if text(|v| unsafe { page.Source(v) }) == url {
            let css = ui::adblock::hidden_css(&cosmetic, &names, first);
            if !css.is_empty() {
                run_script(&page, &apply_script(&css), |_| ());
            }
            // From now on the page itself reports the names that appear.
            if cosmetic.is_generic() {
                run_script(&page, OBSERVER_SCRIPT, |_| ());
            }
        }
    });
}

/// Most messages with class and id names a page may post while it loads.
const MAX_MESSAGES: u32 = 50;

/// Marks the next navigation of the page as started by the browser itself: a reload, back or
/// forward, which may return to a local file the user opened on purpose.
pub fn ours(page: &Rc<RefCell<Page>>) {
    page.borrow_mut().ours = true;
}

/// Reads a string that WebView2 allocates for the caller.
pub(crate) fn text(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut value = PWSTR::null();
    match get(&mut value) {
        Ok(()) => take_pwstr(value),
        Err(_) => String::new(),
    }
}

pub(crate) fn flag(get: impl FnOnce(*mut BOOL) -> Result<()>) -> bool {
    let mut value = BOOL::default();
    get(&mut value).is_ok() && value.as_bool()
}

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

/// The fixed name of a WebView2 permission kind, as `permissions::Kind` spells it.
/// Anything newer than this version is unknown, and is asked about as such.
pub(crate) const fn permission_kind(kind: COREWEBVIEW2_PERMISSION_KIND) -> &'static str {
    match kind {
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => Kind::Microphone.name(),
        COREWEBVIEW2_PERMISSION_KIND_CAMERA => Kind::Camera.name(),
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => Kind::Geolocation.name(),
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => Kind::Notifications.name(),
        COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS => Kind::OtherSensors.name(),
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => Kind::ClipboardRead.name(),
        COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS => Kind::AutomaticDownloads.name(),
        COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE => Kind::FileSystem.name(),
        COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS => Kind::LocalFonts.name(),
        COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES => Kind::MidiSystemExclusive.name(),
        COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT => Kind::WindowManagement.name(),
        COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY => Kind::Autoplay.name(),
        _ => Kind::Unknown.name(),
    }
}

fn resource_type(context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    match context {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "sub_frame",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xhr",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
        _ => "other",
    }
}

fn filter_request(
    env: &ICoreWebView2Environment,
    page: &RefCell<Page>,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
) -> Result<()> {
    unsafe {
        let request = args.Request()?;
        let url = text(|v| request.Uri(v));
        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
        args.ResourceContext(&mut context)?;
        let mut page = page.borrow_mut();
        // Never block the page the user is navigating to.
        if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
            && without_fragment(&url) == without_fragment(&page.target)
        {
            return Ok(());
        }
        let method = text(|v| request.Method(v));
        // Absent on many requests: the page itself is then the source.
        let referer = text(|v| request.Headers()?.GetHeader(w!("Referer"), v));
        let source = if referer.is_empty() { &page.url } else { &referer };
        if ui::should_block(&url, source, &page.url, resource_type(context), &method) {
            let response = env.CreateWebResourceResponse(None::<&IStream>, 403, w!("Blocked"), w!(""))?;
            args.SetResponse(&response)?;
            page.blocked += 1;
        }
    }
    Ok(())
}

/// Registers every handler. Must run before the first navigation.
/// Handlers are released by `ICoreWebView2Controller::Close`.
pub fn attach(
    env: &ICoreWebView2Environment,
    controller: &ICoreWebView2Controller,
    tab: u64,
    page: Rc<RefCell<Page>>,
) -> Result<ICoreWebView2> {
    let mut token = 0;
    unsafe {
        let view = controller.CoreWebView2()?;

        view.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        let (env, state) = (env.clone(), page.clone());
        view.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| match args {
                Some(args) => filter_request(&env, &state, &args),
                None => Ok(()),
            })),
            &mut token,
        )?;

        let state = page.clone();
        view.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let uri = text(|v| args.Uri(v));
                    let (typed, ours) = {
                        let mut page = state.borrow_mut();
                        // Only the navigation the user asked for counts as typed.
                        let typed =
                            page.typed.take().is_some_and(|t| without_fragment(&t) == without_fragment(&uri));
                        (typed, std::mem::take(&mut page.ours))
                    };
                    let typed = typed || ours;
                    {
                        let mut page = state.borrow_mut();
                        page.user = typed || flag(|v| args.IsUserInitiated(v));
                        page.messages = 0;
                    }
                    if navigation::check(&uri, typed) == navigation::Verdict::Cancel {
                        args.SetCancel(true)?;
                        if navigation::is_local_file(&uri) {
                            ui::log::write(Level::Warn, Event::LocalFileBlocked);
                        }
                        return Ok(());
                    }
                    let mut page = state.borrow_mut();
                    page.target = uri;
                    page.blocked = 0;
                    drop(page);
                    ui::set_loading(tab, true);
                }
                Ok(())
            })),
            &mut token,
        )?;

        view.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |view, args| {
                if let Some(view) = view {
                    hide_ads(&view, false);
                }
                ui::set_loading(tab, false);
                if args.is_some_and(|args| flag(|v| args.IsSuccess(v))) {
                    ui::visited(tab);
                }
                Ok(())
            })),
            &mut token,
        )?;

        if let Ok(view) = view.cast::<ICoreWebView2_2>() {
            view.add_DOMContentLoaded(
                &DOMContentLoadedEventHandler::create(Box::new(|view, _| {
                    if let Some(view) = view {
                        hide_ads(&view, true);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        let state = page.clone();
        view.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |view, _| {
                if let Some(view) = view {
                    state.borrow_mut().url = text(|v| view.Source(v));
                    ui::refresh();
                }
                Ok(())
            })),
            &mut token,
        )?;

        view.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |view, _| {
                if let Some(view) = view {
                    ui::set_title(tab, text(|v| view.DocumentTitle(v)));
                }
                Ok(())
            })),
            &mut token,
        )?;

        view.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |_, _| {
                ui::refresh();
                Ok(())
            })),
            &mut token,
        )?;

        view.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                // Popups without a click or key press are dropped.
                if flag(|v| args.IsUserInitiated(v)) && ui::opened_in_browser(&args) {
                    args.SetHandled(true)?;
                } else if flag(|v| args.IsUserInitiated(v)) {
                    ui::open_popup(args.clone(), args.GetDeferral()?);
                } else {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;

        view.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                ui::close_requested(tab);
                Ok(())
            })),
            &mut token,
        )?;

        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                {
                    let mut key = 0;
                    args.VirtualKey(&mut key)?;
                    if ui::shortcut(key as u16) {
                        args.SetHandled(true)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        controller.add_ZoomFactorChanged(
            &ZoomFactorChangedEventHandler::create(Box::new(move |controller, _| {
                if let Some(controller) = controller {
                    let mut zoom = 1.0;
                    controller.ZoomFactor(&mut zoom)?;
                    ui::zoom_changed(tab, zoom);
                }
                Ok(())
            })),
            &mut token,
        )?;

        if let Ok(view) = view.cast::<ICoreWebView2_8>() {
            view.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |view, _| {
                    let view = view.and_then(|v| v.cast::<ICoreWebView2_8>().ok());
                    if let Some(view) = view {
                        ui::set_audible(tab, flag(|v| view.IsDocumentPlayingAudio(v)));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        if let Ok(view) = view.cast::<ICoreWebView2_4>() {
            view.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let operation = args.DownloadOperation()?;
                    let path = text(|v| args.ResultFilePath(v));
                    let url = text(|v| operation.Uri(v));
                    // Files that can run code, and anything outside the Downloads folder,
                    // keep WebView2's panel and its warnings.
                    if ui::actions::takes_over(&path) {
                        args.SetHandled(true)?;
                    }
                    ui::download_started(operation, url, path);
                    Ok(())
                })),
                &mut token,
            )?;
        }

        if let Ok(view) = view.cast::<ICoreWebView2_15>() {
            view.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |view, _| {
                    let Some(view) = view.and_then(|v| v.cast::<ICoreWebView2_15>().ok()) else {
                        return Ok(());
                    };
                    let done = GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
                        ui::set_favicon(tab, result.ok().and(stream));
                        Ok(())
                    }));
                    view.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &done)
                })),
                &mut token,
            )?;
        }

        // The page asks for a permission. The prompt runs a message loop of its own, so it
        // is shown with nothing borrowed, and it answers and completes the request once.
        view.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let Ok(deferral) = args.GetDeferral() else {
                    // Without the deferral the answer has to be given at once, and is no.
                    return args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
                };
                ui::requested(tab, args, deferral);
                Ok(())
            })),
            &mut token,
        )?;

        // A page asks to start another program. Without a click or key of the user it may
        // not; with one, WebView2's own confirmation is left to ask.
        if let Ok(view) = view.cast::<ICoreWebView2_18>() {
            view.add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    if !flag(|v| args.IsUserInitiated(v)) {
                        args.SetCancel(true)?;
                        ui::log::write(Level::Warn, Event::ExternalProgramBlocked);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }

        // A renderer died: the page is reloaded or the user is asked. The engine itself
        // dying ends every page. Other processes are started again by WebView2 itself.
        view.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                args.ProcessFailedKind(&mut kind)?;
                // A frame of the page may have a renderer of its own. Its death is nothing the
                // page must be reloaded for, so only a failure of the page itself counts.
                // Anything that cannot be read counts as the page itself.
                let page_itself = args
                    .cast::<ICoreWebView2ProcessFailedEventArgs2>()
                    .ok()
                    .and_then(|args| args.FrameInfosForFailedProcess().ok())
                    .and_then(|frames| frames.GetIterator().ok())
                    .and_then(|frames| {
                        let mut more = BOOL::default();
                        frames.MoveNext(&mut more).ok()?;
                        Some(more.as_bool())
                    })
                    .is_none_or(|has_frames| !has_frames);
                match kind {
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED if page_itself => {
                        ui::process_failed(tab)
                    }
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                        ui::log::write(Level::Warn, Event::ProcessFailed)
                    }
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => ui::engine_failed(),
                    _ => ui::log::write(Level::Warn, Event::ProcessFailed),
                }
                Ok(())
            })),
            &mut token,
        )?;

        // A page that fills the window hides the toolbar.
        view.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |view, _| {
                if let Some(view) = view {
                    ui::set_fullscreen(tab, flag(|v| view.ContainsFullScreenElement(v)));
                }
                Ok(())
            })),
            &mut token,
        )?;

        // A page that loaded well is given the benefit of the doubt again.
        let state = page.clone();
        view.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                if args.is_some_and(|args| flag(|v| args.IsSuccess(v))) {
                    ui::navigated(tab, state.borrow().user);
                }
                Ok(())
            })),
            &mut token,
        )?;

        // The status bar is ours; WebView2's own would overlap the page.
        let settings = view.Settings()?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetIsZoomControlEnabled(true)?;
        // Pages may post one thing: the class and id names that appear after loading, for the
        // generic hiding rules. The handler takes that and nothing else, and only a bounded
        // number of messages per page: a page may post as fast as it likes.
        let state = page.clone();
        settings.SetIsWebMessageEnabled(true)?;
        view.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |view, args| {
                let (Some(view), Some(args)) = (view, args) else { return Ok(()) };
                let allowed = {
                    let mut page = state.borrow_mut();
                    page.messages += 1;
                    page.messages <= MAX_MESSAGES
                };
                let mut json = PWSTR::null();
                if allowed && args.WebMessageAsJson(&mut json).is_ok() {
                    let source = text(|v| view.Source(v));
                    let css = ui::adblock::live_css(&source, &take_pwstr(json));
                    if !css.is_empty() {
                        run_script(&view, &apply_script(&css), |_| ());
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        Ok(view)
    }
}

/// Asks WebView2 to pause a hidden page. Pages playing sound are left alone.
/// Returns false if it should be asked again later.
pub fn try_suspend(view: &ICoreWebView2) -> bool {
    unsafe {
        if view.cast::<ICoreWebView2_8>().is_ok_and(|v| flag(|f| v.IsDocumentPlayingAudio(f))) {
            return false;
        }
        let done = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
        view.cast::<ICoreWebView2_3>().and_then(|v| v.TrySuspend(&done)).is_ok()
    }
}

pub fn set_muted(view: &ICoreWebView2, muted: bool) {
    if let Ok(view) = view.cast::<ICoreWebView2_8>() {
        let _ = unsafe { view.SetIsMuted(muted) };
    }
}

pub fn can_go(view: &ICoreWebView2) -> (bool, bool) {
    unsafe { (flag(|v| view.CanGoBack(v)), flag(|v| view.CanGoForward(v))) }
}
