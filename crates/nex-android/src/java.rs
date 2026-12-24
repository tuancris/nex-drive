//! Calls from Rust into `Native.kt`. They come from any thread, so the class is kept from the first call.
use crate::app::Sys;
use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JValue};
use jni::{JNIEnv, JavaVM};
use nex_core::DocIn;
use std::fs::File;
use std::path::Path;
use std::sync::OnceLock;

struct Java {
    vm: JavaVM,
    class: GlobalRef,
}
static JAVA: OnceLock<Java> = OnceLock::new();

pub fn remember(env: &JNIEnv, class: &JClass) {
    if let (Ok(vm), Ok(class)) = (env.get_java_vm(), env.new_global_ref(class)) {
        let _ = JAVA.set(Java { vm, class });
    }
}

fn call<T>(f: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<T>) -> Option<T> {
    let j = JAVA.get()?;
    let mut env = j.vm.attach_current_thread_permanently().ok()?;
    // These threads never return to Java, so local references have to be released by hand.
    let r = env.with_local_frame(16, |env| f(env, j.class.as_obj().into()));
    if r.is_err() {
        let _ = env.exception_clear();
    }
    r.ok()
}

fn bytes(name: &str, b: &[u8]) -> Option<Vec<u8>> {
    call(|env, c| {
        let a = env.byte_array_from_slice(b)?;
        let r = env.call_static_method(c, name, "([B)[B", &[JValue::Object(&a)])?.l()?;
        array(env, r)
    })?
}
fn array(env: &mut JNIEnv, r: JObject) -> jni::errors::Result<Option<Vec<u8>>> {
    if r.is_null() { Ok(None) } else { env.convert_byte_array(JByteArray::from(r)).map(Some) }
}

fn thumb(p: &Path) -> Option<Vec<u8>> {
    picture("thumb", p)
}
fn preview(p: &Path) -> Option<Vec<u8>> {
    picture("preview", p)
}
fn picture(name: &str, p: &Path) -> Option<Vec<u8>> {
    call(|env, c| {
        let s = env.new_string(p.to_string_lossy())?;
        let r = env.call_static_method(c, name, "(Ljava/lang/String;)[B", &[JValue::Object(&s)])?.l()?;
        array(env, r)
    })?
}

#[cfg(unix)]
fn content(uri: &str) -> std::io::Result<File> {
    use std::os::fd::FromRawFd;
    let fd = call(|env, c| {
        let s = env.new_string(uri)?;
        env.call_static_method(c, "openFd", "(Ljava/lang/String;)I", &[JValue::Object(&s)])?.i()
    });
    match fd {
        // Java detached the descriptor, so it belongs to this file now.
        Some(fd) if fd >= 0 => Ok(unsafe { File::from_raw_fd(fd) }),
        _ => Err(std::io::ErrorKind::NotFound.into()),
    }
}
#[cfg(not(unix))]
fn content(_: &str) -> std::io::Result<File> {
    Err(std::io::ErrorKind::Unsupported.into())
}

fn open(p: &Path) -> std::io::Result<File> {
    match p.to_str() {
        Some(s) if s.starts_with("content:") => content(s),
        _ => File::open(p),
    }
}
fn stat(p: &Path) -> std::io::Result<(u64, i64)> {
    // A document's own descriptor is the only source that stays the same between calls.
    let m = open(p)?.metadata()?;
    let t = m.modified()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    Ok((m.len(), t))
}

/// Folders the user chose in the system's picker: `[address, name, size, seconds, [folders]]` for each file.
fn tree(p: &Path) -> Option<Vec<(DocIn, i64)>> {
    let uri = p.to_str().filter(|s| s.starts_with("content:"))?;
    let b = call(|env, c| {
        let s = env.new_string(uri)?;
        let r = env.call_static_method(c, "tree", "(Ljava/lang/String;)[B", &[JValue::Object(&s)])?.l()?;
        array(env, r)
    })??;
    let v: Vec<(String, String, u64, i64, Vec<String>)> = serde_json::from_slice(&b).ok()?;
    Some(v.into_iter().map(|(path, name, size, at, dirs)| (DocIn { path, name, dirs, size }, at)).collect())
}

pub fn sys() -> Sys {
    Sys {
        emit: |s| {
            call(|env, c| {
                let s = env.new_string(s)?;
                env.call_static_method(c, "onEvent", "(Ljava/lang/String;)V", &[JValue::Object(&s)])?.v()
            });
        },
        thumb,
        preview,
        // Keys are wrapped by the Android Keystore.
        protect: |b| bytes("seal", b),
        unprotect: |b| bytes("open", b),
        open,
        stat,
        tree,
        may_backup: || call(|env, c| env.call_static_method(c, "mayBackup", "()Z", &[])?.z()).unwrap_or(false),
    }
}
