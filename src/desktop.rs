wrap_task! {
    struct Event { key:u64, action: Action }
    impl Task {
        fn execute(&self) { dispatch(self.key,self.action.clone()); }
    }
}
fn post(key: u64, action: Action, delay: i64) {
    post_delayed_task(ThreadId::UI, Some(&mut Event::new(key, action)), delay);
}
fn targeted(key: u64, action: Action) {
    post(key, action, 0)
}
fn send(action: Action) {
    targeted(0, action)
}
fn schedule(action: Action, delay: i64) {
    post(0, action, delay)
}

struct Desktop {
    id: u64,
    win: Window,
    layout: BoxLayout,
    bar: BrowserView,
    state: Session,
    live: HashMap<u64, Live>,
}

fn dispatch(key: u64, action: Action) {
    UI.with(|store| dispatch_in(store, key, action));
}
fn dispatch_in(store: &RefCell<BTreeMap<u64, Desktop>>, key: u64, action: Action) {
    use Action::*;
    let mut ui = store.borrow_mut();
    if matches!(action, Sweep) {
        notifications::poll(&ui);
        idle::sweep(&mut ui);
        schedule(Sweep, 30000);
        return;
    }
    let window = match key {
        0 => FOCUS.with(Cell::get),
        WINDOW.. => key,
        _ => match ui.values().find(|d| d.index(key).is_some()) {
            Some(d) => d.id,
            None => return,
        },
    };
    let others: Vec<_> = ui.keys().copied().filter(|&k| k != window).collect();
    let Some(d) = ui.get_mut(&window) else { return };
    if d.state.tabs.is_empty() {
        return;
    }
    let active = d.state.tabs[d.state.active].id;
    let mut transfer = None;
    match action {
        ImportPlugin(path)=>{d.plugins("added",0,0,Some(path));return;}
        Strip(cmd, id, x, y) => match cmd.as_str() {
            "plugins"|"import"|"run"|"remove"=>{d.plugins(&cmd,id,x,None);return;}
            "ready" => {
                d.redraw();
                return;
            }
            "quit" => {
                let w = d.win.clone();
                drop(ui);
                w.close();
                return;
            }
            "min" => {
                d.win.minimize();
                return;
            }
            "max" => {
                if d.win.is_maximized() != 0 {
                    d.win.restore()
                } else {
                    d.win.maximize()
                }
                return;
            }
            "plus" => d.state.open(HOME.into()),
            "home" => {
                if let Some(i) = d.state.tabs.iter().position(|t| t.url.starts_with(HOME)) {
                    d.state.select(i);
                } else {
                    d.state.open(HOME.into());
                }
            }
            _ => {
                let Some(i) = d.index(id) else { return };
                match cmd.as_str() {
                    "menu" => {
                        d.menu(i, x, y, &others);
                        return;
                    }
                    "tear" => transfer = Some((id, None)),
                    "close" => {
                        targeted(id, Menu(7));
                        return;
                    }
                    "move" => d.state.reorder(i, x as usize),
                    "select" => d.state.select(i),
                    _ => return,
                }
            }
        },
        Menu(n) => {
            let Some(i) = d.index(key) else { return };
            let t = &d.state.tabs[i];
            match n {
                1 => {
                    if let Some(l) = d.live.get(&key) {
                        if let Some(b) = l.view.browser() {
                            b.reload();
                        }
                        return;
                    } else {
                        d.state.select(i)
                    }
                }
                2 => d.state.open(t.url.clone()),
                3 => d.state.toggle_pin(i),
                4 => {
                    if let Some(f) = d.bar.browser().and_then(|b| b.main_frame()) {
                        let js=format!("const a=document.createElement('textarea');a.value={};document.body.append(a);a.select();document.execCommand('copy');a.remove()",serde_json::json!(t.url));
                        f.execute_java_script(
                            Some(&format!("(()=>{{{js}}})()").as_str().into()),
                            None,
                            1,
                        );
                    }
                    return;
                }
                5 => {
                    if matches!(route(&t.url), Route::Tab(_)) {
                        open_external(&t.url);
                    }
                    return;
                }
                6 => transfer = Some((key, None)),
                7 => {
                    CLOSING.with(|c| c.borrow_mut().remove(&key));
                    if let Some(l) = d.live.get_mut(&key) {
                        l.wake();
                        l.sleeping = false;
                        if let Some(h) = l.host() {
                            h.close_browser(0);
                        }
                    } else {
                        targeted(key, Remove);
                    }
                    return;
                }
                8 => {
                    for other in &d.state.tabs {
                        if other.id != key {
                            targeted(other.id, Menu(7));
                        }
                    }
                }
                100.. => {
                    let dest = WINDOW + (n - 100) as u64;
                    if !others.contains(&dest) {
                        return;
                    }
                    transfer = Some((key, Some(dest)));
                }
                _ => return,
            }
        }
        Remove => {
            let mut sleep = false;
            if let Some(l) = d.live.remove(&key) {
                sleep = l.sleeping;
                d.win.remove_child_view(Some(&mut View::from(&l.view)));
            }
            if !sleep {
                d.state.remove(d.index(key).unwrap());
            }
        }
        Close => {
            targeted(active, Menu(7));
            return;
        }
        Open(url) => d.state.open(url),
        Pick(i) => d.state.select(i.min(d.state.tabs.len() - 1)),
        Shift(by, reorder) => d.state.shift(by, reorder),
        Reopen => d.state.reopen(),
        Title(title) => {
            let Some(t) = d.state.tabs.iter_mut().find(|t| t.id == key) else {
                return;
            };
            if t.title == title {
                return;
            }
            t.title = title;
            d.redraw();
            drop(ui);
            save();
            return;
        }
        Address(url) => {
            let Some(t) = d.state.tabs.iter_mut().find(|t| t.id == key) else {
                return;
            };
            if t.url == url {
                return;
            }
            let from = std::mem::replace(&mut t.url, url.clone());
            d.state.keep_home(key, &from, &url);
            d.redraw();
            drop(ui);
            save();
            return;
        }
        Bounds => {
            if d.win.is_fullscreen() != 0 || d.win.is_minimized() != 0 {
                return;
            }
            let r = d.win.bounds();
            let max = d.win.is_maximized() != 0;
            let size = if max || r.width < 300 || r.height < 180 {
                d.state.size
            } else {
                Some([r.width, r.height])
            };
            if (size, max) != (d.state.size, d.state.maximized) {
                d.state.size = size;
                d.state.maximized = max;
                drop(ui);
                save();
            }
            return;
        }
        Probe(mid, safe) => {
            if active != key && !CLOSING.with(|c| c.borrow().contains(&key)) {
                if let Some(l) = d.live.get_mut(&key) {
                    l.result(mid, safe);
                }
            }
            return;
        }
        Raise => {
            d.win.show();
            d.win.activate();
            return;
        }
        Full(value) => {
            let full = value.unwrap_or_else(|| d.win.is_fullscreen() == 0);
            d.bar.set_visible(!full as i32);
            d.win.set_fullscreen(full as i32);
            d.win.layout();
            if let Some(l) = d.live.get(&active) {
                l.view.request_focus();
            }
            return;
        }
        Reload => {
            if let Some(b) = d.live.get(&active).and_then(|l| l.view.browser()) {
                b.reload();
            }
            return;
        }
        Zoom(by) => {
            if let Some(h) = d.live.get(&active).and_then(Live::host) {
                h.set_zoom_level(if by == 0 {
                    zoom()
                } else {
                    (h.zoom_level() + by as f64 * 0.5).clamp(-5., 5.)
                });
            }
            return;
        }
        Sweep => unreachable!(),
    }
    let mut fresh = None;
    if let Some((id, dest)) = transfer {
        let i = d.index(id).unwrap();
        let live = d.live.remove(&id);
        if let Some(l) = &live {
            d.win.remove_child_view(Some(&mut View::from(&l.view)));
        }
        if let Some(dest) = dest {
            let mut target = ui.remove(&dest).unwrap();
            ui.get_mut(&window)
                .unwrap()
                .state
                .move_to(i, &mut target.state);
            if let Some(l) = live {
                target.attach(l);
            }
            target.show();
            target.win.activate();
            ui.insert(dest, target);
        } else {
            let mut state = Session::default();
            state.namespace(NEXT.with(Cell::get) - WINDOW);
            d.state.move_to(i, &mut state);
            fresh = Some((state, live));
        }
    }
    let d = ui.get_mut(&window).unwrap();
    let close = if d.state.tabs.is_empty() {
        Some(d.win.clone())
    } else {
        d.show();
        None
    };
    drop(ui);
    if let Some((state, live)) = fresh {
        create(state, live);
    }
    save();
    if let Some(w) = close {
        w.close();
    }
}

impl Desktop {
    fn index(&self, id: u64) -> Option<usize> {
        self.state.tabs.iter().position(|t| t.id == id)
    }
    fn attach(&mut self, l: Live) {
        let mut child = View::from(&l.view);
        self.win.add_child_view(Some(&mut child));
        self.layout.set_flex_for_view(Some(&mut child), 1);
        self.live.insert(self.state.tabs[self.state.active].id, l);
    }
    fn show(&mut self) {
        let t = &self.state.tabs[self.state.active];
        let id = t.id;
        CLOSING.with(|c| c.borrow_mut().retain(|key| !self.live.contains_key(key)));
        for (&key, l) in &mut self.live {
            if key == id {
                l.wake();
            }
            l.view.set_visible((key == id) as i32);
        }
        if !self.live.contains_key(&id) {
            let view = browser_view_create(
                Some(&mut Page::new(id)),
                Some(&t.url.as_str().into()),
                Some(&BrowserSettings::default()),
                None,
                None,
                Some(&mut Content::new(id)),
            )
            .unwrap();
            self.attach(Live::new(view));
        }
        self.win.layout();
        self.live[&id].view.request_focus();
        self.redraw();
    }
}
