use super::*;
wrap_render_process_handler! {
    pub struct Scripts;
    impl RenderProcessHandler{
        fn on_context_created(&self,_b:Option<&mut Browser>,frame:Option<&mut Frame>,ctx:Option<&mut V8Context>){
            let (Some(f),Some(c))=(frame,ctx) else{return};
            let url=CefString::from(&f.url()).to_string();
            if f.is_main()==0 || !matches!(route(&url),Route::Tab(_)){return}
            let code=concat!(include_str!("tabs.js"),include_str!("file_load.js"),include_str!("view_state.js"));
            let mut result=None;
            let mut error=None;
            c.eval(Some(&code.into()),Some(&"easel.js".into()),1,Some(&mut result),Some(&mut error));
        }
    }
}

pub struct Live {
    pub view: BrowserView,
    registration: Option<Registration>,
    frozen: bool,
    pending: Option<(i32, bool)>,
    pub sleeping: bool,
}
wrap_dev_tools_message_observer! {
    struct Observer{id:u64}
    impl DevToolsMessageObserver{
        fn on_dev_tools_method_result(&self,_b:Option<&mut Browser>,mid:i32,success:i32,data:Option<&[u8]>){
            let safe=success!=0 && data.and_then(|s|serde_json::from_slice::<serde_json::Value>(s).ok())
                .is_some_and(|v|v["result"]["value"]==true);
            targeted(self.id,Action::Probe(mid,safe));
        }
    }
}
impl Live {
    pub fn new(view: BrowserView) -> Self {
        Self {
            view,
            registration: None,
            frozen: false,
            pending: None,
            sleeping: false,
        }
    }
    pub fn host(&self) -> Option<BrowserHost> {
        self.view.browser()?.host()
    }
    fn method(&self, name: &str, key: &str, value: &str) -> i32 {
        let Some(h) = self.host() else { return 0 };
        let mut params = dictionary_value_create().unwrap();
        params.set_string(Some(&key.into()), Some(&value.into()));
        h.execute_dev_tools_method(0, Some(&name.into()), Some(&mut params))
    }
    pub fn wake(&mut self) {
        self.pending = None;
        if self.frozen {
            self.method("Page.setWebLifecycleState", "state", "active");
            self.frozen = false;
        }
    }
    fn check(&mut self, id: u64, sleep: bool) {
        if self.sleeping || self.pending.is_some() || self.frozen && !sleep {
            return;
        }
        if self.registration.is_none() {
            self.registration = self
                .host()
                .and_then(|h| h.add_dev_tools_message_observer(Some(&mut Observer::new(id))));
        }
        if self.registration.is_none() {
            return;
        }
        self.wake();
        let mid = self.method(
            "Runtime.evaluate",
            "expression",
            "document.hidden && navigator.onLine && window.__easelCanRest?.() === true",
        );
        if mid > 0 {
            self.pending = Some((mid, sleep));
        }
    }
    pub fn result(&mut self, mid: i32, safe: bool) {
        let Some((expected, sleep)) = self.pending else {
            return;
        };
        if mid != expected {
            return;
        }
        self.pending = None;
        if !safe {
            return;
        }
        if sleep {
            if let Some(h) = self.host() {
                self.sleeping = true;
                h.close_browser(0);
            }
        } else {
            self.frozen = self.method("Page.setWebLifecycleState", "state", "frozen") > 0;
        }
    }
}
fn available() -> u64 {
    let info = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb = |key: &str| {
        info.lines().find_map(|l| {
            l.strip_prefix(key)?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
    };
    match (kb("MemAvailable:"), kb("MemTotal:")) {
        (Some(free), Some(total)) if total > 0 => free * 100 / total,
        _ => 100,
    }
}
pub fn sweep(ui: &mut BTreeMap<u64, Desktop>) {
    let mem = available();
    let mut hidden: Vec<_> = ui
        .values()
        .flat_map(|d| {
            d.state
                .tabs
                .iter()
                .filter_map(|t| Some((t.hidden?, d.id, t.id)))
                .filter(|(_, _, id)| d.live.contains_key(id))
        })
        .collect();
    hidden.sort_unstable_by_key(|e| std::cmp::Reverse(e.0));
    PREFS.with(|p| {
        for (rank, (since, w, id)) in hidden.into_iter().enumerate() {
            if CLOSING.with(|c| c.borrow().contains(&id)) {
                continue;
            }
            let age = since.elapsed().as_secs() / 60;
            let sleep = age >= p.sleep_minutes
                || mem < 5
                || (mem < 10 && age >= 10)
                || p.max_loaded_hidden_tabs.is_some_and(|n| rank >= n);
            if sleep || age >= 5 {
                ui.get_mut(&w)
                    .unwrap()
                    .live
                    .get_mut(&id)
                    .unwrap()
                    .check(id, sleep);
            }
        }
    });
}
