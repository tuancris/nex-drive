//! The Android app's native library: the same core as on Windows, driven with JSON over JNI.
//! The Kotlin side is `android/app/src/main/java/io/github/tuancris/nexdrive/Native.kt`.
pub mod app;
mod java;

use app::App;
use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JObject, JString};
use jni::sys::{jboolean, jobjectArray, jstring};
use std::sync::OnceLock;

static APP: OnceLock<App> = OnceLock::new();

fn text(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_tuancris_nexdrive_Native_start(mut env: JNIEnv, class: JClass, dir: JString, device: JString, english: jboolean) {
    java::remember(&env, &class);
    let (dir, device) = (text(&mut env, &dir), text(&mut env, &device));
    APP.get_or_init(|| {
        nex_telegram::set_device(&device);
        App::start(dir.into(), java::sys(), english != 0)
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_tuancris_nexdrive_Native_send(mut env: JNIEnv, _: JClass, cmd: JString) {
    let s = text(&mut env, &cmd);
    if let Some(a) = APP.get() {
        a.send(&s);
    }
}

/// The manifest as JSON if it is signed and newer than this version, an empty string if there is nothing new,
/// `null` if it cannot be trusted.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_tuancris_nexdrive_Native_update(env: JNIEnv, _: JClass, raw: JByteArray) -> jstring {
    let raw = env.convert_byte_array(&raw).unwrap_or_default();
    match app::newer(&raw) {
        Ok(s) => env.new_string(s).map_or(std::ptr::null_mut(), |s| s.into_raw()),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Turns a document into web pages inside `out`: the names of its tabs, or `null` if the file cannot be read.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_tuancris_nexdrive_Native_render(mut env: JNIEnv, _: JClass, file: JString, out: JString, note: JString) -> jobjectArray {
    let (file, out, note) = (text(&mut env, &file), text(&mut env, &out), text(&mut env, &note));
    // Deeply nested documents need a bigger stack, and a damaged one must not take the app down.
    let names = std::thread::Builder::new().stack_size(16 << 20).spawn(move || app::render(file.as_ref(), out.as_ref(), &note));
    let Some(names) = names.ok().and_then(|h| h.join().ok()).and_then(Result::ok) else { return std::ptr::null_mut() };
    let make = |env: &mut JNIEnv| -> jni::errors::Result<jobjectArray> {
        let a = env.new_object_array(names.len() as i32, "java/lang/String", JObject::null())?;
        for (i, n) in names.iter().enumerate() {
            let s = env.new_string(n)?;
            env.set_object_array_element(&a, i as i32, &s)?;
            env.delete_local_ref(s)?;
        }
        Ok(a.into_raw())
    };
    make(&mut env).unwrap_or(std::ptr::null_mut())
}
