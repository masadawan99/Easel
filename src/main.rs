use cef::*;
use easel::{fonts, is_file, route, Route, Session, GPU, HOME};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    process::Command,
};

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME required"))
}
fn profile() -> PathBuf {
    home().join(".local/share/easel")
}
fn session_file() -> PathBuf {
    profile().join("tabs.json")
}

fn main() {
    api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    let main = args.as_main_args();
    let null = std::ptr::null_mut();
    let code = execute_process(Some(main), None, null);
    if code >= 0 {
        std::process::exit(code);
    }
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(profile())
        .expect("create profile");
    let root = profile().canonicalize().unwrap();
    let settings = Settings {
        no_sandbox: 0,
        root_cache_path: CefString::from(root.to_str().unwrap()),
        cache_path: CefString::from(root.join("Default").to_str().unwrap()),
        persist_session_cookies: 1,
        // Figma may skip font-agent discovery for a Linux UA.
        user_agent: CefString::from("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36"),
        ..Default::default()
    };
    if initialize(
        Some(main),
        Some(&settings),
        Some(&mut EaselApp::new()),
        null,
    ) == 1
    {
        run_message_loop();
        shutdown();
    } else {
        std::process::exit(get_exit_code());
    }
}

fn launch(mut args: impl Iterator<Item = String>) -> Option<String> {
    args.find_map(|arg| match arg.as_str() {
        "--diagnose" => Some(GPU.into()),
        _ => match route(&arg) {
            Route::Tab(url) => Some(url),
            _ => None,
        },
    })
}

wrap_app! {
    struct EaselApp;
    impl App {
        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> { Some(Startup::new()) }
        fn on_before_command_line_processing(&self, _kind: Option<&CefString>, line: Option<&mut CommandLine>) {
            if let Some(line) = line {
                // Only force Wayland where there is one; "auto" is not a platform name.
                if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                    line.append_switch_with_value(Some(&"ozone-platform".into()), Some(&"wayland".into()));
                }
                // Graphics defaults are left to Chromium: its OpenGL path is the one
                // known to work on Intel under Wayland. Forcing Vulkan is not safe there.
                line.append_switch(Some(&"enable-gpu-rasterization".into()));
            }
        }
    }
}

wrap_browser_process_handler! {
    struct Startup;
    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            fonts::start(home());
            window_create_top_level(Some(&mut Shell::new()));
            schedule(Action::Sweep, 30000);
        }
        fn on_already_running_app_relaunch(&self, line: Option<&mut CommandLine>, _dir: Option<&CefString>) -> i32 {
            let mut args = CefStringList::default();
            if let Some(line) = line {
                line.argv(Some(&mut args));
                if let Some(url) = launch(args.into_iter().skip(1)) { send(Action::Open(url)); }
            }
            send(Action::Raise);
            1
        }
    }
}

thread_local! {
    static UI: RefCell<Option<Desktop>> = const { RefCell::new(None) };
    static COUNT: Cell<usize> = const { Cell::new(0) };
    static CLOSING: Cell<bool> = const { Cell::new(false) };
    static POPUPS: RefCell<Vec<Browser>> = const { RefCell::new(Vec::new()) };
    static EXIT: Cell<bool> = const { Cell::new(false) };
}

fn maybe_quit() {
    if EXIT.with(Cell::get) && COUNT.with(Cell::get) == 0 {
        quit_message_loop();
    }
}

