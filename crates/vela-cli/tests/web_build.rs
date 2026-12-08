//! `vela build --target web` emits a complete, runnable web bundle. Skips when
//! the wasm runtime hasn't been built (it's an excluded, wasm-only crate); when
//! present, asserts the four bundle files land in the output directory.

use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

#[test]
fn build_target_web_emits_bundle() {
    let root = repo_root();
    let wasm = root.join("crates/vela-wasm/target/wasm32-unknown-unknown/release/vela_wasm.wasm");
    if !wasm.is_file() {
        eprintln!("skipping: wasm runtime not built ({})", wasm.display());
        return;
    }

    let out = std::env::temp_dir().join(format!("vela-web-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);

    let status = Command::new(env!("CARGO_BIN_EXE_vela"))
        .current_dir(&root) // so the binary finds the wasm at its usual path
        .args(["build", "--target", "web", "examples/modules.vl", "-o"])
        .arg(&out)
        .status()
        .expect("failed to run vela");
    assert!(status.success(), "build --target web exited with failure");

    for f in ["index.html", "vela.mjs", "vela_wasm.wasm", "app.vlb"] {
        assert!(out.join(f).is_file(), "missing bundle file: {f}");
    }

    // The bundle renders the scene on a canvas (not just prints): the page has a
    // <canvas> and the loader drives the render entry point.
    let html = std::fs::read_to_string(out.join("index.html")).unwrap();
    let mjs = std::fs::read_to_string(out.join("vela.mjs")).unwrap();
    assert!(html.contains("<canvas"), "index.html has no canvas");
    assert!(
        mjs.contains("vela_render_vlb"),
        "vela.mjs doesn't call the render entry point"
    );

    let _ = std::fs::remove_dir_all(&out);
}
