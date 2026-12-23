fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        winresource::WindowsResource::new()
            .set_icon("icons/icon.ico")
            // Windows shows this name on notifications.
            .set("FileDescription", "Talkwisp")
            .set("ProductName", "Talkwisp")
            .compile()
            .expect("cannot attach the icon");
    }
}
