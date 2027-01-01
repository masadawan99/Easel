mod notifications;
use cef::*;
mod idle;
mod strip;
use easel::{fonts, is_file, route, Route, Session, GPU, HOME};
use idle::Live;
use std::collections::BTreeMap;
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
    let code = execute_process(Some(main), Some(&mut EaselApp::new()), null);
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
        notifications::stop();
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
        fn render_process_handler(&self)->Option<RenderProcessHandler>{Some(idle::Scripts::new())}
        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> { Some(Startup::new()) }
        fn on_before_command_line_processing(&self, _kind: Option<&CefString>, line: Option<&mut CommandLine>) {
            if let Some(line) = line {
                // Only force Wayland where there is one; "auto" is not a platform name.
                if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                    line.append_switch_with_value(Some(&"ozone-platform".into()), Some(&"wayland".into()));
                }
                // Graphics defaults are left to Chromium: its OpenGL path is the one
                // known to work on Intel under Wayland. Forcing Vulkan is not safe there.
                line.append_switch_with_value(Some(&"disk-cache-size".into()),Some(&"1073741824".into()));
                for switch in ["disable-sync","disable-default-apps","disable-component-extensions-with-background-pages"] {
                    line.append_switch(Some(&switch.into()));
                }
            }
        }
    }
}

wrap_browser_process_handler! {
    struct Startup;
    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            fonts::start(home());
            let mut states=Session::windows(&session_file());
            if let Some(url)=launch(std::env::args().skip(1)){states[0].open(url);}
            for state in states {create(state,None);}
            save();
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
    static UI: RefCell<BTreeMap<u64,Desktop>> = const { RefCell::new(BTreeMap::new()) };
    static NEXT:Cell<u64>=const{Cell::new(WINDOW)};
    static FOCUS:Cell<u64>=const{Cell::new(WINDOW)};
    static PENDING:RefCell<Option<(Session,Option<Live>)>>=const{RefCell::new(None)};
    static PREFS: Preferences=fs::read(profile().join("settings.json")).ok()
        .and_then(|v|serde_json::from_slice(&v).ok()).unwrap_or_default();
    static COUNT: Cell<usize> = const { Cell::new(0) };
    static CLOSING:RefCell<HashSet<u64>>=RefCell::new(HashSet::new());
    static POPUPS: RefCell<Vec<Browser>> = const { RefCell::new(Vec::new()) };
    static EXIT: Cell<bool> = const { Cell::new(false) };
}

fn maybe_quit() {
    if EXIT.with(Cell::get) && COUNT.with(Cell::get) == 0 {
        quit_message_loop();
    }
}

#[derive(serde::Deserialize)]
#[serde(default)]
struct Preferences {
    sleep_minutes: u64,
    max_loaded_hidden_tabs: Option<usize>,
    interface_scale: f64,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            sleep_minutes: 30,
            max_loaded_hidden_tabs: None,
            interface_scale: 1.,
        }
    }
}
fn scale() -> f64 {
    PREFS.with(|p| p.interface_scale.clamp(0.6, 2.))
}
fn zoom() -> f64 {
    scale().ln() / 1.2_f64.ln()
}

// GNOME groups a window under easel.desktop by its Wayland app_id or X11 WM_CLASS.
// This must be a static, borrowed CEF string: cef-rs (158.1.1) writes owned
// strings back to CEF as empty ones, which left both identifiers blank.
static APP_ID: [u16; 5] = [b'e' as u16, b'a' as u16, b's' as u16, b'e' as u16, b'l' as u16];
fn app_id() -> CefString {
    let raw = sys::_cef_string_utf16_t {
        str_: APP_ID.as_ptr().cast_mut().cast(),
        length: APP_ID.len(),
        dtor: None,
    };
    CefString::from(std::ptr::from_ref(&raw))
}
fn identify(props: Option<&mut LinuxWindowProperties>) -> i32 {
    let Some(p) = props else { return 0 };
    p.wayland_app_id = app_id();
    p.wm_class_class = app_id();
    p.wm_class_name = app_id();
    1
}
fn set_icon(win: &Window) {
    if let Some(mut icon) = image_create() {
        icon.add_png(1., Some(include_bytes!("../packaging/easel-64.png")));
        win.set_window_icon(Some(&mut icon));
        win.set_window_app_icon(Some(&mut icon));
    }
}

