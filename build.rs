fn main() {
    #[cfg(windows)]
    {
        if std::path::Path::new("assets/icon.ico").is_file() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/icon.ico");
            res.set("ProductName", "Snarta");
            res.set(
                "FileDescription",
                "Native desktop companion for local LLMs on llama.cpp",
            );
            res.set("CompanyName", "Snarta");
            let _ = res.compile();
        }
        println!("cargo:rerun-if-changed=assets/icon.ico");
    }
}
