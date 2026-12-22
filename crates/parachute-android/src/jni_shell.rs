//! On-device mode: the same core inside the app, reached through JNI. Kotlin's
//! `Core.nativeRun(host, requestJson)` lands here; the core calls back
//! `host.call(method, argsJson)`, the dispatcher the ADB socket also serves.
//!
//! JNI entry points must export unmangled symbols, so this one module allows `unsafe_code`.
#![allow(unsafe_code)]
use crate::{AndroidPlatform, CallError, Transport};
use jni::JNIEnv;
use jni::objects::{JClass, JObject, JString, JValue};
use jni::sys::jstring;
use parachute_core::{Backend, Program, Session, view};
use serde_json::{Value, json};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The task in flight: its id (chosen by the app) and its stop flag.
static RUNNING: Mutex<Option<(i64, Arc<AtomicBool>)>> = Mutex::new(None);

fn running() -> std::sync::MutexGuard<'static, Option<(i64, Arc<AtomicBool>)>> {
    // The guarded value is a plain pair, so a poisoned lock is still usable.
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

struct Jni<'a, 'l> {
    env: &'a mut JNIEnv<'l>,
    host: &'a JObject<'l>,
}

impl Transport for Jni<'_, '_> {
    fn call(&mut self, method: &str, args: Value) -> Result<Value, CallError> {
        let host = self.host;
        let args = args.to_string();
        // A local frame frees the temporary strings, so a long run does not fill the local reference table.
        let reply = self
            .env
            .with_local_frame(8, |env| -> Result<String, jni::errors::Error> {
                let m = env.new_string(method)?;
                let a = env.new_string(&args)?;
                let r = env.call_method(
                    host,
                    "call",
                    "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&m), JValue::Object(&a)],
                );
                if env.exception_check()? {
                    env.exception_clear()?;
                    return Err(jni::errors::Error::JavaException);
                }
                let s = JString::from(r?.l()?);
                let out: String = env.get_string(&s)?.into();
                Ok(out)
            })
            .map_err(|e| CallError::Lost(e.to_string()))?;
        let v: Value =
            serde_json::from_str(&reply).map_err(|e| CallError::Lost(format!("bad reply: {e}")))?;
        if v["ok"].as_bool() == Some(true) {
            Ok(v["result"].clone())
        } else {
            Err(CallError::Refused(
                v["error"].as_str().unwrap_or("unknown error").to_string(),
            ))
        }
    }
}

/// Requests: {"op":"tree","limit":300} | {"op":"do","program":{...}} | {"op":"call","method":"...","args":{...}}
/// | {"op":"task","id":1,"task":"...","settings":{...}} | {"op":"test_model","settings":{...}}
/// | {"op":"test_jev","key":"..."} | {"op":"prewarm","settings":{...}}.
fn run(transport: Jni, request: &str) -> Value {
    let req: Value = match serde_json::from_str(request) {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "error": e.to_string()}),
    };
    match req["op"].as_str().unwrap_or("") {
        "tree" => {
            let platform = AndroidPlatform::new(transport);
            match &platform.read_error {
                Some(e) => json!({"ok": false, "error": e}),
                None => {
                    json!({"ok": true, "view": view::render(platform.snapshot(), req["limit"].as_u64().unwrap_or(300) as usize)})
                }
            }
        }
        "do" => match Program::parse(&req["program"].to_string()) {
            Err(e) => json!({"ok": false, "error": format!("invalid program: {e}")}),
            Ok(program) => {
                let mut platform = AndroidPlatform::new(transport);
                match Session::new(&program, &mut platform).run() {
                    Ok(stats) => json!({"ok": true, "stats": stats}),
                    Err(failure) => json!({"ok": false, "failure": failure}),
                }
            }
        },
        "call" => {
            let mut t = transport;
            match t.call(
                req["method"].as_str().unwrap_or(""),
                req.get("args").cloned().unwrap_or_else(|| json!({})),
            ) {
                Ok(result) => json!({"ok": true, "result": result}),
                Err(e) => json!({"ok": false, "error": e.text()}),
            }
        }
        "task" => {
            let cancel = Arc::new(AtomicBool::new(false));
            *running() = Some((req["id"].as_i64().unwrap_or(0), Arc::clone(&cancel)));
            let out = crate::ondevice::run_task(transport, &req, cancel);
            *running() = None;
            out
        }
        "test_model" => crate::ondevice::test_model(&req),
        "test_jev" => crate::ondevice::test_jev(&req),
        "turn" => crate::ondevice::turn(&req),
        "prewarm" => crate::ondevice::prewarm(&req),
        other => json!({"ok": false, "error": format!("unknown op {other:?}")}),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_parachute_android_Core_nativeVersion<'l>(
    env: JNIEnv<'l>,
    _class: JClass<'l>,
) -> jstring {
    env.new_string(concat!("parachute-android ", env!("CARGO_PKG_VERSION")))
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Stops task `id` if it is the one running. Safe from any thread; returns at once.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_parachute_android_Core_nativeCancel<'l>(
    _env: JNIEnv<'l>,
    _class: JClass<'l>,
    id: jni::sys::jlong,
) {
    if let Some((running_id, cancel)) = running().as_ref()
        && *running_id == id
    {
        cancel.store(true, Ordering::Relaxed);
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_parachute_android_Core_nativeRun<'l>(
    mut env: JNIEnv<'l>,
    _class: JClass<'l>,
    host: JObject<'l>,
    request: JString<'l>,
) -> jstring {
    let request: String = match env.get_string(&request) {
        Ok(s) => s.into(),
        Err(_) => return std::ptr::null_mut(),
    };
    // A panic must never cross the JNI boundary.
    let out = catch_unwind(AssertUnwindSafe(|| {
        run(
            Jni {
                env: &mut env,
                host: &host,
            },
            &request,
        )
        .to_string()
    }))
    .unwrap_or_else(|_| r#"{"ok":false,"error":"core panicked"}"#.to_string());
    env.new_string(out)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
