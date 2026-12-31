// Keep filenames private and only serve bytes that passed the startup scan.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use tiny_http::{Header, Method, Request, Response, Server};
use ttf_parser::{name_id, Face};
use walkdir::WalkDir;

const ORIGIN: &str = "https://www.figma.com";
const MAX: u64 = 128 * 1024 * 1024;

#[derive(Default)]
struct Catalog {
    files: HashMap<String, (PathBuf, Vec<u8>)>,
    faces: Vec<Value>,
}

fn read(path: &PathBuf) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX {
        return None;
    }
    fs::read(path).ok()
}

fn scan(roots: &[PathBuf]) -> Catalog {
    let mut c = Catalog::default();
    for root in roots {
        for entry in WalkDir::new(root)
            .follow_root_links(false)
            .into_iter()
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.into_path();
            let ext = path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc") {
                continue;
            }
            let Some(data) = read(&path) else { continue };
            let key = format!("/fonts/{}.{}", c.files.len(), ext);
            let before = c.faces.len();
            for index in 0..ttf_parser::fonts_in_collection(&data)
                .unwrap_or(1)
                .min(1024)
            {
                let Ok(face) = Face::parse(&data, index) else {
                    continue;
                };
                let name = |id: u16| {
                    face.names()
                        .into_iter()
                        .filter(|n| n.name_id == id)
                        .find_map(|n| n.to_string())
                };
                let Some(family) =
                    name(name_id::TYPOGRAPHIC_FAMILY).or_else(|| name(name_id::FAMILY))
                else {
                    continue;
                };
                let style = name(name_id::TYPOGRAPHIC_SUBFAMILY)
                    .or_else(|| name(name_id::SUBFAMILY))
                    .unwrap_or("Regular".into());
                let stretch = [0., 50., 62.5, 75., 87.5, 100., 112.5, 125., 150., 200.]
                    [face.width().to_number() as usize];
                let axes: Vec<_> = face.variation_axes().into_iter().map(|a| json!({
                    "tag":a.tag.to_string(),"name":name(a.name_id),"value":a.def_value,
                    "default":a.def_value,"min":a.min_value,"max":a.max_value,"hidden":a.hidden
                })).collect();
                c.faces.push(json!({
                    "family":family, "id":family, "style":style, "name":name(name_id::FULL_NAME),
                    "postscript":name(name_id::POST_SCRIPT_NAME), "weight":face.weight().to_number(),
                    "italic":face.is_italic(), "stretch":stretch, "variationAxes":axes,
                    "path":key, "index":index, "user_installed":!root.starts_with("/usr")
                }));
            }
            if c.faces.len() > before {
                c.files.insert(key, (path, Sha256::digest(&data).to_vec()));
            }
        }
    }
    c
}

fn allowed(req: &Request) -> bool {
    let mut origins = req.headers().iter().filter(|h| h.field.equiv("Origin"));
    origins.next().map(|h| h.value.as_str()) == Some(ORIGIN)
        && origins.next().is_none()
        && req.headers().iter().any(|h| {
            h.field.equiv("Host")
                && matches!(h.value.as_str(), "127.0.0.1:44950" | "localhost:44950")
        })
}

fn serve(req: Request, catalog: &Catalog, listing: &[u8]) {
    if !allowed(&req) {
        let _ = req.respond(Response::empty(403));
        return;
    }
    let (path, query) = req.url().split_once('?').unwrap_or((req.url(), ""));
    let path = path.trim_end_matches('/');
    let (status, mime, bytes) = match (req.method(), path) {
        (&Method::Options, _) => (204, "text/plain", vec![]),
        (&Method::Get, "/figma/font-files" | "/font-files") => {
            (200, "application/json", listing.to_vec())
        }
        (&Method::Get, "/figma/font-file" | "/font-file") => {
            let result = url::form_urlencoded::parse(query.as_bytes())
                .find(|(k, _)| k == "file" || k == "path")
                .and_then(|(_, key)| catalog.files.get(key.as_ref()))
                .and_then(|(path, hash)| {
                    read(path).filter(|data| Sha256::digest(data)[..] == hash[..])
                });
            match result {
                Some(data) => (200, "application/octet-stream", data),
                None => (404, "text/plain", vec![]),
            }
        }
        _ => (404, "text/plain", vec![]),
    };
    let mut reply = Response::from_data(bytes).with_status_code(status as u16);
    for (k, v) in [
        ("Content-Type", mime),
        ("Access-Control-Allow-Origin", ORIGIN),
        ("Access-Control-Allow-Methods", "GET, OPTIONS"),
        (
            "Access-Control-Allow-Headers",
            "Content-Type, X-Requested-With",
        ),
        ("Access-Control-Allow-Private-Network", "true"),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("Server", "FigmaAgent/0.1.0"),
    ] {
        reply.add_header(Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap());
    }
    let _ = req.respond(reply);
}

pub fn start(home: PathBuf) {
    std::thread::spawn(move || {
        let server = match Server::http("127.0.0.1:44950") {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Font service unavailable: {e}");
                return;
            }
        };
        let catalog = scan(&[
            "/usr/share/fonts".into(),
            "/usr/local/share/fonts".into(),
            home.join(".local/share/fonts"),
            home.join(".fonts"),
        ]);
        let listing = serde_json::to_vec(&json!({
            "version":"0.1.0","fonts":catalog.faces,"modified_fonts":[],
            "modified_at":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
            "request_id":1,"elapsed_ms":0
        })).unwrap();
        for req in server.incoming_requests() {
            serve(req, &catalog, &listing);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_origin_and_host() {
        let request = |host: &str, origin: &str| {
            tiny_http::TestRequest::new()
                .with_header(Header::from_bytes("Host", host).unwrap())
                .with_header(Header::from_bytes("Origin", origin).unwrap())
        };
        let local = "127.0.0.1:44950";
        assert!(allowed(&request(local, ORIGIN).into()));
        assert!(!allowed(
            &request(local, "https://www.figma.com.example.org").into()
        ));
        assert!(!allowed(&request("example.org", ORIGIN).into()));
        assert!(!allowed(
            &request(local, ORIGIN)
                .with_header(Header::from_bytes("Origin", ORIGIN).unwrap())
                .into()
        ));
        assert!(!allowed(&tiny_http::TestRequest::new().into()));
    }
    #[test]
    fn rejects_invalid_fonts_and_links() {
        let dir = std::env::temp_dir().join(format!("easel-fonts-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("fake.TTF"), b"invalid").unwrap();
        std::os::unix::fs::symlink("/usr/share/fonts", dir.join("link")).unwrap();
        assert!(scan(std::slice::from_ref(&dir)).files.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn dejavu_when_installed() {
        let p = PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
        if p.exists() {
            let c = scan(&[p]);
            assert_eq!(c.faces[0]["family"], "DejaVu Sans");
            assert!(c.files.contains_key("/fonts/0.ttf"));
        }
    }
}
