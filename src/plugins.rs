use serde_json::Value;
use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

fn read(path: &Path, limit: u64) -> Result<String, String> {
    if !path.is_file() {
        return Err("Missing or invalid plugin file".into());
    }
    let mut s = String::new();
    fs::File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_string(&mut s))
        .map_err(|e| e.to_string())?;
    if s.len() as u64 > limit {
        return Err("Plugin file too large".into());
    }
    Ok(s)
}

fn asset(dir: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err("Plugin paths must stay inside the plugin folder".into());
    }
    let file = dir.join(path).canonicalize().map_err(|e| e.to_string())?;
    if !file.starts_with(dir) || !file.is_file() {
        return Err("Invalid plugin path".into());
    }
    Ok(file)
}
/// What a manifest says, with paths resolved next to it
struct Manifest {
    name: String,
    id: Option<String>,
    main: PathBuf,
    ui: Ui,
    /// Editors it runs in: "figma", "figjam", "dev", "slides", "buzz"
    editor_types: Vec<String>,
    /// Its menu's commands as (text, command), submenus flattened into
    /// "Submenu › Command", and None for a separator. Empty if it has no
    /// menu
    commands: Vec<Option<(String, String)>>,
}

enum Ui {
    None,
    /// One page, the plugin's `__html__`
    Page(PathBuf),
    /// Named pages, its `__uiFiles__`
    Pages(Vec<(String, PathBuf)>),
}

/// Reads and checks the manifest at `path`
fn read_manifest(path: &Path) -> Result<Manifest, String> {
    let text = read(path, 256 * 1024)?;
    let json: Value = serde_json::from_str(&text)
        .map_err(|error| format!("manifest.json isn't valid JSON: {error}"))?;
    let parent = path
        .parent()
        .ok_or("Invalid manifest")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let dir = parent.as_path();
    if path.file_name() != Some("manifest.json".as_ref()) || asset(dir, "manifest.json")? != path {
        return Err("Select a regular manifest.json".into());
    }
    let name = json["name"].as_str().filter(|name| !name.trim().is_empty());
    let name = name.ok_or("manifest.json has no name")?.trim().to_owned();
    if json["containsWidget"].as_bool() == Some(true) || json.get("widgetApi").is_some() {
        return Err("Widgets aren't supported, only plugins".into());
    }
    let main = json["main"].as_str().ok_or("manifest.json has no main")?;
    let ui = match &json["ui"] {
        Value::String(page) => Ui::Page(asset(dir, page)?),
        Value::Object(pages) => Ui::Pages(
            pages
                .iter()
                .map(|(name, page)| {
                    Ok((
                        name.clone(),
                        asset(dir, page.as_str().ok_or("Invalid UI path")?)?,
                    ))
                })
                .collect::<Result<_, String>>()?,
        ),
        _ => Ui::None,
    };
    let editor_types = match json["editorType"].as_array() {
        Some(types) => types
            .iter()
            .filter_map(|t| t.as_str().map(str::to_owned))
            .collect(),
        None => vec!["figma".to_owned()],
    };
    let mut commands = Vec::new();
    if let Some(menu) = json["menu"].as_array() {
        flatten_menu(menu, "", &mut commands);
    }
    Ok(Manifest {
        name,
        id: json["id"].as_str().map(str::to_owned),
        main: asset(dir, main)?,
        ui,
        editor_types,
        commands,
    })
}

