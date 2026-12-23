//! Links the app for the Universal Windows Platform: marked to run in an app container, and
//! against the platform's own API sets rather than the desktop's libraries.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-link-arg-bins=/APPCONTAINER");
    // WindowsApp.lib names every function an app may call; what it doesn't name fails to link.
    println!("cargo:rustc-link-lib=dylib=WindowsApp");
}
