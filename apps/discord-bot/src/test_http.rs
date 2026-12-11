//! Loopback HTTP fixtures (copied from `vidcue-providers/src/test_http.rs`, which is private).
//! Every request is checked for a Cookie header: public-service paths must never send one.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Serves `handler(full request text) -> (status, body)` on 127.0.0.1 until dropped. Returns
/// the base URL and every request received.
pub async fn serve(
    handler: impl Fn(&str) -> (u16, Vec<u8>) + Send + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut request = Vec::new();
            let mut chunk = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") && request.len() < 64 * 1024 {
                match stream.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&chunk[..n]),
                }
            }
            let request = String::from_utf8_lossy(&request).into_owned();
            assert!(
                !request.to_ascii_lowercase().contains("\ncookie:"),
                "a Cookie header was sent"
            );
            let (status, body) = handler(&request);
            log.lock().unwrap().push(request);
            let mut response = format!(
                "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .into_bytes();
            response.extend_from_slice(&body);
            let _ = stream.write_all(&response).await;
        }
    });
    (base, seen)
}

/// Writes an executable test script without risking `ETXTBSY` ("Text file busy").
///
/// Writing the script from this process would briefly hold a write handle on it. Tests in other
/// threads spawn processes (ffmpeg, fake tools) at the same time, and a child forked in that
/// window keeps the handle until it execs, so running the script can fail. Here the content goes
/// to a sibling file that is never executed, and a separate `cp` process creates the script, so
/// this process never has the script open for writing.
pub fn write_executable(path: &std::path::Path, contents: &str) {
    use std::os::unix::fs::PermissionsExt;
    let source = path.with_extension("src");
    std::fs::write(&source, contents).unwrap();
    let status = std::process::Command::new("cp")
        .arg("--")
        .arg(&source)
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "cp failed for {}", path.display());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}