fn flatten_menu(menu: &[Value], prefix: &str, commands: &mut Vec<Option<(String, String)>>) {
    for item in menu {
        if item["separator"].as_bool() == Some(true) {
            commands.push(None);
            continue;
        }
        let Some(name) = item["name"].as_str() else {
            continue;
        };
        let text = format!("{prefix}{name}");
        if let Some(submenu) = item["menu"].as_array() {
            flatten_menu(submenu, &format!("{text} › "), commands);
        } else if let Some(command) = item["command"].as_str() {
            commands.push(Some((text, command.to_owned())));
        }
    }
}
fn script(manifest: &Manifest, command: Option<String>) -> Result<String, String> {
    let mut remaining = 16 * 1024 * 1024;
    let mut read = |path: &Path| {
        let s = read(path, remaining)?;
        remaining -= s.len() as u64;
        Ok::<_, String>(s)
    };
    let code = read(&manifest.main)?;
    let (html, ui_files) = match &manifest.ui {
        Ui::None => (Value::Null, Value::Null),
        Ui::Page(page) => (Value::String(read(page)?), Value::Null),
        Ui::Pages(pages) => {
            let mut files = serde_json::Map::new();
            for (name, page) in pages {
                files.insert(name.clone(), Value::String(read(page)?));
            }
            (Value::Null, Value::Object(files))
        }
    };
    let spec = serde_json::json!({
        "name": manifest.name,
        // Keeps each plugin's `figma.clientStorage` apart
        "storage": manifest.id.clone().unwrap_or_else(|| manifest.name.clone()),
        "editorTypes": manifest.editor_types,
        "command": command.unwrap_or_default(),
        "html": html,
        "uiFiles": ui_files,
    });
    // The code goes in as written, not through `eval`, which Figma's
    // content security policy may block. A new line ends a last `//`
    // comment
    let runner = RUNNER_JS.replace("__FIND_HOST__", FIND_HOST_JS);
    Ok(format!(
        "({runner})({spec}, function (figma, __html__, __uiFiles__, setTimeout, setInterval, clearTimeout, clearInterval) {{\n{code}\n}})"
    ))
}
pub const FIND_HOST_JS: &str = r#"() => {
  const chunks = globalThis.rspackChunk_figma_web_bundler ?? globalThis.webpackChunk_figma_web_bundler;
  let require;
  try {
    chunks?.push([[Symbol("easel")], {}, (r) => { require = r; }]);
  } catch {}
  if (!require?.m) return null;
  const id = Object.keys(require.m).find((id) => String(require.m[id]).includes("Did not close the previous plugin"));
  if (id == null) return null;
  const fns = Object.values(require(id)).filter((v) => typeof v === "function");
  const text = (fn) => Function.prototype.toString.call(fn);
  const host = {
    isConsole: fns.find((fn) => /^function \w*\(\)\{return \w+\?\.type==="global"\}$/.test(text(fn))),
    close: fns.find((fn) => text(fn).includes("closePluginFunc") && text(fn).includes('"global"===')),
    reset: fns.find((fn) => text(fn).includes("resetGlobalPluginAPI?.(")),
  };
  return host.isConsole && host.close && host.reset ? host : null;
}"#;
const RUNNER_JS: &str = r#"(spec, main) => {
  const host = window.__easelPluginHost ??= (__FIND_HOST__)();
  const alive = (api) => {
    try {
      return api != null && api.currentPage != null;
    } catch {
      return false;
    }
  };
  // A new API, unless a plugin from Figma's menu holds it
  const renew = () => {
    if (!host?.isConsole()) return;
    host.close();
    host.reset();
  };

  // The stand-in for a running plugin from Figma's menu
  const isStandIn = (api) => {
    try {
      api.ui.onmessage;
      return false;
    } catch (error) {
      return /developer tools console/.test(error?.message ?? "");
    }
  };

  const begin = (api) => {
  const PRODUCTS = { figma: "Figma Design", figjam: "FigJam", dev: "Dev Mode", slides: "Figma Slides", buzz: "Figma Buzz" };
  if (!spec.editorTypes.includes(api.editorType)) {
    api.notify(`${spec.name} doesn't run in ${PRODUCTS[api.editorType] ?? api.editorType}`, { error: true });
    return "ok";
  }

  const handlers = { run: new Set(), close: new Set() };
  const forwarded = [];
  const timers = new Set();
  let closed = false;
  let watch;
  const close = () => {
    if (closed) return;
    closed = true;
    clearInterval(watch);
    if (window.__easelClosePlugin === close) delete window.__easelClosePlugin;
    for (const handler of handlers.close) {
      try { handler(); } catch (error) { console.error(error); }
    }
    for (const [type, handler] of forwarded) {
      try { api.off(type, handler); } catch {}
    }
    for (const [id, clear] of timers) clear(id);
    try { api.ui.close(); } catch {}
    renew();
  };
  window.__easelClosePlugin = close;
  // Closing the plugin's window closes the API. Its close handlers still
  // run, and its timers stop
  watch = setInterval(() => { if (!alive(api)) close(); }, 1000);

  const listen = (type, handler, once) => {
    if (type in handlers) {
      const wrapped = once ? (...args) => { handlers[type].delete(wrapped); handler(...args); } : handler;
      wrapped.original = handler;
      handlers[type].add(wrapped);
      return;
    }
    if (once) api.once(type, handler);
    else api.on(type, handler);
    forwarded.push([type, handler]);
  };
  // The console API has no `clientStorage` (it has no plugin ID). Keep
  // each plugin's in figma.com's IndexedDB instead, which clones values
  // like Figma does
  const storagePrefix = `${spec.storage}:`;
  const storage = (mode, use) =>
    new Promise((resolve, reject) => {
      const open = indexedDB.open("easel-plugins", 1);
      open.onupgradeneeded = () => open.result.createObjectStore("clientStorage");
      open.onerror = () => reject(open.error);
      open.onsuccess = () => {
        const db = open.result;
        const request = use(db.transaction("clientStorage", mode).objectStore("clientStorage"));
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
        request.transaction.oncomplete = () => db.close();
      };
    });
  const failed = (error) => {
    console.error(error);
    api.notify(`${spec.name}: ${error?.message ?? error}`, { error: true });
  };
  const overrides = {
    command: spec.command,
    parameters: { on() {}, off() {}, once() {} },
    closePlugin(message) {
      if (message) api.notify(String(message));
      close();
    },
    showUI(html, options) {
      return api.showUI(html, { title: spec.name, ...options });
    },
    on: (type, handler) => listen(type, handler, false),
    once: (type, handler) => listen(type, handler, true),
    off(type, handler) {
      if (type in handlers) {
        for (const wrapped of handlers[type]) if (wrapped.original === handler) handlers[type].delete(wrapped);
        return;
      }
      api.off(type, handler);
    },
    clientStorage: {
      getAsync: (key) => storage("readonly", (store) => store.get(storagePrefix + key)),
      setAsync: async (key, value) => {
        await storage("readwrite", (store) => store.put(value, storagePrefix + key));
      },
      deleteAsync: async (key) => {
        await storage("readwrite", (store) => store.delete(storagePrefix + key));
      },
      keysAsync: async () => {
        const keys = await storage("readonly", (store) => store.getAllKeys());
        return keys.filter((key) => String(key).startsWith(storagePrefix)).map((key) => key.slice(storagePrefix.length));
      },
    },
  };
  // Over an empty object: the API's own properties are frozen, and a proxy
  // of it would have to return them unchanged
  const figma = new Proxy({}, {
    get(_, key) {
      if (Object.hasOwn(overrides, key)) return overrides[key];
      const value = Reflect.get(api, key);
      return typeof value === "function" ? value.bind(api) : value;
    },
    set: (_, key, value) => Reflect.set(api, key, value),
    has: (_, key) => Object.hasOwn(overrides, key) || Reflect.has(api, key),
  });
  const timer = (start, clear) => (...args) => {
    const id = start(...args);
    timers.add([id, clear]);
    return id;
  };

  try {
    main(
      figma,
      spec.html ?? undefined,
      spec.uiFiles ?? undefined,
      timer(window.setTimeout.bind(window), window.clearTimeout.bind(window)),
      timer(window.setInterval.bind(window), window.clearInterval.bind(window)),
      window.clearTimeout.bind(window),
      window.clearInterval.bind(window),
    );
  } catch (error) {
    failed(error);
    close();
    return "ok";
  }
  // Like Figma: `run` comes after the code has set up its handlers
  window.setTimeout(() => {
    for (const handler of handlers.run) {
      try {
        Promise.resolve(handler({ command: spec.command, parameters: undefined })).catch(failed);
      } catch (error) {
        failed(error);
      }
    }
  });
  return "ok";
  };

  let api = window.figma;
  if (api == null) return "unavailable";
  window.__easelClosePlugin?.();
  if (isStandIn(api)) {
    if (!host) return "unavailable";
    // Its closing finishes later; then a new API takes its place
    (async () => {
      try {
        await host.close({});
      } catch {}
      host.reset();
      const fresh = window.figma;
      if (alive(fresh) && !isStandIn(fresh)) begin(fresh);
      else console.error(`Easel: couldn't start ${spec.name} after closing the open plugin`);
    })();
    return "ok";
  }
  if (host) {
    renew();
    api = window.figma;
  }
  if (!alive(api)) return host ? "unavailable" : "reload";
  return begin(api);
}"#;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub id: u64,
    pub name: String,
    path: PathBuf,
    pub commands: Vec<(String, String)>,
}

