use super::*;
use easel::bell::{Feed, Item};
thread_local! {
 static FEED:RefCell<Feed>=RefCell::new(Feed::default());
 static REQUEST:RefCell<Option<(i32,Registration)>>=const{RefCell::new(None)};
}
wrap_dev_tools_message_observer! {
 struct Reply;
 impl DevToolsMessageObserver{
 fn on_dev_tools_method_result(&self,_b:Option<&mut Browser>,mid:i32,success:i32,data:Option<&[u8]>){
 if success==0 || !REQUEST.with(|r|r.borrow().as_ref().is_some_and(|(id,_)|*id==mid)){return}
 let Some(mut v)=data.filter(|d|d.len()<1024*1024).and_then(|d|serde_json::from_slice::<serde_json::Value>(d).ok()) else{return};
 if let Ok(items)=serde_json::from_value::<Vec<Item>>(v["result"]["value"].take()){
 FEED.with(|feed|{for item in feed.borrow_mut().fresh(items){show(item)}});
 }
 }
 }
}
pub fn stop() {
    REQUEST.with(|r| r.borrow_mut().take());
}
pub fn poll(ui: &BTreeMap<u64, Desktop>) {
    REQUEST.with(|r| r.borrow_mut().take());
    for d in ui.values() {
        let Some(live) = d
            .state
            .tabs
            .get(d.state.active)
            .and_then(|t| d.live.get(&t.id))
        else {
            continue;
        };
        let Some(browser) = live.view.browser() else {
            continue;
        };
        let Some(frame) = browser.main_frame() else {
            continue;
        };
        if !CefString::from(&frame.url())
            .to_string()
            .starts_with("https://www.figma.com/")
        {
            continue;
        }
        let Some(host) = browser.host() else { continue };
        let Some(reg) = host.add_dev_tools_message_observer(Some(&mut Reply::new())) else {
            continue;
        };
        let mut params = dictionary_value_create().unwrap();
        params.set_string(
            Some(&"expression".into()),
            Some(&include_str!("bell.js").into()),
        );
        for key in ["awaitPromise", "returnByValue"] {
            params.set_bool(Some(&key.into()), 1);
        }
        let mid =
            host.execute_dev_tools_method(0, Some(&"Runtime.evaluate".into()), Some(&mut params));
        REQUEST.with(|r| *r.borrow_mut() = Some((mid, reg)));
        break;
    }
}
fn show(item: Item) {
    std::thread::spawn(move || {
        let title = if item.title.is_empty() {
            "Figma"
        } else {
            &item.title
        };
        let body = format!("{}\n{}", item.subtitle, item.text)
            .trim()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let mut command = Command::new("timeout");
        command.args(["120", "notify-send", "--app-name=Easel", "--icon=easel"]);
        let link = match route(&item.link) {
            Route::Tab(url) if url.starts_with("https://www.figma.com/") && is_file(&url) => {
                Some(url)
            }
            _ => None,
        };
        if link.is_some() {
            command.arg("--action=default=Open");
        }
        if let Ok(out) = command.args(["--", title, &body]).output() {
            if out.status.success() && out.stdout == b"default\n" {
                if let Some(url) = link {
                    send(Action::Open(url));
                    send(Action::Raise);
                }
            }
        }
    });
}
