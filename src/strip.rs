use super::*;

fn document() -> &'static str {
    static URL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    URL.get_or_init(|| {
        let html: String =
            url::form_urlencoded::byte_serialize(include_bytes!("strip.html")).collect();
        format!("data:text/html;charset=utf-8,{}", html.replace('+', "%20"))
    })
}
pub fn make(id: u64) -> BrowserView {
    browser_view_create(
        Some(&mut Strip::new(id)),
        Some(&document().into()),
        Some(&BrowserSettings {
            background_color: 0xff191919,
            ..Default::default()
        }),
        None,
        None,
        Some(&mut Bar::new()),
    )
    .unwrap()
}
wrap_browser_view_delegate! {
    struct Bar {}
    impl ViewDelegate{
        fn preferred_size(&self,_v:Option<&mut View>)->Size{Size{width:600,height:(40.*scale()).round() as i32}}
    }
    impl BrowserViewDelegate{
        fn browser_runtime_style(&self)->RuntimeStyle{RuntimeStyle::ALLOY}
    }
}
wrap_client! {
    struct Strip{id:u64}
    impl Client{
        fn load_handler(&self)->Option<LoadHandler>{Some(Scale::new())}
        fn display_handler(&self)->Option<DisplayHandler>{Some(Bridge::new(self.id))}
        fn request_handler(&self)->Option<RequestHandler>{Some(Local::new())}
        fn drag_handler(&self)->Option<DragHandler>{Some(Drag::new())}
        fn life_span_handler(&self)->Option<LifeSpanHandler>{Some(Lifetime::new(self.id))}
        fn keyboard_handler(&self)->Option<KeyboardHandler>{Some(Keys::new(self.id))}
    }
}
wrap_request_handler! {
    struct Local;
    impl RequestHandler{
        fn on_before_browse(&self,_b:Option<&mut Browser>,frame:Option<&mut Frame>,req:Option<&mut Request>,_g:i32,_r:i32)->i32{
            !(frame.is_some_and(|f|f.is_main()!=0) && req.is_some_and(|r|CefString::from(&r.url()).to_string()==document())) as i32
        }
        fn on_open_urlfrom_tab(&self,_b:Option<&mut Browser>,_f:Option<&mut Frame>,_url:Option<&CefString>,_d:WindowOpenDisposition,_g:i32)->i32{1}
    }
}
// Only the dedicated local client installs this handler. CSP forbids subframes
// and network resources. Titles go through JSON and DOM textContent only.
wrap_display_handler! {
    struct Bridge{id:u64}
    impl DisplayHandler{
        fn on_console_message(&self,b:Option<&mut Browser>,_level:LogSeverity,msg:Option<&CefString>,_src:Option<&CefString>,_line:i32)->i32{
            let Some(f)=b.and_then(|b|b.main_frame()) else{return 0};
            if CefString::from(&f.url()).to_string()!=document(){return 0}
            let s=msg.map(ToString::to_string).unwrap_or_default();
            let Some((cmd,key,x,y))=s.strip_prefix("easel:").and_then(|v|serde_json::from_str::<(String,u64,i32,i32)>(v).ok()) else{return 0};
            targeted(self.id,Action::Strip(cmd,key,x,y));
            1
        }
    }
}
wrap_drag_handler! {
    struct Drag;
    impl DragHandler{
        fn on_draggable_regions_changed(&self,b:Option<&mut Browser>,_f:Option<&mut Frame>,regions:Option<&[DraggableRegion]>){
            if let Some(w)=browser_view_get_for_browser(b).and_then(|v|v.window()){w.set_draggable_regions(regions);}
        }
    }
}
wrap_menu_model_delegate! {
    struct Commands{id:u64}
    impl MenuModelDelegate{
        fn execute_command(&self,_m:Option<&mut MenuModel>,cmd:i32,_flags:EventFlags){targeted(self.id,Action::Menu(cmd));}
    }
}
impl Desktop {
    pub fn menu(&self, i: usize, x: i32, y: i32, others: &[u64]) {
        let t = &self.state.tabs[i];
        let mut model = menu_model_create(Some(&mut Commands::new(t.id))).unwrap();
        for (n, label) in [
            "Reload",
            "Duplicate",
            if t.pinned { "Unpin" } else { "Pin" },
            "Copy link",
            "Open in browser",
            "Move to new window",
            "Close",
            "Close others",
        ]
        .iter()
        .enumerate()
        {
            model.add_item(n as i32 + 1, Some(&(*label).into()));
        }
        for &id in others {
            model.add_item(
                100 + (id - WINDOW) as i32,
                Some(
                    &format!("Move to window {}", id - WINDOW + 1)
                        .as_str()
                        .into(),
                ),
            );
        }
        let factor = self.win.display().map_or(1., |d| d.device_scale_factor());
        let mut point = Point {
            x: (x as f32 / factor) as i32,
            y: (y as f32 / factor) as i32,
        };
        self.bar.convert_point_to_screen(Some(&mut point));
        self.win
            .show_menu(Some(&mut model), Some(&point), MenuAnchorPosition::TOPLEFT);
    }
    pub fn redraw(&self) {
        let s = &self.state;
        if s.tabs.is_empty() {
            return;
        }
        self.win.set_title(Some(
            &format!("{} — Easel", s.tabs[s.active].title)
                .as_str()
                .into(),
        ));
        let tabs: Vec<_> = s
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let product = url::Url::parse(&t.url)
                    .ok()
                    .and_then(|u| u.path_segments()?.next().map(String::from));
                serde_json::json!({"id":t.id,"title":t.title,"pinned":t.pinned,"active":i==s.active,
                "sleep":!self.live.contains_key(&t.id),"product":product})
            })
            .collect();
        if let Some(f) = self.bar.browser().and_then(|b| b.main_frame()) {
            let js = format!("window.render?.({})", serde_json::Value::Array(tabs));
            f.execute_java_script(Some(&js.as_str().into()), None, 1);
        }
    }
}

