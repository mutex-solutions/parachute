//! A model server that repeats the key in its error must not get it into the outcome of an
//! on-device run: the app stores that outcome and writes it to the system log.
use parachute_android::{CallError, Transport, ondevice};
use serde_json::{Value, json};
use std::io::{Read, Write};

const KEY: &str = "synthetic-privacy-marker";

/// A phone that shows one empty screen.
struct Phone;
impl Transport for Phone {
    fn call(&mut self, method: &str, _: Value) -> Result<Value, CallError> {
        Ok(match method {
            "apps" => json!({"apps": []}),
            "observe" => json!({"app": "test.app", "gen": 1, "nodes": []}),
            _ => json!({}),
        })
    }
}

#[test]
fn a_key_echoed_by_the_model_server_is_not_in_the_outcome() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { return };
            let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(300)));
            while s.read(&mut [0; 8192]).is_ok_and(|n| n > 0) {}
            let body = format!(r#"{{"error":{{"message":"Incorrect API key provided: {KEY}"}}}}"#);
            let _ = write!(
                s,
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let request = json!({
        "settings": {"base_url": base, "model": "demo", "key": KEY, "api": "openai"},
        "task": "read the screen",
        "max_turns": 1,
    });
    let reply = ondevice::run_task(Phone, &request, Default::default());
    assert_eq!(reply["outcome"]["end"], "model_error", "{reply}");
    let summary = reply["outcome"]["summary"].as_str().unwrap();
    // The app reads the status to say what to do.
    assert!(summary.contains("HTTP 401"), "{summary}");
    assert!(!reply.to_string().contains(KEY), "{reply}");
}
