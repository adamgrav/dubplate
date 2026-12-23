//! Give the Windows installer the icon and version details of the app.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    {
        let icon = "../../desktop/assets/icons/App.ico";
        println!("cargo:rerun-if-changed={icon}");
        println!("cargo:rerun-if-changed=setup.manifest");
        winresource::WindowsResource::new()
            .set_icon(icon)
            .set_manifest_file("setup.manifest")
            .set("ProductName", "Dubplate")
            .set("FileDescription", "Dubplate Setup")
            .compile()
            .expect("Could not embed the installer icon");
    }
}
