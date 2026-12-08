//! The language→scene→draw-commands chain runs headlessly (no window/GPU):
//! a `.vl` program's `main()` returns a scene, which lays out to draw commands.

use velora_engine::{layout, measure};

#[test]
fn program_scene_lays_out() {
    let src = r##"
        fn main() {
          { "type": "col", "pad": 10, "gap": 6, "color": hex_color("#202030"),
            "children": [
              { "type": "text", "content": "Hi", "w": 80, "h": 16 },
              { "type": "row", "w": 60, "h": 24, "color": hex_color("#3c78c8"), "children": [] }
            ]
          }
        }
    "##;
    let node = vela_host::build_scene(src).expect("build scene");
    let size = measure(&node);
    assert!(size.w > 0.0 && size.h > 0.0, "scene has a measured size");
    // bg col fill + text + child row fill → at least 3 draw commands
    let cmds = layout(&node);
    assert!(
        cmds.len() >= 3,
        "expected several draw cmds, got {}",
        cmds.len()
    );
}

#[test]
fn non_scene_return_is_an_error() {
    // main() returning a plain Int is not a scene map — build_scene must say so.
    let err = vela_host::build_scene("fn main() { 42 }").unwrap_err();
    assert!(err.contains("scene map"), "unexpected error: {err}");
}
