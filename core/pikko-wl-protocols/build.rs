//! The bindings are generated from os/pikko-labwc/protocols/*.xml by
//! wayland-scanner's macros, which cargo doesn't know read those files: a
//! changed protocol would otherwise leave a cached build with old bindings.
fn main() {
    println!("cargo:rerun-if-changed=../../os/pikko-labwc/protocols");
    println!("cargo:rerun-if-changed=build.rs");
}