wrap_window_delegate! {
    struct Shell {}
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size { Size { width:1250,height:820 } }
    }
    impl PanelDelegate {}
    impl WindowDelegate {
        fn window_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
        // GNOME matches the dock icon to easel.desktop by this id.
        fn linux_window_properties(&self, _win: Option<&mut Window>, props: Option<&mut LinuxWindowProperties>) -> i32 {
            let Some(p) = props else { return 0 };
            p.wayland_app_id = "easel".into();
            p.wm_class_class = "easel".into();
            p.wm_class_name = "easel".into();
            1
        }
        fn on_window_created(&self, win: Option<&mut Window>) {
            let Some(win) = win else { return };
            let layout = win.set_to_box_layout(Some(&BoxLayoutSettings {
                horizontal:0, cross_axis_alignment:AxisAlignment::STRETCH, ..Default::default()
            })).unwrap();
            let bar = panel_create(None).unwrap();
            bar.set_to_box_layout(Some(&BoxLayoutSettings {
                horizontal:1, minimum_cross_axis_size:38, between_child_spacing:3,
                inside_border_horizontal_spacing:6, cross_axis_alignment:AxisAlignment::CENTER,
                ..Default::default()
            }));
            win.add_child_view(Some(&mut View::from(&bar)));
            let mut state = Session::load(&session_file());
            if let Some(url) = launch(std::env::args().skip(1)) { state.open(url); }
            let mut desk = Desktop { win:win.clone(), layout, bar, state, live:HashMap::new(), dropping:HashSet::new() };
            desk.show();
            UI.with(|u| *u.borrow_mut() = Some(desk));
            win.show();
        }
        fn can_close(&self, _win: Option<&mut Window>) -> i32 {
            CLOSING.with(|v| v.set(true));
            let hosts = UI.with(|u| u.try_borrow().ok().and_then(|d| d.as_ref().map(|d|
                d.live.values().filter_map(|v| v.browser()?.host()).collect::<Vec<_>>())));
            hosts.map_or(1, |v| // Ask every tab, not only up to the first one that needs time.
                v.iter().fold(true, |ok, h| (h.is_ready_to_be_closed()!=0 || h.try_close_browser()!=0) && ok) as i32)
        }
        fn on_window_destroyed(&self, _win: Option<&mut Window>) {
            EXIT.with(|v| v.set(true));
            UI.with(|u| { u.borrow_mut().take(); });
            let popups = POPUPS.with(|p| p.take());
            for b in popups { if let Some(h) = b.host() { h.close_browser(1); } }
            maybe_quit();
        }
    }
}

#[derive(Clone)]
enum Action {
    Open(String),
    Pick(usize),
    Shift(isize, bool),
    Close,
    Reopen,
    Remove(u64),
    Title(u64, String),
    Address(u64, String),
    Sweep,
    Raise,
    Full(Option<bool>),
    Zoom(i32),
    Reload,
}

wrap_task! {
    struct Event { action: Action }
    impl Task {
        fn execute(&self) {
            UI.with(|u| {
                if let Some(d) = u.borrow_mut().as_mut() { d.handle(self.action.clone()); }
            });
        }
    }
}
fn schedule(action: Action, delay: i64) {
    post_delayed_task(ThreadId::UI, Some(&mut Event::new(action)), delay);
}
fn send(action: Action) {
    schedule(action, 0);
}

wrap_button_delegate! {
    struct Click { action: Action }
    impl ViewDelegate {}
    impl ButtonDelegate {
        fn on_button_pressed(&self, _button: Option<&mut Button>) { send(self.action.clone()); }
    }
}

struct Desktop {
    win: Window,
    layout: BoxLayout,
    bar: Panel,
    state: Session,
    live: HashMap<u64, BrowserView>,
    dropping: HashSet<u64>,
}

