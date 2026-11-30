//! Helpers shared by tests.

use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A one-shot HTTP server on localhost that answers the first request with `status` and a
/// JSON `body`, then closes. Returns its base URL (`http://127.0.0.1:<port>`).
pub async fn stub_http(status: u16, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0u8; 64 * 1024];
            let _ = socket.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 {status} Upstream\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    format!("http://{addr}")
}

/// Like `stub_http`, and also hands back the request it received (request line, headers
/// and body as sent), so a test can check what a client asked for.
pub async fn stub_http_seeing(
    status: u16,
    body: &'static str,
    extra_headers: &'static str,
) -> (String, tokio::sync::oneshot::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (seen, request) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0u8; 64 * 1024];
            let read = socket.read(&mut buf).await.unwrap_or(0);
            let _ = seen.send(String::from_utf8_lossy(&buf[..read]).into_owned());
            let response = format!(
                "HTTP/1.1 {status} Upstream\r\nContent-Type: text/plain\r\n{extra_headers}\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (format!("http://{addr}"), request)
}

/// A stub that answers one request per body, in order, and hands back each request line.
pub async fn stub_http_sequence(
    answers: Vec<(u16, &'static str)>,
) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (seen, requests) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        for (status, body) in answers {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buf = vec![0u8; 64 * 1024];
            let read = socket.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..read]).into_owned();
            let _ = seen.send(request.lines().next().unwrap_or_default().to_string());
            let response = format!(
                "HTTP/1.1 {status} Upstream\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (format!("http://{addr}"), requests)
}

/// The production module tree: every file reachable from `main.rs` through `mod` items
/// that are not gated on `test`. Test modules and test helpers are left out by how they are
/// declared, whatever their file names.
fn walk(file: &Path, out: &mut Vec<PathBuf>) {
    out.push(file.to_path_buf());
    let text = std::fs::read_to_string(file).unwrap();
    let stem = file.file_stem().unwrap().to_string_lossy();
    let dir = if matches!(stem.as_ref(), "main" | "lib" | "mod") {
        file.parent().unwrap().to_path_buf()
    } else {
        file.with_extension("")
    };
    let mut test_gated = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("#[cfg(") {
            test_gated = line.contains("test");
            continue;
        }
        let decl = line
            .strip_prefix("pub(crate) ")
            .or_else(|| line.strip_prefix("pub(super) "))
            .or_else(|| line.strip_prefix("pub "))
            .unwrap_or(line);
        if let Some(name) = decl.strip_prefix("mod ").and_then(|r| r.strip_suffix(';')) {
            if !test_gated {
                let flat = dir.join(format!("{name}.rs"));
                let nested = dir.join(name).join("mod.rs");
                walk(if flat.exists() { &flat } else { &nested }, out);
            }
        }
        if !line.starts_with("#[") {
            test_gated = false;
        }
    }
}

/// Every production source file, from `src/main.rs` down.
pub fn production_sources() -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"),
        &mut files,
    );
    assert!(files.len() > 50, "walked the module tree: {}", files.len());
    files
}

/// A production file's code without its inline `#[cfg(test)] mod … { … }` block (which
/// sits at the end of the file by convention).
pub fn production_code(file: &Path) -> String {
    let text = std::fs::read_to_string(file).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines
        .windows(2)
        .position(|w| {
            w[0].trim().starts_with("#[cfg(")
                && w[0].contains("test")
                && w[1].trim_end().ends_with('{')
                && w[1].trim_start().starts_with("mod ")
        })
        .unwrap_or(lines.len());
    lines[..cut].join("\n")
}

/// Keep a second tracing dispatcher alive for the whole test process. With exactly one
/// dispatcher registered, tracing-core asks only the *registering thread's* default
/// subscriber whether a log site is interesting; a test thread with no subscriber that
/// reaches a site first then caches it as "never", and another thread's log capture
/// silently sees nothing. With two, every live dispatcher is asked.
pub fn keep_tracing_interest_shared() {
    static SECOND: std::sync::OnceLock<tracing::Dispatch> = std::sync::OnceLock::new();
    SECOND.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
}

/// A stub that answers one connection per entry of `answers` with exactly those bytes
/// (status line, headers and body as written), then stops. Hands back each request as sent.
pub async fn stub_http_script(
    answers: Vec<Vec<u8>>,
) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (seen, requests) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        for answer in answers {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buf = vec![0u8; 64 * 1024];
            let read = socket.read(&mut buf).await.unwrap_or(0);
            let _ = seen.send(String::from_utf8_lossy(&buf[..read]).into_owned());
            // The client may hang up once it has seen enough.
            let _ = socket.write_all(&answer).await;
            let _ = socket.shutdown().await;
        }
    });
    (format!("http://{addr}"), requests)
}

/// A redirect to `location`, as `stub_http_script` sends it.
pub fn redirect_to(location: &str) -> Vec<u8> {
    format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .into_bytes()
}

/// A 200 with `body`, declaring its length or (`declared: false`) ending when the
/// connection closes.
pub fn ok_with(body: &[u8], declared: bool) -> Vec<u8> {
    let length = if declared {
        format!("Content-Length: {}\r\n", body.len())
    } else {
        String::new()
    };
    let mut answer = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{length}Connection: close\r\n\r\n"
    )
    .into_bytes();
    answer.extend_from_slice(body);
    answer
}
