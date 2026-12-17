fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../src-tauri/icons/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../../src-tauri/icons/icon.ico")
        .set("FileDescription", "Primula Remote")
        .compile()
        .expect("failed to embed the icon");
}
