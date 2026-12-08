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

#[test]
fn frame_native_drives_scene() {
    use std::cell::Cell;
    use std::rc::Rc;
    // The reactive loop: one VM, a host `frame()` native, re-run per frame — a
    // different frame count must yield a different scene (here, a wider box).
    let src = r##"fn main() {
        { "type": "row", "w": 20 + frame(), "h": 10, "color": hex_color("#ffffff"), "children": [] }
    }"##;
    let mut vm = vela_host::compile_src(src).expect("compile");
    let frame = Rc::new(Cell::new(0i64));
    let f = frame.clone();
    vm.register("frame", Box::new(move |_| Ok(velavm::Value::Int(f.get()))));

    frame.set(0);
    let w0 = velora_engine::measure(&vela_host::scene_of(&vm.run().unwrap()).unwrap()).w;
    frame.set(100);
    let w100 = velora_engine::measure(&vela_host::scene_of(&vm.run().unwrap()).unwrap()).w;
    assert!(w100 > w0, "frame() must change the scene ({w0} -> {w100})");
}

#[test]
fn mouse_native_drives_scene() {
    use std::cell::Cell;
    use std::rc::Rc;
    use velavm::Value;
    // Input → update → render: a `mouse()` native feeds pointer state into the
    // program, which reads `mouse()["x"]` and `mouse()["down"]` to react.
    let src = r##"fn main() {
        let m = mouse()
        let w = if m["down"] { 20 + m["x"] } else { 20 }
        { "type": "row", "w": w, "h": 10, "color": hex_color("#ffffff"), "children": [] }
    }"##;
    let mut vm = vela_host::compile_src(src).expect("compile");
    let mouse = Rc::new(Cell::new((0i64, 0i64, false)));
    let m = mouse.clone();
    vm.register(
        "mouse",
        Box::new(move |_| {
            let (x, y, down) = m.get();
            Ok(Value::map(vec![
                (Value::str("x"), Value::Int(x)),
                (Value::str("y"), Value::Int(y)),
                (Value::str("down"), Value::Bool(down)),
            ]))
        }),
    );

    // button up → ignored
    mouse.set((50, 0, false));
    let w_up = velora_engine::measure(&vela_host::scene_of(&vm.run().unwrap()).unwrap()).w;
    // button down → width tracks x
    mouse.set((50, 0, true));
    let w_down = velora_engine::measure(&vela_host::scene_of(&vm.run().unwrap()).unwrap()).w;
    assert_eq!(w_up, 20.0, "button up ignores pointer x");
    assert_eq!(w_down, 70.0, "button down → width follows x (20 + 50)");
}

#[test]
fn state_survives_frames() {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    use velavm::Value;
    // recall/remember give the program memory across re-runs: a width that
    // grows by 1 each frame proves the store persists past vm.run().
    let src = r##"fn main() {
        let n = recall("n", 0)
        remember("n", n + 1)
        { "type": "row", "w": 10 + n, "h": 10, "color": hex_color("#ffffff"), "children": [] }
    }"##;
    let mut vm = vela_host::compile_src(src).expect("compile");
    let store: Rc<RefCell<HashMap<String, Value>>> = Rc::new(RefCell::new(HashMap::new()));
    let r = store.clone();
    vm.register(
        "recall",
        Box::new(move |a: &[Value]| match a {
            [Value::Str(k), d] => Ok(r.borrow().get(k.as_str()).cloned().unwrap_or(d.clone())),
            _ => Err("bad recall".into()),
        }),
    );
    let w = store;
    vm.register(
        "remember",
        Box::new(move |a: &[Value]| match a {
            [Value::Str(k), v] => {
                w.borrow_mut().insert(k.to_string(), v.clone());
                Ok(v.clone())
            }
            _ => Err("bad remember".into()),
        }),
    );

    let widths: Vec<f32> = (0..3)
        .map(|_| velora_engine::measure(&vela_host::scene_of(&vm.run().unwrap()).unwrap()).w)
        .collect();
    assert_eq!(
        widths,
        vec![10.0, 11.0, 12.0],
        "state accumulates across frames"
    );
}
