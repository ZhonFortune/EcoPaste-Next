/// Embed Common Controls v6 in both the Windows app and Rust test executables.
fn main() {
    if !matches!(std::env::var("CARGO_CFG_TARGET_ENV").as_deref(), Ok("msvc")) {
        tauri_build::build();
        return;
    }

    let windows = tauri_build::WindowsAttributes::new_without_app_manifest();
    let attributes = tauri_build::Attributes::new().windows_attributes(windows);
    tauri_build::try_build(attributes).expect("failed to run Tauri build script");

    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!(concat!(
        "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' ",
        "name='Microsoft.Windows.Common-Controls' version='6.0.0.0' ",
        "processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    ));
}
