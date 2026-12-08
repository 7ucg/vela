//! Render a Velora scene on the GPU and write it as a BMP — the GPU twin of
//! velora-engine's `render_demo`. Usage:
//!   cargo run -p velora-gpu --manifest-path crates/velora-gpu/Cargo.toml \
//!       --example gpu_render -- <out.bmp>

use velora_engine::{layout, measure, to_bmp, Color, Dir, Node, Style};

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

fn main() {
    let scene = Node::boxed(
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
    );

    let cmds = layout(&scene);
    let size = measure(&scene);
    let pm = velora_gpu::render(
        &cmds,
        size.w.ceil() as u32 + 20,
        size.h.ceil() as u32 + 20,
        [12, 12, 18, 255],
    );
    let bmp = to_bmp(&pm);
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "velora_gpu_demo.bmp".into());
    std::fs::write(&path, &bmp).expect("write bmp");
    println!(
        "wrote {path} ({}x{}, GPU, {} draw cmds)",
        pm.w,
        pm.h,
        cmds.len()
    );
}
