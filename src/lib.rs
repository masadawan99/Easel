pub mod bell;
pub mod fonts;
pub mod plugins;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, time::Instant};
use url::Url;

pub const HOME: &str = "https://www.figma.com/files";
pub const GPU: &str = "chrome://gpu/";

#[derive(Debug, PartialEq)]
pub enum Route {
    Tab(String),
    Auth,
    Web,
    Block,
}

pub fn route(raw: &str) -> Route {
    let mut s = raw;
    let converted;
    if let Some(rest) = raw.strip_prefix("figma://") {
        let path = rest.trim_start_matches('/');
        let path = path
            .strip_prefix("www.figma.com/")
            .or_else(|| path.strip_prefix("figma.com/"))
            .unwrap_or(path);
        converted = format!("https://www.figma.com/{path}");
        s = &converted;
    }
    let Ok(u) = Url::parse(s) else {
        return Route::Block;
    };
    if !u.username().is_empty() || u.password().is_some() {
        return Route::Block;
    }
    let host = u.host_str().unwrap_or("");
    if u.scheme() == "https" && u.port().is_none() {
        if host == "accounts.google.com" {
            return Route::Auth;
        }
        if host == "figma.com" || host.ends_with(".figma.com") {
            return Route::Tab(u.to_string());
        }
    }
    if matches!(u.scheme(), "https" | "http") {
        Route::Web
    } else {
        Route::Block
    }
}

/// A design, board, slides or other file, as opposed to the file browser or a login page.
pub fn is_file(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        matches!(
            u.path_segments().and_then(|mut p| p.next()),
            Some("design" | "file" | "board" | "slides" | "proto" | "make" | "site" | "buzz")
        )
    })
}

#[derive(Serialize, Deserialize)]
pub struct Tab {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(skip)]
    pub id: u64,
    #[serde(skip)]
    pub hidden: Option<Instant>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub size: Option<[i32; 2]>,
    #[serde(default)]
    pub maximized: bool,
    pub tabs: Vec<Tab>,
    pub active: usize,
    #[serde(skip)]
    next: u64,
    #[serde(skip)]
    closed: Vec<Tab>,
}

impl Session {
    /// Opening a file from the file browser replaces that page. Like the Windows app,
    /// keep a Home tab: add an unloaded one before it unless another already exists.
    pub fn keep_home(&mut self, id: u64, from: &str, to: &str) {
        let browser = |u: &str| Url::parse(u).is_ok_and(|u| u.path().starts_with("/files"));
        if !browser(from) || !is_file(to) || self.tabs.iter().any(|t| browser(&t.url)) {
            return;
        }
        let Some(at) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.next += 1;
        let home = Tab {
            url: HOME.into(),
            title: "Home".into(),
            id: self.next,
            hidden: None,
            pinned: false,
        };
        let at = at.max(self.pins());
        self.tabs.insert(at, home);
        if self.active >= at {
            self.active += 1;
        }
    }

