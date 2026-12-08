//! vela-host — run a `.vl` program and render the Velora scene its `main()`
//! returns into a real window via `velora-gpu`. This is the piece that makes
//! Vela+Velora an actual UI runtime: the language builds the scene, the GPU
//! backend paints it on screen.
//!
//! The host re-runs the program every frame (immediate mode) and provides a
//! `frame()` native returning a frame counter, so a `.vl` program can animate.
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
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

const BG: Color = [12, 12, 18, 255];

/// Read a `.vl` file into a VM with the host's `frame()` native registered, plus
/// the shared frame counter to bump before each run. Exits with a diagnostic on
/// any read/parse/compile error.
fn load(path: &str) -> (Vm, Rc<Cell<i64>>) {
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
    // `frame()` → the current frame number, so a program can animate.
    vm.register("frame", Box::new(move |_args| Ok(Value::Int(f.get()))));
    (vm, frame)
}

struct App {
    vm: Vm,
    frame: Rc<Cell<i64>>,
    label: String, // path, for runtime-error messages
    win_size: (u32, u32),
    window: Option<Arc<Window>>,
    renderer: Option<WindowRenderer>,
}

impl App {
    /// Run the program once for the current frame and return its draw commands.
    fn render_frame(&self) -> Vec<velora_engine::DrawCmd> {
        let scene = self.vm.run().unwrap_or_else(|e| {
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
            WindowEvent::RedrawRequested => {
                self.frame.set(self.frame.get().wrapping_add(1));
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
    let (vm, frame) = load(&path);

    // Size the window from the frame-0 scene (stable: animation uses `offset`,
    // which doesn't change layout flow).
    let node0 = scene_of(&vm.run().unwrap_or_else(|e| {
        eprintln!("vela-host: {path}: runtime error: {e}");
        std::process::exit(1);
    }))
    .unwrap_or_else(|e| {
        eprintln!("vela-host: {path}: {e}");
        std::process::exit(1);
    });
    let size = measure(&node0);

    let mut app = App {
        vm,
        frame,
        label: path,
        win_size: (size.w.ceil() as u32 + 48, size.h.ceil() as u32 + 32),
        window: None,
        renderer: None,
    };

    let el = EventLoop::new().expect("event loop");
    el.set_control_flow(ControlFlow::Poll);
    el.run_app(&mut app).expect("run app");
}