// Only the trusted local strip starts a picker. No path comes from JS.
fn choose_manifest(id: u64) {
    std::thread::spawn(move || {
        let result = Command::new("zenity")
            .args([
                "--file-selection",
                "--title=Import trusted plugin — select manifest.json",
                "--file-filter=Plugin manifest | manifest.json",
            ])
            .output();
        let path = match result {
            Ok(output) if output.status.success() => String::from_utf8(output.stdout)
                .map(|s| PathBuf::from(s.strip_suffix('\n').unwrap_or(&s)))
                .map_err(|_| "The path must be UTF-8".to_owned()),
            Ok(output) if output.status.code() == Some(1) => return,
            _ => Err("Could not open the file chooser. Check Zenity.".to_owned()),
        };
        targeted(id, Action::ImportPlugin(path));
    });
}
impl Desktop {
    pub fn plugins(&self, cmd: &str, id: u64, index: i32, path: Option<Result<PathBuf, String>>) {
        use easel::plugins;
        let file = profile().join("plugins.json");
        let Some(bar) = self.bar.browser() else {
            return;
        };
        if cmd == "import" {
            choose_manifest(self.id);
            return;
        }
        let mut options = Vec::new();
        let result = (|| -> Result<&str, String> {
            let update = if path.is_some() || cmd == "remove" {
                path.transpose()
                    .and_then(|path| plugins::update(&file, path, id))
            } else {
                Ok(())
            };
            let entries = plugins::load(&file)?;
            for e in &entries {
                if e.commands.is_empty() {
                    options.push((e.id, 0, e.name.clone()))
                }
                for (i, (name, _)) in e.commands.iter().enumerate() {
                    options.push((e.id, i, format!("{} › {}", e.name, name)))
                }
            }
            update?;
            if cmd == "run" {
                let active = self.state.tabs[self.state.active].id;
                let frame = self
                    .live
                    .get(&active)
                    .and_then(|l| l.view.browser())
                    .and_then(|b| b.main_frame())
                    .ok_or("No active page")?;
                let url = CefString::from(&frame.url()).to_string();
                if !url.starts_with("https://www.figma.com/") || !is_file(&url) {
                    return Err("Open an editable Figma file first".into());
                }
                let js = entries
                    .iter()
                    .find(|e| e.id == id)
                    .ok_or("Select a plugin")?
                    .script(index as usize)?;
                frame.execute_java_script(Some(&js.as_str().into()), None, 1);
                return Ok("Requested in active file");
            }
            Ok("Only import trusted code. Plugins have page access.")
        })();
        if let Some(f) = bar.main_frame() {
            let status = result.map(str::to_owned).unwrap_or_else(|e| e);
            let js = format!(
                "window.pluginList?.({},{})",
                serde_json::json!(options),
                serde_json::json!(status)
            );
            f.execute_java_script(Some(&js.as_str().into()), None, 1)
        }
    }
}
