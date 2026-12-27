fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        let icon_path = std::path::Path::new("../../apps/desktop/src-tauri/icons/icon.ico");
        if icon_path.exists() {
            res.set_icon(icon_path.to_str().unwrap());
        }
        res.set("ProductName", "Synvero");
        res.set("FileDescription", "Synvero - Background Sync Daemon");
        if let Err(err) = res.compile() {
            println!("cargo:warning=Failed to embed Windows icon in synvero-daemon: {err}");
        }
    }
}