    pub fn load(path: &Path) -> Self {
        Self::windows(path).remove(0)
    }
    pub fn windows(path: &Path) -> Vec<Self> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Multi(Vec<Session>),
            Legacy(Session),
        }
        let mut windows = match fs::read(path)
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok())
        {
            Some(Saved::Multi(v)) if !v.is_empty() => v,
            Some(Saved::Legacy(s)) => vec![s],
            _ => vec![Self::default()],
        };
        for (i, s) in windows.iter_mut().enumerate() {
            s.namespace(i as u64);
            s.restore();
        }
        windows
    }
    // Reserve a separate range per window. A transferred tab keeps its id.
    pub fn namespace(&mut self, window: u64) {
        self.next = window << 32;
    }
    fn restore(&mut self) {
        let s = self;
        // Dropping a diagnostic or invalid entry before the selected tab must
        // preserve the selected document, even with a corrupt saved index.
        let original = s.active;
        let mut index = 0;
        s.active = 0;
        s.tabs.retain(|t| {
            let valid = t.url.starts_with("https://") && matches!(route(&t.url), Route::Tab(_));
            if valid && index < original {
                s.active += 1;
            }
            index += 1;
            valid
        });
        for t in &mut s.tabs {
            s.next += 1;
            t.id = s.next;
        }
        if s.tabs.is_empty() {
            s.open(HOME.into());
        }
        s.active = s.active.min(s.tabs.len() - 1);
    }
    pub fn save_windows(path: &Path, windows: &[&Self]) -> std::io::Result<()> {
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec(windows)?)?;
        fs::rename(tmp, path)
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec(self)?)?;
        fs::rename(tmp, path)
    }
    pub fn open(&mut self, url: String) {
        self.next += 1;
        let title = match url.as_str() {
            HOME => "Home",
            GPU => "GPU",
            _ => "Figma",
        };
        self.tabs.push(Tab {
            id: self.next,
            title: title.into(),
            url,
            hidden: None,
            pinned: false,
        });
        self.select(self.tabs.len() - 1);
    }
    pub fn select(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if index != self.active {
            self.tabs[self.active].hidden = Some(Instant::now());
        }
        self.active = index;
        self.tabs[index].hidden = None;
    }
    pub fn shift(&mut self, delta: isize, reorder: bool) {
        let dest = (self.active as isize + delta).rem_euclid(self.tabs.len() as isize) as usize;
        if reorder {
            self.reorder(self.active, dest);
        } else {
            self.select(dest);
        }
    }
    fn pins(&self) -> usize {
        self.tabs.iter().take_while(|t| t.pinned).count()
    }

    pub fn reorder(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len()
            || to >= self.tabs.len()
            || self.tabs[from].pinned != self.tabs[to].pinned
        {
            return;
        }
        let active = self.tabs[self.active].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.tabs.iter().position(|t| t.id == active).unwrap();
    }
    pub fn toggle_pin(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let target = self.pins() - usize::from(tab.pinned);
        self.reorder(index, target);
        self.tabs[target].pinned = !self.tabs[target].pinned;
    }
    fn take(&mut self, index: usize) -> Tab {
        let t = self.tabs.remove(index);
        if index < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        if let Some(active) = self.tabs.get_mut(self.active) {
            active.hidden = None;
        }
        t
    }
    fn attach(&mut self, mut tab: Tab) {
        if let Some(active) = self.tabs.get_mut(self.active) {
            active.hidden = Some(Instant::now());
        }
        self.active = if tab.pinned {
            self.pins()
        } else {
            self.tabs.len()
        };
        tab.hidden = None;
        self.tabs.insert(self.active, tab);
    }
    pub fn move_to(&mut self, index: usize, other: &mut Self) {
        other.attach(self.take(index));
    }
    pub fn remove(&mut self, index: usize) {
        let t = self.take(index);
        self.closed.push(t);
        if self.closed.len() > 20 {
            self.closed.remove(0);
        }
    }
    pub fn close(&mut self) {
        self.remove(self.active);
        if self.tabs.is_empty() {
            self.open(HOME.into());
        }
        self.tabs[self.active].hidden = None;
    }
    pub fn reopen(&mut self) {
        if let Some(mut t) = self.closed.pop() {
            self.next += 1;
            t.id = self.next;
            self.attach(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries() {
        for s in [
            "https://figma.com.evil.org",
            "https://evilfigma.com",
            "http://figma.com",
            "https://figma.com:9443",
        ] {
            assert_eq!(route(s), Route::Web);
        }
        assert_eq!(route("javascript:alert(1)"), Route::Block);
        assert_eq!(route("https://figma.com@evil.org"), Route::Block);
        assert_eq!(
            route("figma://design/x?a=b#c"),
            Route::Tab("https://www.figma.com/design/x?a=b#c".into())
        );
        assert_eq!(route("https://accounts.google.com/o"), Route::Auth);
    }
    #[test]
    fn invalid_session_recovers_home() {
        let path = std::env::temp_dir().join(format!("easel-invalid-{}.json", std::process::id()));
        fs::write(
            &path,
            r#"{"active":999,"tabs":[{"title":"bad","url":"file:///bad"}]}"#,
        )
        .unwrap();
        let s = Session::load(&path);
        assert_eq!(s.tabs[s.active].url, HOME);
        fs::write(&path, r#"{"active":1,"tabs":[{"title":"GPU","url":"chrome://gpu/"},{"title":"A","url":"https://www.figma.com/design/a"},{"title":"B","url":"https://www.figma.com/design/b"}]}"#).unwrap();
        let s = Session::load(&path);
        assert_eq!(s.tabs[s.active].title, "A");
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn cycle_restore() {
        let path = std::env::temp_dir().join(format!("easel-{}.json", std::process::id()));
        let mut s = Session::default();
        s.open(HOME.into());
        s.open("https://www.figma.com/design/x".into());
        s.shift(-1, true);
        assert_eq!(s.active, 0);
        s.close();
        s.reopen();
        assert_eq!(s.tabs[1].id, 3);
        s.shift(1, false);
        assert!(s.tabs[1].hidden.is_some());
        s.open("file:///bad".into());
        s.save(&path).unwrap();
        let mut restored = Session::load(&path);
        fs::remove_file(path).unwrap();
        assert_eq!(restored.tabs.len(), 2);
        assert_eq!(restored.active, 1);
        restored.close();
        restored.close();
        assert_eq!(restored.tabs[0].url, HOME);
    }
}

#[cfg(test)]
mod home_tests {
    use super::*;

    #[test]
    fn opening_a_file_keeps_home() {
        let mut s = Session::default();
        s.open(HOME.into());
        let id = s.tabs[s.active].id;
        let file = "https://www.figma.com/design/KEY/Name";
        s.tabs[s.active].url = file.into();
        s.keep_home(id, HOME, file);
        assert_eq!(s.tabs.len(), 2);
        assert_eq!(s.tabs[s.active].id, id);
        assert_eq!(s.tabs[0].url, HOME);
        s.keep_home(id, HOME, file);
        assert_eq!(s.tabs.len(), 2);
    }
}

#[test]
fn migrate_reorder_pin_and_transfer() {
    let path = std::env::temp_dir().join(format!("windows-{}.json", std::process::id()));
    fs::write(
        &path,
        r#"{"tabs":[{"url":"https://www.figma.com/design/a","title":"Original"}],"active":0}"#,
    )
    .unwrap();
    let mut a = Session::load(&path);
    assert!(!a.tabs[0].pinned);
    a.open(HOME.into());
    a.open("https://www.figma.com/design/b".into());
    let id = a.tabs[2].id;
    a.reorder(2, 1);
    assert_eq!(a.active, 1);
    a.toggle_pin(1);
    a.reorder(0, 2);
    assert_eq!(a.tabs[0].id, id);
    let mut b = Session::default();
    b.namespace(1);
    b.open(HOME.into());
    a.move_to(0, &mut b);
    assert_eq!(b.tabs[b.active].id, id);
    assert_eq!(a.tabs[a.active].title, "Original");
    b.size = Some([950, 660]);
    b.maximized = true;
    Session::save_windows(&path, &[&a, &b]).unwrap();
    let mut windows = Session::windows(&path);
    fs::remove_file(path).unwrap();
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[1].size, b.size);
    assert!(windows[1].maximized && windows[1].tabs[0].pinned);
    assert_ne!(windows[0].tabs[0].id, windows[1].tabs[0].id);
    windows[1].toggle_pin(0);
    assert!(!windows[1].tabs[0].pinned);
}
