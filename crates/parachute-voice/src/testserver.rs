//! A loopback HTTP server for tests: answers each request with the next scripted
//! reply and hands back what it received. No real provider is contacted.
//! (Same idea as voxtype's `scripted` fixture in src/transcribe/remote.rs.)

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;
use std::time::Duration;

/// One scripted reply. `chunks` are written with a pause between them, so a
/// client that streams can be told apart from one that waits for the end.
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub chunks: Vec<Vec<u8>>,
    pub pause: Duration,
}

impl Reply {
    pub fn json(status: u16, body: &str) -> Self {
        Self {
            status,
            content_type: "application/json",
            chunks: vec![body.as_bytes().to_vec()],
            pause: Duration::ZERO,
        }
    }

    pub fn audio(chunks: Vec<Vec<u8>>, pause: Duration) -> Self {
        Self {
            status: 200,
            content_type: "application/octet-stream",
            chunks,
            pause,
        }
    }
}

/// What the server received.
pub struct Request {
    pub head: String,
    pub body: Vec<u8>,
}

/// Start the server; returns its base URL and a handle that yields the requests.
pub fn serve(replies: Vec<Reply>) -> (String, JoinHandle<Vec<Request>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut data = Vec::new();
            let mut buf = [0u8; 8192];
            let (head, body_at, len) = loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break (String::new(), 0, 0);
                }
                data.extend_from_slice(&buf[..n]);
                if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&data[..end]).to_string();
                    let len = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    break (head, end + 4, len);
                }
            };
            while data.len() < body_at + len {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
            }
            let body = data.get(body_at..).unwrap_or_default().to_vec();
            seen.push(Request { head, body });
            let total: usize = reply.chunks.iter().map(Vec::len).sum();
            let _ = write!(
                stream,
                "HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n",
                reply.status, reply.content_type
            );
            for c in &reply.chunks {
                let _ = stream.write_all(c);
                let _ = stream.flush();
                std::thread::sleep(reply.pause);
            }
        }
        seen
    });
    (url, handle)
}
