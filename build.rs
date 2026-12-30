fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico");
        r.set("ProductName", "Arcsplorer");
        r.set("FileDescription", "Arcsplorer");
        if let Err(e) = r.compile() {
            println!("cargo:warning=no program icon: {e}");
        }
    }
}