// Window ids are disjoint from tab ids. CEF callbacks follow the tab after a move.
const WINDOW: u64 = 1 << 63;
fn create(state: Session, live: Option<Live>) {
    let id = NEXT.with(|n| n.replace(n.get() + 1));
    let [width, height] = state.size.unwrap_or([1250, 820]);
    let max = state.maximized;
    PENDING.with(|p| p.replace(Some((state, live))));
    window_create_top_level(Some(&mut Shell::new(id, Size { width, height }, max)));
}
fn save() {
    UI.with(|u| {
        let ui = u.borrow();
        let states: Vec<_> = ui
            .values()
            .map(|d| &d.state)
            .filter(|s| !s.tabs.is_empty())
            .collect();
        if !ui.is_empty() {
            if let Err(e) = Session::save_windows(&session_file(), &states) {
                eprintln!("Cannot save tabs: {e}");
            }
        }
    })
}
wrap_window_delegate! {
    struct Shell {id:u64,size:Size,max:bool}
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size { self.size.clone() }
        fn minimum_size(&self,_v:Option<&mut View>)->Size {Size{width:580,height:280}}
    }
    impl PanelDelegate {}
    impl WindowDelegate {
        fn is_frameless(&self,_w:Option<&mut Window>)->i32{1}
        fn can_resize(&self,_w:Option<&mut Window>)->i32{1}
        fn can_maximize(&self,_w:Option<&mut Window>)->i32{1}
        fn can_minimize(&self,_w:Option<&mut Window>)->i32{1}
        fn initial_show_state(&self,_w:Option<&mut Window>)->ShowState{if self.max {ShowState::MAXIMIZED}else{ShowState::NORMAL}}
        fn on_window_activation_changed(&self,_w:Option<&mut Window>,active:i32){
            if active!=0 {FOCUS.with(|f|f.set(self.id));}
        }
        fn on_window_bounds_changed(&self,_w:Option<&mut Window>,_r:Option<&Rect>){
            post(self.id,Action::Bounds,250);
        }
        fn window_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
        fn linux_window_properties(&self, _win: Option<&mut Window>, props: Option<&mut LinuxWindowProperties>) -> i32 {
            identify(props)
        }
        fn on_window_created(&self, win: Option<&mut Window>) {
            let Some(win) = win else { return };
            let layout = win.set_to_box_layout(Some(&BoxLayoutSettings {
                horizontal:0, cross_axis_alignment:AxisAlignment::STRETCH, ..Default::default()
            })).unwrap();
            set_icon(win);
            let bar=strip::make(self.id);
            win.add_child_view(Some(&mut View::from(&bar)));
            let (state,live)=PENDING.with(|p|p.take().unwrap());
            let mut desk=Desktop{id:self.id,win:win.clone(),layout,bar,state,live:HashMap::new()};
            if let Some(l)=live{desk.attach(l);}
            desk.show();
            UI.with(|u|u.borrow_mut().insert(self.id,desk));
            win.show();
        }
        fn can_close(&self,_win:Option<&mut Window>)->i32{
            let hosts=UI.with(|u|u.borrow_mut().get_mut(&self.id).map(|d|{
                d.live.iter_mut().filter_map(|(&id,l)|{
                    l.wake();
                    Some((id,l.host()?))
                }).collect::<Vec<_>>()
            })).unwrap_or_default();
            CLOSING.with(|c|c.borrow_mut().extend(hosts.iter().map(|(id,_)|*id)));
            hosts.iter().fold(true,|ok,(_,h)|(h.is_ready_to_be_closed()!=0||h.try_close_browser()!=0)&&ok) as i32
        }
        fn on_window_destroyed(&self, _win: Option<&mut Window>) {
            let empty=UI.with(|u|{
                let mut ui=u.borrow_mut();
                ui.remove(&self.id);
                if let Some(id)=ui.keys().next(){FOCUS.with(|f|if f.get()==self.id{f.set(*id)});}
                ui.is_empty()
            });
            if !empty{return}
            EXIT.with(|v| v.set(true));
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
    Remove,
    Title(String),
    Address(String),
    Bounds,
    ImportPlugin(Result<PathBuf, String>),
    Strip(String, u64, i32, i32),
    Menu(i32),
    Probe(i32, bool),
    Sweep,
    Raise,
    Full(Option<bool>),
    Zoom(i32),
    Reload,
}

include!("desktop.rs");
wrap_browser_view_delegate! {
    struct Content { id:u64 }
    impl ViewDelegate {}
    impl BrowserViewDelegate {
        // CEF's default popup window has no application id, so sign-in popups
        // would get their own generic dock icon. Give them a window of ours.
        fn on_popup_browser_view_created(&self, _view: Option<&mut BrowserView>, popup: Option<&mut BrowserView>, devtools: i32) -> i32 {
            let Some(popup) = popup else { return 0 };
            if devtools != 0 { return 0 }
            window_create_top_level(Some(&mut Popup::new(popup.clone())));
            1
        }
        fn browser_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
    }
}

wrap_window_delegate! {
    struct Popup { view: BrowserView }
    impl ViewDelegate {
        fn preferred_size(&self,_v:Option<&mut View>)->Size{Size{width:520,height:680}}
    }
    impl PanelDelegate {}
    impl WindowDelegate {
        fn window_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::ALLOY }
        fn linux_window_properties(&self, _win: Option<&mut Window>, props: Option<&mut LinuxWindowProperties>) -> i32 {
            identify(props)
        }
        fn on_window_created(&self, win: Option<&mut Window>) {
            let Some(win) = win else { return };
            set_icon(win);
            win.add_child_view(Some(&mut View::from(&self.view)));
            win.show();
        }
        fn can_close(&self, _win: Option<&mut Window>) -> i32 {
            self.view.browser().and_then(|b| b.host()).map_or(1, |h| h.try_close_browser())
        }
    }
}

