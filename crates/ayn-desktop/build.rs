//! Windows: put the icon and product name into Ayn.exe. Other systems get the
//! icon from the app bundle (macOS) or the .desktop file (Linux).

fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/appicon/icon.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/appicon/icon.ico")
            .set("ProductName", "Ayn")
            .set("FileDescription", "Ayn")
            .compile()
            .expect("embed the Windows icon");
    }
}