fn memory_low() -> bool {
    let info = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    info.lines()
        .find_map(|l| {
            l.strip_prefix("MemAvailable:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
        .is_some_and(|kb| kb < 1500 * 1024)
}

impl Desktop {
    fn button(&self, label: &str, action: Action, active: bool) {
        let b = label_button_create(Some(&mut Click::new(action)), Some(&label.into())).unwrap();
        b.set_focusable(0);
        b.set_minimum_size(Some(&Size {
            width: 36,
            height: 30,
        }));
        b.set_enabled_text_colors(if active { 0xff0b57d0 } else { 0xff303030 });
        self.bar.add_child_view(Some(&mut View::from(&b)));
    }
    fn redraw(&self) {
        let s = &self.state;
        self.bar.remove_all_child_views();
        self.button(" + ", Action::Open(HOME.into()), false);
        self.button(" × ", Action::Close, false);
        self.button(" ‹ ", Action::Shift(-1, false), false);
        self.button(" › ", Action::Shift(1, false), false);
        let start = s
            .active
            .saturating_sub(3)
            .min(s.tabs.len().saturating_sub(7));
        for (i, t) in s.tabs.iter().enumerate().skip(start).take(7) {
            let text: String = t.title.chars().take(14).collect();
            self.button(
                &format!(" {}{}  {} ", if s.active == i { "● " } else { "" }, i + 1, text),
                Action::Pick(i),
                s.active == i,
            );
        }
        self.win.set_title(Some(&CefString::from(
            format!("{} — Easel", s.tabs[s.active].title).as_str(),
        )));
        self.win.layout();
        if let Err(e) = s.save(&session_file()) {
            eprintln!("Cannot save tabs: {e}");
        }
    }
    fn show(&mut self) {
        let t = &self.state.tabs[self.state.active];
        self.dropping.remove(&t.id);
        for (&id, v) in &self.live {
            v.set_visible((id == t.id) as i32);
        }
        if !self.live.contains_key(&t.id) {
            let v = browser_view_create(
                Some(&mut Page::new(t.id)),
                Some(&CefString::from(t.url.as_str())),
                Some(&BrowserSettings::default()),
                None,
                None,
                Some(&mut Content::new(t.id)),
            )
            .unwrap();
            let mut child = View::from(&v);
            self.win.add_child_view(Some(&mut child));
            self.layout.set_flex_for_view(Some(&mut child), 1);
            self.live.insert(t.id, v);
        }
        self.live[&t.id].request_focus();
        self.redraw();
    }
    fn handle(&mut self, action: Action) {
        use Action::*;
        let id = self.state.tabs[self.state.active].id;
        let browser = self.live.get(&id).and_then(|v| v.browser());
        // Using tabs again means a window close was cancelled at a "leave page?" prompt.
        if matches!(action, Open(_) | Pick(_) | Shift(..) | Reopen | Reload | Raise) {
            CLOSING.with(|v| v.set(false));
        }
        match action {
            Open(url) => self.state.open(url),
            Pick(i) => self.state.select(i.min(self.state.tabs.len() - 1)),
            Shift(by, reorder) => self.state.shift(by, reorder),
            Reopen => self.state.reopen(),
            Close => {
                CLOSING.with(|v| v.set(false));
                self.dropping.remove(&id);
                if let Some(h) = browser.and_then(|b| b.host()) {
                    h.close_browser(0);
                }
                return;
            }
            Remove(key) => {
                if let Some(v) = self.live.remove(&key) {
                    self.win.remove_child_view(Some(&mut View::from(&v)));
                } else {
                    return;
                }
                if !self.dropping.remove(&key) {
                    if let Some(index) = self.state.tabs.iter().position(|t| t.id == key) {
                        self.state.select(index);
                        self.state.close();
                        if key != id {
                            if let Some(i) = self.state.tabs.iter().position(|t| t.id == id) {
                                self.state.select(i);
                            }
                        }
                    }
                }
            }
            Title(key, title) => {
                if let Some(t) = self.state.tabs.iter_mut().find(|t| t.id == key) {
                    t.title = title.chars().take(160).collect();
                    self.redraw();
                }
                return;
            }
            Address(key, url) => {
                if let Some(t) = self.state.tabs.iter_mut().find(|t| t.id == key) {
                    let from = std::mem::replace(&mut t.url, url);
                    let to = t.url.clone();
                    self.state.keep_home(key, &from, &to);
                    self.redraw();
                }
                return;
            }
            Sweep => {
                let limit = if memory_low() { 120 } else { 1200 };
                for t in &self.state.tabs {
                    if !CLOSING.with(Cell::get)
                        && t.hidden.is_some_and(|at| at.elapsed().as_secs() >= limit)
                    {
                        if let Some(h) = self.live.get(&t.id).and_then(|v| v.browser()?.host()) {
                            // Do not repeat a dismissed before-unload prompt every sweep.
                            if self.dropping.insert(t.id) {
                                h.close_browser(0);
                            }
                        }
                    }
                }
                schedule(Sweep, 30000);
                return;
            }
            Raise => {
                self.win.show();
                self.win.activate();
                return;
            }
            Full(value) => {
                let full = value.unwrap_or_else(|| self.win.is_fullscreen() == 0);
                self.bar.set_visible((!full) as i32);
                self.win.set_fullscreen(full as i32);
                self.win.layout();
                return;
            }
            Reload => {
                if let Some(b) = browser {
                    b.reload();
                }
                return;
            }
            Zoom(by) => {
                if let Some(h) = browser.and_then(|b| b.host()) {
                    h.set_zoom_level(if by == 0 {
                        0.
                    } else {
                        (h.zoom_level() + by as f64 * 0.5).clamp(-5., 5.)
                    });
                }
                return;
            }
        }
        self.show();
    }
}

wrap_browser_view_delegate! {
    struct Content { id:u64 }
    impl ViewDelegate {}
    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
    }
}

wrap_client! {
    struct Page { id:u64 }
    impl Client {
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(Lifetime::new(self.id)) }
        fn request_handler(&self) -> Option<RequestHandler> { Some(Navigation::new(self.id)) }
        fn keyboard_handler(&self) -> Option<KeyboardHandler> { Some(Keys::new(self.id)) }
        fn display_handler(&self) -> Option<DisplayHandler> { Some(Display::new(self.id)) }
        fn download_handler(&self) -> Option<DownloadHandler> { Some(Downloads::new()) }
        fn permission_handler(&self) -> Option<PermissionHandler> { Some(Permissions::new()) }
    }
}

fn external(url: &str, gesture: i32) {
    if gesture == 0 || !matches!(route(url), Route::Web | Route::Auth) {
        return;
    }
    if let Ok(mut child) = Command::new("xdg-open").arg(url.trim()).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn new_target(url: &str, gesture: i32) {
    match route(url) {
        Route::Tab(s) => send(Action::Open(s)),
        Route::Web | Route::Auth => external(url, gesture),
        Route::Block => {}
    }
}

fn auth_target(url: &str) -> bool {
    matches!(route(url), Route::Auth)
        // Figma's Google and SSO buttons open /start_google_sso and friends as popups.
        || url.starts_with("https://www.figma.com/start_")
        || url.starts_with("https://www.figma.com/oauth/")
        || url.starts_with("https://www.figma.com/login/")
        || url.starts_with("https://www.figma.com/auth/")
}

wrap_life_span_handler! {
    struct Lifetime { id:u64 }
    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            COUNT.with(|c| c.set(c.get()+1));
            if self.id==0 {
                if let Some(b) = browser { POPUPS.with(|p| p.borrow_mut().push(b.clone())); }
            }
        }
        fn on_before_popup(&self, _b: Option<&mut Browser>, _frame: Option<&mut Frame>, _popup:i32,
            target: Option<&CefString>, _name: Option<&CefString>, _disp:WindowOpenDisposition, gesture:i32,
            _features:Option<&PopupFeatures>, _window:Option<&mut WindowInfo>, client:Option<&mut Option<Client>>,
            _settings:Option<&mut BrowserSettings>, _extra:Option<&mut Option<DictionaryValue>>,
            _no_js:Option<&mut i32>) -> i32 {
            let url = target.map(ToString::to_string).unwrap_or_default();
            if auth_target(&url) || url.is_empty() || url=="about:blank" || url.starts_with("blob:https://www.figma.com/") {
                if let Some(client) = client {
                    *client = Some(Page::new(0));
                    return 0
                }
            }
            new_target(&url,gesture);
            1
        }
        fn do_close(&self, _browser:Option<&mut Browser>) -> i32 {
            if self.id==0 || CLOSING.with(Cell::get) { return 0 }
            send(Action::Remove(self.id));
            1
        }
        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            if self.id==0 {
                if let Some(b) = _browser {
                    POPUPS.with(|p| p.borrow_mut().retain(|x| x.identifier()!=b.identifier()));
                }
            }
            COUNT.with(|c| c.set(c.get().saturating_sub(1)));
            maybe_quit();
        }
    }
}