// A navigation replaces the initial about:blank zoom. Apply preferences once
// the main document has committed, leaving in-page zoom shortcuts available.
wrap_load_handler! {
    struct Scale;
    impl LoadHandler {
        fn on_load_end(&self,b:Option<&mut Browser>,frame:Option<&mut Frame>,_status:i32){
            if frame.is_some_and(|f|f.is_main()!=0) {
                if let Some(h)=b.and_then(|b|b.host()){h.set_zoom_level(zoom());}
            }
        }
    }
}

wrap_client! {
    struct Page { id:u64 }
    impl Client {
        fn load_handler(&self)->Option<LoadHandler>{Some(Scale::new())}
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
    open_external(url);
}
fn open_external(url: &str) {
    if let Ok(mut child) = Command::new("xdg-open").arg(url.trim()).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn new_target(id: u64, url: &str, gesture: i32) {
    match route(url) {
        Route::Tab(s) => targeted(id, Action::Open(s)),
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
            if self.id>=WINDOW {return 1}
            if auth_target(&url) || url.is_empty() || url=="about:blank" || url.starts_with("blob:https://www.figma.com/") {
                if let Some(client) = client {
                    *client = Some(Page::new(0));
                    return 0
                }
            }
            new_target(self.id,&url,gesture);
            1
        }
        fn do_close(&self, _browser:Option<&mut Browser>) -> i32 {
            if self.id==0 || self.id>=WINDOW || CLOSING.with(|c|c.borrow().contains(&self.id)) { return 0 }
            targeted(self.id,Action::Remove);
            1
        }
        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            if self.id==0 {
                if let Some(b) = _browser {
                    POPUPS.with(|p| p.borrow_mut().retain(|x| x.identifier()!=b.identifier()));
                }
            }
            CLOSING.with(|c|c.borrow_mut().remove(&self.id));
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
            new_target(self.id,&url,gesture);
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
                    if url.starts_with("figma://") { targeted(self.id,Action::Open(s)); return 1 }
                    if self.id!=0 && gesture!=0 && redirect==0 && is_file(&url) {
                        let current = CefString::from(&frame.url()).to_string();
                        if !current.is_empty() && current.split('#').next()!=url.split('#').next()
                            && CefString::from(&request.method()).to_string()=="GET" {
                            targeted(self.id,Action::Open(s));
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
        fn on_title_change(&self, b:Option<&mut Browser>, title:Option<&CefString>) {
            if self.id!=0 {
                if let Some(s) = title { targeted(self.id,Action::Title(s.to_string())); }
            } else if let Some(win) = b.and_then(|b| browser_view_get_for_browser(Some(b))).and_then(|v| v.window()) {
                win.set_title(title);
            }
        }
        fn on_address_change(&self, _b:Option<&mut Browser>, frame:Option<&mut Frame>, url:Option<&CefString>) {
            if self.id!=0 && frame.is_some_and(|f| f.is_main()!=0) {
                if let Some(Route::Tab(s)) = url.map(|u|route(&u.to_string())) {
                    targeted(self.id,Action::Address(s));
                }
            }
        }
        fn on_fullscreen_mode_change(&self, _b:Option<&mut Browser>, full:i32) {
            if self.id!=0 { targeted(self.id,Action::Full(Some(full!=0))); }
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
            targeted(self.id,action);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_identity_survives_the_write_back_to_cef() {
        let mut props = LinuxWindowProperties::default();
        assert_eq!(identify(Some(&mut props)), 1);
        let raw: sys::_cef_linux_window_properties_t = props.into();
        for s in [raw.wayland_app_id, raw.wm_class_class, raw.wm_class_name] {
            assert_eq!(s.length, APP_ID.len());
            let text = unsafe { std::slice::from_raw_parts(s.str_.cast::<u16>(), s.length) };
            assert_eq!(String::from_utf16_lossy(text), "easel");
        }
    }
}
