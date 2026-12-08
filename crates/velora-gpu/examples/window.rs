//! Live window: a real Velora scene rendered on the GPU into a visible winit
//! window via [`velora_gpu::WindowRenderer`] — the on-screen twin of the
//! offscreen `gpu_render` example (same scene, same draw commands).
//!
//! Run: `cargo run -p velora-gpu --manifest-path crates/velora-gpu/Cargo.toml \
//!          --example window`

use std::sync::Arc;
use velora_engine::{layout, measure, Color, Dir, DrawCmd, Node, Style};
use velora_gpu::WindowRenderer;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

const BG: Color = [12, 12, 18, 255];

fn pill(w: f32, h: f32, color: Color) -> Node {
    Node::boxed(
        Dir::Row,
        Style {
            w: Some(w),
            h: Some(h),
            color: Some(color),
            ..Default::default()
        },
        vec![],
    )
}

/// The same scene `gpu_render` paints offscreen, so window and PNG agree.
fn scene() -> Node {
    Node::boxed(
        Dir::Col,
        Style {
            gap: 8.0,
            pad: 10.0,
            color: Some([24, 26, 38, 255]),
            ..Default::default()
        },
        vec![
            Node::boxed(
                Dir::Row,
                Style {
                    gap: 6.0,
                    pad: 6.0,
                    color: Some([44, 120, 200, 255]),
                    ..Default::default()
                },
                vec![Node::text("Velora", 90.0, 18.0)],
            ),
            Node::text("count: 7", 140.0, 16.0),
            Node::boxed(
                Dir::Row,
                Style {
                    gap: 8.0,
                    ..Default::default()
                },
                vec![
                    pill(56.0, 26.0, [60, 180, 110, 255]),
                    pill(56.0, 26.0, [210, 90, 90, 255]),
                ],
            ),
        ],
    )
}

#[derive(Default)]
struct App {
    window: Option<Arc<Window>>,
    renderer: Option<WindowRenderer>,
    cmds: Vec<DrawCmd>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let scene = scene();
        self.cmds = layout(&scene);
        let size = measure(&scene);
        let (w, h) = (size.w.ceil() as u32 + 20, size.h.ceil() as u32 + 20);

        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("Velora")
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
    let el = EventLoop::new().expect("event loop");
    el.set_control_flow(ControlFlow::Poll);
    let mut app = App::default();
    el.run_app(&mut app).expect("run app");
}
