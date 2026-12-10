//! Tiny static file server for the gallery (localhost only, Range support for media seeking).

use anyhow::Result;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};

fn mime(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "json" => "application/json",
        "js" => "text/javascript",
        "png" => "image/png",
        "glb" => "model/gltf-binary",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "wasm" => "application/wasm",
        "jsonl" => "application/x-ndjson",
        _ => "application/octet-stream",
    }
}

fn safe_join(root: &Path, url_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(url_path.split('?').next().unwrap_or("/"));
    let rel = Path::new(decoded.trim_start_matches('/'));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None; // no "..", no absolute paths
    }
    let p = root.join(rel);
    Some(if p.is_dir() { p.join("index.html") } else { p })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn handle(mut s: TcpStream, root: &Path) -> Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut range: Option<(u64, Option<u64>)> = None;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h == "\r\n" {
            break;
        }
        let lower = h.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("range: bytes=") {
            let v = v.trim();
            if let Some((a, b)) = v.split_once('-') {
                if let Ok(a) = a.parse() {
                    range = Some((a, b.parse().ok()));
                }
            }
        }
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let file = safe_join(root, path).filter(|p| p.is_file());
    let Some(file) = file else {
        s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found")?;
        return Ok(());
    };
    let mut f = std::fs::File::open(&file)?;
    let len = f.metadata()?.len();
    let (status, start, end) = match range {
        Some((a, b)) if a < len => ("206 Partial Content", a, b.unwrap_or(len - 1).min(len - 1)),
        _ => ("200 OK", 0, len.saturating_sub(1)),
    };
    let n = if len == 0 { 0 } else { end - start + 1 };
    let mut hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {n}\r\nAccept-Ranges: bytes\r\nCache-Control: no-cache\r\nConnection: close\r\n",
        mime(&file)
    );
    if status.starts_with("206") {
        hdr += &format!("Content-Range: bytes {start}-{end}/{len}\r\n");
    }
    hdr += "\r\n";
    s.write_all(hdr.as_bytes())?;
    if method != "HEAD" && n > 0 {
        f.seek(SeekFrom::Start(start))?;
        std::io::copy(&mut f.take(n), &mut s)?;
    }
    Ok(())
}

pub fn serve(root: &Path, port: u16) -> Result<()> {
    let root = root.canonicalize()?;
    // Use the requested port if free, else the next free one above it, else any free port.
    let l = (port..port.saturating_add(100))
        .find_map(|p| TcpListener::bind(("127.0.0.1", p)).ok())
        .map_or_else(|| TcpListener::bind(("127.0.0.1", 0)), Ok)?;
    let actual = l.local_addr()?.port();
    if actual != port {
        eprintln!("port {port} is in use, using {actual} instead");
    }
    eprintln!("gallery: http://127.0.0.1:{actual}/  (serving {})", root.display());
    for s in l.incoming().flatten() {
        let root = root.clone();
        std::thread::spawn(move || {
            let _ = handle(s, &root);
        });
    }
    Ok(())
}
