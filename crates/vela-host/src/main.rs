//! vela-host — run a `.vl` program and render the Velora scene its `main()`
//! returns into a real window via `velora-gpu`. This is the piece that makes
//! Vela+Velora an actual UI runtime: the language builds the scene, the GPU
//! backend paints it on screen.
//!
//! The host re-runs the program every frame (immediate mode) and exposes two
//! host natives so a `.vl` program can animate and react to input:
//!   - `frame()`  -> the frame counter (Int)
//!   - `mouse()`  -> `{ "x": Int, "y": Int, "down": Bool }` (window pixels)
//!
//! Usage: `vela-host <file.vl>` (defaults to the bundled `app.vl`).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use vela_host::{compile_src, scene_of};
use velavm::{Value, Vm};
use velora_engine::{layout, measure, Color};
use velora_gpu::WindowRenderer;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

const BG: Color = [12, 12, 18, 255];

/// Mouse state shared with the `mouse()` native: (x, y) in window pixels and
/// whether the left button is down.
type Mouse = Rc<Cell<(i64, i64, bool)>>;

struct Host {
    vm: Vm,
    frame: Rc<Cell<i64>>,
    mouse: Mouse,
}

/// Read a `.vl` file into a VM with the host natives (`frame`, `mouse`)
/// registered, plus the shared state cells the window updates. Exits with a
/// diagnostic on any read/parse/compile error.
fn load(path: &str) -> Host {
    let src = std::fs::read_to_string(path).unwrap_or_else(|e| {
        eprintln!("vela-host: cannot read {path}: {e}");
        std::process::exit(1);
    });
    let mut vm = compile_src(&src).unwrap_or_else(|e| {
        eprintln!("vela-host: {path}: {e}");
        std::process::exit(1);
    });

    let frame = Rc::new(Cell::new(0i64));
    let f = frame.clone();
    vm.register("frame", Box::new(move |_| Ok(Value::Int(f.get()))));

    let mouse: Mouse = Rc::new(Cell::new((0, 0, false)));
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

    Host { vm, frame, mouse }
}

struct App {
    host: Host,
    label: String,
    win_size: (u32, u32),
    window: Option<Arc<Window>>,
    renderer: Option<WindowRenderer>,
}

impl App {
    /// Run the program once for the current frame and return its draw commands.
    fn render_frame(&self) -> Vec<velora_engine::DrawCmd> {
        let scene = self.host.vm.run().unwrap_or_else(|e| {
            eprintln!("vela-host: {}: runtime error: {e}", self.label);
            std::process::exit(1);
        });
        let node = scene_of(&scene).unwrap_or_else(|e| {
            eprintln!("vela-host: {}: {e}", self.label);
            std::process::exit(1);
        });
        layout(&node)
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let (w, h) = self.win_size;
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("Vela")
                    .with_inner_size(winit::dpi::LogicalSize::new(w.max(320), h.max(200))),
            )
            .expect("create window"),
        );
        let phys = window.inner_size();
        self.renderer = Some(pollster::block_on(WindowRenderer::new(
            window.clone(),
            phys.width,
            phys.height,
        )));
        self.window = Some(window);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                if let Some(r) = self.renderer.as_mut() {
                    r.resize(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (_, _, down) = self.host.mouse.get();
                self.host
                    .mouse
                    .set((position.x as i64, position.y as i64, down));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Left {
                    let (x, y, _) = self.host.mouse.get();
                    self.host.mouse.set((x, y, state == ElementState::Pressed));
                }
            }
            WindowEvent::RedrawRequested => {
                self.host.frame.set(self.host.frame.get().wrapping_add(1));
                let cmds = self.render_frame();
                if let Some(r) = self.renderer.as_mut() {
                    r.draw(&cmds, BG);
                }
                if let Some(w) = self.window.as_ref() {
                    w.request_redraw();
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        // default to the bundled demo next to this crate's manifest
        format!("{}/app.vl", env!("CARGO_MANIFEST_DIR"))
    });
    let host = load(&path);

    // Size the window from the frame-0 scene (stable: animation uses `offset`,
    // which doesn't change layout flow).
    let node0 = scene_of(&host.vm.run().unwrap_or_else(|e| {
        eprintln!("vela-host: {path}: runtime error: {e}");
        std::process::exit(1);
    }))
    .unwrap_or_else(|e| {
        eprintln!("vela-host: {path}: {e}");
        std::process::exit(1);
    });
    let size = measure(&node0);

    let mut app = App {
        host,
        label: path,
        win_size: (size.w.ceil() as u32 + 48, size.h.ceil() as u32 + 32),
        window: None,
        renderer: None,
    };

    let el = EventLoop::new().expect("event loop");
    el.set_control_flow(ControlFlow::Poll);
    el.run_app(&mut app).expect("run app");
}