impl Entry {
    pub fn script(&self, index: usize) -> Result<String, String> {
        let manifest = read_manifest(&self.path)?;
        let command = self.commands.get(index).map(|(_, c)| c.clone());
        if manifest.name != self.name
            || manifest.commands.iter().flatten().ne(self.commands.iter())
            || (!self.commands.is_empty() && command.is_none())
        {
            return Err("Manifest changed. Import again.".into());
        }
        let js = script(&manifest, command)?;
        Ok(format!(
            r#"(()=>{{if(location.origin!=="https://www.figma.com" || !/^\/(design|file|board|slides|buzz)\//.test(location.pathname))return;
 const status={js};
 if(status!=="ok")alert("Easel needs a loaded, editable file. Try reloading the tab.");
 }})()"#
        ))
    }
}
pub fn load(file: &Path) -> Result<Vec<Entry>, String> {
    match fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.to_string()),
    }
}
pub fn update(file: &Path, import: Option<PathBuf>, remove: u64) -> Result<(), String> {
    let mut entries = load(file)?;
    if let Some(path) = import {
        let m = read_manifest(&path)?;
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        entries.retain(|e| e.path != path);
        entries.push(Entry {
            id,
            name: m.name,
            path,
            commands: m.commands.into_iter().flatten().collect(),
        });
    } else {
        entries.retain(|e| e.id != remove)
    }
    let tmp = file.with_extension("tmp");
    fs::write(
        &tmp,
        serde_json::to_vec(&entries).map_err(|e| e.to_string())?,
    )
    .and_then(|_| fs::rename(tmp, file))
    .map_err(|e| e.to_string())
}

#[test]
fn registry_and_confinement() {
    let dir = std::env::temp_dir().join(format!("easel-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("plugins.json");
    let path = dir.join("manifest.json");
    fs::write(dir.join("main.js"), "figma.closePlugin()").unwrap();
    fs::write(
        &path,
        r#"{"name":"Test","main":"main.js","menu":[{"name":"One","command":"1"}]}"#,
    )
    .unwrap();
    for _ in 0..2 {
        update(&file, Some(path.clone()), 0).unwrap()
    }
    let list = load(&file).unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].script(0).unwrap().contains("figma.closePlugin()"));
    assert!(list[0].script(1).is_err());
    std::os::unix::fs::symlink("/etc/hosts", dir.join("outside")).unwrap();
    for p in ["../main.js", "/etc/hosts", "outside"] {
        assert!(asset(&dir, p).is_err())
    }
    update(&file, None, list[0].id).unwrap();
    assert!(load(&file).unwrap().is_empty());
    fs::remove_dir_all(dir).unwrap();
}
