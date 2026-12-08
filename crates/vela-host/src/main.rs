//! vela-host — run a `.vl` program and render the Velora scene its `main()`
//! returns into a real window via `velora-gpu`. This is the piece that makes
//! Vela+Velora an actual UI runtime: the language builds the scene, the GPU
//! backend paints it on screen.
//!
//! Usage: `vela-host <file.vl>` (defaults to the bundled `app.vl`).

use std::sync::Arc;
use vela_host::build_scene;
use velora_engine::{layout, measure, Color, DrawCmd, Node};
use velora_gpu::WindowRenderer;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

const BG: Color = [12, 12, 18, 255];

/// Read a `.vl` file and build its scene, exiting with a diagnostic on error.
fn load_scene(path: &str) -> Node {
    let src = std::fs::read_to_string(path).unwrap_or_else(|e| {
        eprintln!("vela-host: cannot read {path}: {e}");
        std::process::exit(1);
    });
    build_scene(&src).unwrap_or_else(|e| {
        eprintln!("vela-host: {path}: {e}");
        std::process::exit(1);
    })
}

struct App {
    cmds: Vec<DrawCmd>,
    win_size: (u32, u32),
    window: Option<Arc<Window>>,
    renderer: Option<WindowRenderer>,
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
                if let Some(r) = self.renderer.as_mut() {
                    r.draw(&self.cmds, BG);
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
    let node = load_scene(&path);
    let size = measure(&node);
    let mut app = App {
        cmds: layout(&node),
        win_size: (size.w.ceil() as u32 + 32, size.h.ceil() as u32 + 32),
        window: None,
        renderer: None,
    };

    let el = EventLoop::new().expect("event loop");
    el.set_control_flow(ControlFlow::Poll);
    el.run_app(&mut app).expect("run app");
}
