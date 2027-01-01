// The Web tree is the only UI source. Embed the exact files into each
// native library; desktop/server builds continue using their web directory.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_MOBILE_IPC").is_none() {
        return;
    }
    // Android JNI links a cdylib; an explicit SONAME prevents the NDK linker
    // from embedding the absolute host build path as DT_NEEDED.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg-cdylib=-Wl,-soname,libopenbook_server.so");
    }
    println!("cargo:rerun-if-changed=web");
    let mut entries = Vec::new();
    for file in std::fs::read_dir("web").unwrap() {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        assert!(
            file.file_type().unwrap().is_file()
                && !name.starts_with('.')
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        );
        entries.push(format!(
            "({name:?}, include_bytes!({:?}) as &[u8])",
            file.path().canonicalize().unwrap()
        ));
    }
    entries.sort();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(
        out.join("mobile_web.rs"),
        format!("&[{}]", entries.join(",\n")),
    )
    .unwrap();
}
