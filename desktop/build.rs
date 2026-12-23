//! Give the Windows executable its icon and version details.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/icons/App.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/icons/App.ico")
            .set("ProductName", "Dubplate")
            .set("FileDescription", "Dubplate")
            .compile()
            .expect("Could not embed the application icon");
    }
}
