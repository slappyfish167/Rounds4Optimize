//! Steam builds load `libsteam_api` from next to the executable (that's where
//! `tools/steam/package.sh` puts it, and where Steam installs it).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_STEAM").is_some() {
        match std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default().as_str() {
            "linux" => println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN"),
            "macos" => println!("cargo:rustc-link-arg-bins=-Wl,-rpath,@executable_path"),
            _ => {} // Windows searches the executable's folder for steam_api64.dll already
        }
    }
}