wrap_request_handler! {
    struct Navigation { id:u64 }
    impl RequestHandler {
        fn on_open_urlfrom_tab(&self, _b:Option<&mut Browser>, _f:Option<&mut Frame>, target:Option<&CefString>,
            _disposition:WindowOpenDisposition, gesture:i32) -> i32 {
            let url = target.map(ToString::to_string).unwrap_or_default();
            if auth_target(&url) { return 0 }
            new_target(&url,gesture);
            1
        }
        fn on_before_browse(&self, _b:Option<&mut Browser>, frame:Option<&mut Frame>, request:Option<&mut Request>,
            gesture:i32, redirect:i32) -> i32 {
            let (Some(frame),Some(request)) = (frame,request) else { return 0 };
            if frame.is_main()==0 { return 0 }
            let url = CefString::from(&request.url()).to_string();
            // A sign-in popup may pass through country domains or a company's SSO host.
            if self.id==0 && url.starts_with("https://") { return 0 }
            if url==GPU || url=="about:blank" || url.starts_with("blob:https://www.figma.com/") { return 0 }
            match route(&url) {
                Route::Tab(s) => {
                    if url.starts_with("figma://") { send(Action::Open(s)); return 1 }
                    if self.id!=0 && gesture!=0 && redirect==0 && is_file(&url) {
                        let current = CefString::from(&frame.url()).to_string();
                        if !current.is_empty() && current.split('#').next()!=url.split('#').next()
                            && CefString::from(&request.method()).to_string()=="GET" {
                            send(Action::Open(s));
                            return 1
                        }
                    }
                    0
                }
                Route::Auth => 0,
                Route::Web => { external(&url,gesture); 1 }
                Route::Block => 1
            }
        }
    }
}

