//! Links WebKit's web process extension library (its name comes from
//! pkg-config, so this builds only where WebKitGTK 6.0's development files are,
//! like the rest of the browser).
use std::process::Command;

fn main() {
    let out = Command::new("pkg-config")
        .args(["--libs", "webkitgtk-web-process-extension-6.0"])
        .output()
        .expect("pkg-config");
    assert!(
        out.status.success(),
        "pkg-config webkitgtk-web-process-extension-6.0: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for flag in String::from_utf8_lossy(&out.stdout).split_whitespace() {
        if let Some(dir) = flag.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={dir}");
        } else if let Some(lib) = flag.strip_prefix("-l") {
            println!("cargo:rustc-link-lib=dylib={lib}");
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
}
