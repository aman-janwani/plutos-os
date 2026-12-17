//! Builds the web UI (`npm ci && node build.mjs` in desktop/ui) and embeds
//! `dist/**` as `static ASSETS: &[(&str, &[u8], &str)]` (key, bytes, mime).
//! With `PIKKO_UI_DIST` set to a prebuilt `dist/`, npm is skipped and that
//! folder is embedded (the test rig has no npm; desktop/docker/ui-run.sh
//! builds it). The test page is embedded only with the test-hooks feature.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(cmd: &mut Command) {
    let status = cmd.status().unwrap_or_else(|e| {
        panic!("could not run {cmd:?}: {e} (set PIKKO_UI_DIST to a prebuilt desktop/ui/dist)")
    });
    assert!(status.success(), "{cmd:?} failed: {status}");
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("json") => "application/json",
        Some("woff2") => "font/woff2",
        _ => panic!(
            "{}: no mime type for this kind of file in the UI build",
            path.display()
        ),
    }
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.expect("dir entry").path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ui = manifest.join("../ui");
    println!("cargo:rerun-if-env-changed=PIKKO_UI_DIST");
    let dist = match env::var_os("PIKKO_UI_DIST") {
        Some(d) => PathBuf::from(d),
        None => {
            for f in [
                "src",
                "package.json",
                "package-lock.json",
                "build.mjs",
                "tsconfig.json",
            ] {
                println!("cargo:rerun-if-changed={}", ui.join(f).display());
            }
            run(Command::new("npm").arg("ci").current_dir(&ui));
            run(Command::new("node").arg("build.mjs").current_dir(&ui));
            ui.join("dist")
        }
    };
    let dist = dist
        .canonicalize()
        .unwrap_or_else(|e| panic!("UI build {}: {e}", dist.display()));
    println!("cargo:rerun-if-changed={}", dist.display());

    let mut files = Vec::new();
    collect(&dist, &mut files);
    assert!(!files.is_empty(), "UI build {} is empty", dist.display());
    // Only <surface>/… is servable; files at the top (inputs.sha256) are not
    // UI. The test page ships only in test-hooks builds.
    files.retain(|f| f.parent() != Some(dist.as_path()));
    // The apps' pages (dist/apps) belong to pikko-app, never to the shell.
    files.retain(|f| !f.starts_with(dist.join("apps")));
    // The Mac app's bar (dist/macbar) belongs to mac/app, never to the shell.
    files.retain(|f| !f.starts_with(dist.join("macbar")));
    if env::var_os("CARGO_FEATURE_TEST_HOOKS").is_none() {
        files.retain(|f| !f.starts_with(dist.join("testpage")));
    }
    let mut code = String::from(
        "/// The UI build, embedded: (key, bytes, mime).\npub static ASSETS: &[(&str, &[u8], &str)] = &[\n",
    );
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let key = f
            .strip_prefix(&dist)
            .expect("under dist")
            .components()
            .map(|c| c.as_os_str().to_str().expect("UTF-8 file name"))
            .collect::<Vec<_>>()
            .join("/");
        let path = f.to_str().expect("UTF-8 path");
        writeln!(
            code,
            "    ({key:?}, include_bytes!({path:?}), {:?}),",
            mime(f)
        )
        .unwrap();
    }
    code.push_str("];\n");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("assets.rs");
    fs::write(out, code).expect("write assets.rs");
}
