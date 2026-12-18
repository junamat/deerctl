mod hid;
mod proto;

use hid::Device;
use serde_json::{json, Value};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::{env, fs, process};
use tiny_http::{Header, Method, Request, Response, Server};

const INDEX_HTML: &str = include_str!("../web/index.html");
const DEFAULT_PORT: u16 = 7575;

fn config_dir() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("deerctl")
}

fn profiles_dir() -> PathBuf {
    let d = config_dir().join("profiles");
    let _ = fs::create_dir_all(&d);
    d
}

fn safe_name(name: &str) -> Option<String> {
    let n = name.trim();
    let ok = !n.is_empty()
        && n.len() <= 64
        && !n.starts_with('.')
        && n.chars().all(|c| c.is_alphanumeric() || " _-.()".contains(c));
    ok.then(|| n.to_string())
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = std::str::from_utf8(&b[i + 1..i + 3]).map_err(|_| ()).and_then(|h| u8::from_str_radix(h, 16).map_err(|_| ())) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn json_resp(code: u16, v: &Value) -> Response<io::Cursor<Vec<u8>>> {
    Response::from_data(serde_json::to_vec(v).unwrap())
        .with_status_code(code)
        .with_header(Header::from_bytes("Content-Type", "application/json").unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
}

fn err_resp(code: u16, msg: impl ToString) -> Response<io::Cursor<Vec<u8>>> {
    json_resp(code, &json!({ "error": msg.to_string() }))
}

fn read_body(req: &mut Request) -> Result<Value, String> {
    let mut s = String::new();
    req.as_reader().take(4 << 20).read_to_string(&mut s).map_err(|e| e.to_string())?;
    serde_json::from_str(&s).map_err(|e| format!("bad JSON: {e}"))
}

fn list_profiles() -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(profiles_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".json").map(str::to_string))
        .collect();
    v.sort();
    v
}

fn handle(mut req: Request) {
    let url = req.url().to_string();
    let path = url.split_once('?').map_or(url.as_str(), |(p, _)| p);
    let method = req.method().clone();

    let resp = match (&method, path) {
        (Method::Get, "/") | (Method::Get, "/index.html") => Response::from_data(INDEX_HTML.as_bytes().to_vec())
            .with_header(Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap()),

        (Method::Get, "/api/profiles") => json_resp(200, &json!(list_profiles())),

        (m, p) if p.starts_with("/api/profiles/") => {
            let raw = percent_decode(&p["/api/profiles/".len()..]);
            match safe_name(&raw) {
                None => err_resp(400, "invalid profile name"),
                Some(name) => {
                    let file = profiles_dir().join(format!("{name}.json"));
                    match *m {
                        Method::Get => match fs::read(&file) {
                            Ok(b) => Response::from_data(b)
                                .with_header(Header::from_bytes("Content-Type", "application/json").unwrap()),
                            Err(_) => err_resp(404, "not found"),
                        },
                        Method::Put => match read_body(&mut req) {
                            Ok(v) => match fs::write(&file, serde_json::to_vec_pretty(&v).unwrap()) {
                                Ok(_) => json_resp(200, &json!({ "saved": name })),
                                Err(e) => err_resp(500, e),
                            },
                            Err(e) => err_resp(400, e),
                        },
                        Method::Delete => match fs::remove_file(&file) {
                            Ok(_) => json_resp(200, &json!({ "deleted": name })),
                            Err(e) => err_resp(404, e),
                        },
                        _ => err_resp(405, "method not allowed"),
                    }
                }
            }
        }

        _ => err_resp(404, "not found"),
    };
    let _ = req.respond(resp);
}

fn serve(port: u16, open: bool) {
    let addr = format!("127.0.0.1:{port}");
    let server = Server::http(&addr).unwrap_or_else(|e| {
        eprintln!("cannot bind {addr}: {e}");
        process::exit(1)
    });
    let url = format!("http://{addr}/");
    println!("deerctl UI at {url}  (profiles: {})", profiles_dir().display());
    if open {
        let _ = process::Command::new("xdg-open").arg(&url).spawn();
    }
    for req in server.incoming_requests() {
        handle(req);
    }
}

fn load_json(p: &Path) -> Value {
    let s = fs::read_to_string(p).unwrap_or_else(|e| {
        eprintln!("{}: {e}", p.display());
        process::exit(1)
    });
    serde_json::from_str(&s).unwrap_or_else(|e| {
        eprintln!("{}: bad JSON: {e}", p.display());
        process::exit(1)
    })
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let port = args
        .iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();

    match pos.first().map(|s| s.as_str()) {
        None | Some("serve") => serve(port, !flag("--no-open")),
        Some("info") => match Device::open().and_then(|mut d| proto::identity(&mut d).map(|i| (d, i))) {
            Ok((d, i)) => println!("{} @ {}\n{}", d.name, d.path.display(), serde_json::to_string_pretty(&i).unwrap()),
            Err(e) => {
                eprintln!("error: {e}");
                process::exit(1)
            }
        },
        Some("apply") => {
            let Some(file) = pos.get(1) else {
                eprintln!("usage: deerctl apply <profile.json> [--force]");
                process::exit(2)
            };
            let profile = load_json(Path::new(file.as_str()));
            match Device::open().and_then(|mut d| proto::apply_profile(&mut d, &profile, flag("--force"))) {
                Ok(r) => println!("{r}"),
                Err(e) => {
                    eprintln!("error: {e}");
                    process::exit(1)
                }
            }
        }
        Some("dump") => {
            let Some(file) = pos.get(1) else {
                eprintln!("usage: deerctl dump <profile.json>");
                process::exit(2)
            };
            let profile = load_json(Path::new(file.as_str()));
            let hex = |p: &[u8]| p.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join("");
            let mut rtps = vec![];
            for (key, id) in proto::LAYERS {
                let mut slots = proto::layer_from_json(profile.get(key));
                if id == 1 {
                    if let Some(s) = proto::parse_socd(&profile) {
                        rtps = proto::apply_socd_slots(&mut slots, &s);
                    }
                }
                for chunk in 1..=proto::CHUNKS {
                    let p = proto::remap_packet(&slots, chunk, id);
                    println!("{}", hex(&p));
                }
            }
            for (n, code) in rtps {
                let (a, b) = proto::rtp_packets(n, code);
                println!("{}\n{}", hex(&a), hex(&b));
            }
        }
        Some("import") => {
            let Some(file) = pos.get(1) else {
                eprintln!("usage: deerctl import <export.json> [name]");
                process::exit(2)
            };
            let v = load_json(Path::new(file.as_str()));
            let stem = Path::new(file.as_str()).file_stem().and_then(|s| s.to_str()).unwrap_or("imported").to_string();
            let name = pos.get(2).map(|s| s.to_string()).or_else(|| v["showName"].as_str().map(str::to_string)).unwrap_or(stem);
            let Some(name) = safe_name(&name) else {
                eprintln!("invalid profile name: {name}");
                process::exit(2)
            };
            let dst = profiles_dir().join(format!("{name}.json"));
            fs::write(&dst, serde_json::to_vec_pretty(&v).unwrap()).expect("write profile");
            println!("imported -> {}", dst.display());
        }
        Some(_) => {
            eprintln!(
                "deerctl — DrunkDeer A75 driver\n\n  deerctl [serve] [--port N] [--no-open]   web UI (default)\n  deerctl info                              show keyboard identity\n  deerctl apply <profile.json> [--force]    write keymap layers\n  deerctl import <export.json> [name]       add web-driver export to profiles"
            );
            process::exit(2)
        }
    }
}
