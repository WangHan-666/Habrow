//! Runs the real browser against a local server and checks what reaches it.
#![cfg(windows)]

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};

// Requests start late so the filter engine is loaded before them.
const PAGE: &str = "<!doctype html><script>setTimeout(() => {
  const ad = document.createElement('script'); ad.src = '/blocked-ad.js'; document.body.append(ad);
  setTimeout(() => new Image().src = '/normal.png', 1000);
}, 3000)</script><body></body>";

#[test]
fn blocked_request_never_reaches_the_server() {
    let dir = std::env::temp_dir().join(format!("habrow-test-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("filters")).unwrap();
    // Fresh local lists, so the test downloads nothing.
    std::fs::write(dir.join("filters/easylist.txt"), "/blocked-ad.js\n").unwrap();
    std::fs::write(dir.join("filters/easyprivacy.txt"), "! empty\n").unwrap();

    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/", server.local_addr().unwrap().port());
    let (send, paths) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in server.incoming().flatten() {
            let send = send.clone();
            std::thread::spawn(move || {
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let mut header = String::new();
                while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                    header.clear();
                }
                let body = if path == "/" { PAGE } else { "" };
                let _ = write!(
                    &stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = send.send(path);
            });
        }
    });

    let mut browser =
        Command::new(env!("CARGO_BIN_EXE_habrow")).arg(&url).env("HABROW_DATA_DIR", &dir).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut seen = Vec::new();
    while !seen.iter().any(|p| p == "/normal.png") && Instant::now() < deadline {
        if let Ok(path) = paths.recv_timeout(Duration::from_millis(500)) {
            seen.push(path);
        }
    }
    let _ = browser.kill();
    let _ = browser.wait();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(seen.iter().any(|p| p == "/normal.png"), "page did not load normally: {seen:?}");
    assert!(!seen.iter().any(|p| p == "/blocked-ad.js"), "ad request reached the server: {seen:?}");
}
