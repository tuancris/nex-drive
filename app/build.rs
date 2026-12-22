fn main() {
    println!("cargo:rerun-if-env-changed=NEXDRIVE_API_ID");
    println!("cargo:rerun-if-env-changed=NEXDRIVE_API_HASH");
    println!("cargo:rerun-if-changed=../assets/nexdrive.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("../assets/nexdrive.ico").set("ProductName", "NexDrive").set("FileDescription", "NexDrive");
        r.compile().expect("không nhúng được tài nguyên Windows");
    }
}