wrap_display_handler! {
    struct Display { id:u64 }
    impl DisplayHandler {
        fn on_title_change(&self, _b:Option<&mut Browser>, title:Option<&CefString>) {
            if self.id!=0 {
                if let Some(s) = title { send(Action::Title(self.id,s.to_string())); }
            }
        }
        fn on_address_change(&self, _b:Option<&mut Browser>, frame:Option<&mut Frame>, url:Option<&CefString>) {
            if self.id!=0 && frame.is_some_and(|f| f.is_main()!=0) {
                if let Some(Route::Tab(s)) = url.map(|u|route(&u.to_string())) {
                    send(Action::Address(self.id,s));
                }
            }
        }
        fn on_fullscreen_mode_change(&self, _b:Option<&mut Browser>, full:i32) {
            if self.id!=0 { send(Action::Full(Some(full!=0))); }
        }
    }
}

wrap_keyboard_handler! {
    struct Keys { id:u64 }
    impl KeyboardHandler {
        fn on_pre_key_event(&self, _b:Option<&mut Browser>, event:Option<&KeyEvent>, _os:Option<&mut sys::XEvent>,
            _shortcut:Option<&mut i32>) -> i32 {
            use Action::*;
            let Some(e) = event else { return 0 };
            if self.id==0 || e.type_!=KeyEventType::RAWKEYDOWN { return 0 }
            let shift = e.modifiers & 2 != 0;
            let ctrl = e.modifiers & 4 != 0;
            let action = match e.windows_key_code {
                122 => Full(None),
                _ if !ctrl || e.modifiers & 8 != 0 => return 0,
                84 if shift => Reopen,
                84 => Open(HOME.into()),
                87 => Close,
                9 => Shift(if shift {-1} else {1},false),
                33|34 => Shift(if e.windows_key_code==33 {-1} else {1},shift),
                49..=56 => Pick((e.windows_key_code-49) as usize),
                57 => Pick(usize::MAX),
                82 => Reload,
                187|107 => Zoom(1),
                189|109 => Zoom(-1),
                48 => Zoom(0),
                _ => return 0
            };
            send(action);
            1
        }
    }
}

wrap_download_handler! {
    struct Downloads;
    impl DownloadHandler {
        fn can_download(&self, _b:Option<&mut Browser>, _url:Option<&CefString>, _method:Option<&CefString>) -> i32 { 1 }
        fn on_before_download(&self, _b:Option<&mut Browser>, _item:Option<&mut DownloadItem>,
            _name:Option<&CefString>, callback:Option<&mut BeforeDownloadCallback>) -> i32 {
            if let Some(c) = callback { c.cont(None,1); return 1 }
            0
        }
    }
}

wrap_permission_handler! {
    struct Permissions;
    impl PermissionHandler {
        fn on_show_permission_prompt(&self, browser:Option<&mut Browser>, _prompt:u64, origin:Option<&CefString>,
            mask:u32, callback:Option<&mut PermissionPromptCallback>) -> i32 {
            let permitted = PermissionRequestTypes::CLIPBOARD.get_raw() | PermissionRequestTypes::LOOPBACK_NETWORK.get_raw();
            let trusted = origin.is_some_and(|s| s.to_string().trim_end_matches('/')=="https://www.figma.com")
                && browser.and_then(|b| b.main_frame()).is_some_and(|f|
                    CefString::from(&f.url()).to_string().starts_with("https://www.figma.com/"));
            if let Some(c) = callback {
                c.cont(if trusted && mask!=0 && mask & !permitted==0 { PermissionRequestResult::ACCEPT }
                    else { PermissionRequestResult::DENY });
                return 1
            }
            0
        }
    }
}
