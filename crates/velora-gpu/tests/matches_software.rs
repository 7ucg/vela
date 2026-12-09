//! The GPU backend must paint the same pixels as the software rasterizer.
//! If no GPU adapter is available (headless CI), the test is skipped, not failed.

use velora_engine::{layout, measure, DrawCmd, Node, Rect, Style};

fn scene() -> Node {
    // the same kind of scene the render_demo example builds
    Node::boxed(
        velora_engine::Dir::Col,
        Style {
            gap: 8.0,
            pad: 10.0,
            color: Some([24, 26, 38, 255]),
            ..Default::default()
        },
        vec![
            Node::boxed(
                velora_engine::Dir::Row,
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
                velora_engine::Dir::Row,
                Style {
                    gap: 8.0,
                    ..Default::default()
                },
                vec![pill([60, 180, 110, 255]), pill([210, 90, 90, 255])],
            ),
        ],
    )
}

fn pill(color: velora_engine::Color) -> Node {
    Node::boxed(
        velora_engine::Dir::Row,
        Style {
            w: Some(56.0),
            h: Some(26.0),
            color: Some(color),
            ..Default::default()
        },
        vec![],
    )
}

fn gpu_available() -> bool {
    let instance = wgpu::Instance::default();
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).is_ok()
}

#[test]
fn gpu_matches_software() {
    if !gpu_available() {
        eprintln!("skipping: no GPU adapter in this environment");
        return;
    }
    let s = scene();
    let cmds = layout(&s);
    let size = measure(&s);
    let (w, h) = (size.w.ceil() as u32 + 20, size.h.ceil() as u32 + 20);
    let bg = [12, 12, 18, 255];

    let soft = velora_engine::rasterize(&cmds, w, h, bg);
    let gpu = velora_gpu::render(&cmds, w, h, bg);

    assert_eq!(gpu.w, soft.w);
    assert_eq!(gpu.h, soft.h);
    assert_eq!(gpu.rgba.len(), soft.rgba.len());

    // byte-exact match: same integer bounds, non-sRGB target, REPLACE blending
    let diffs = gpu
        .rgba
        .iter()
        .zip(&soft.rgba)
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(
        diffs, 0,
        "{diffs} bytes differ between GPU and software raster"
    );
}

#[test]
fn single_fill_is_exact() {
    if !gpu_available() {
        return;
    }
    let cmds = vec![DrawCmd::Fill {
        rect: Rect {
            x: 10.0,
            y: 12.0,
            w: 30.0,
            h: 20.0,
        },
        color: [255, 128, 64, 255],
    }];
    let bg = [0, 0, 0, 255];
    let soft = velora_engine::rasterize(&cmds, 64, 48, bg);
    let gpu = velora_gpu::render(&cmds, 64, 48, bg);
    assert_eq!(gpu.rgba, soft.rgba);
}

#[test]
fn clipped_fills_match() {
    if !gpu_available() {
        return;
    }
    // A clip that cuts a larger fill down, then a fill OUTSIDE the clip that must
    // be untouched — exercises PushClip/PopClip clamping byte-for-byte.
    let cmds = vec![
        DrawCmd::PushClip {
            rect: Rect {
                x: 8.0,
                y: 8.0,
                w: 20.0,
                h: 16.0,
            },
        },
        DrawCmd::Fill {
            rect: Rect {
                x: 4.0,
                y: 4.0,
                w: 40.0,
                h: 40.0,
            },
            color: [200, 80, 90, 255],
        },
        DrawCmd::PopClip,
        DrawCmd::Fill {
            rect: Rect {
                x: 40.0,
                y: 2.0,
                w: 10.0,
                h: 10.0,
            },
            color: [40, 160, 110, 255],
        },
    ];
    let bg = [10, 10, 14, 255];
    let soft = velora_engine::rasterize(&cmds, 64, 48, bg);
    let gpu = velora_gpu::render(&cmds, 64, 48, bg);
    assert_eq!(
        gpu.rgba, soft.rgba,
        "clipped GPU output must match software"
    );
}

#[test]
fn rounded_fill_and_border_match() {
    if !gpu_available() {
        return;
    }
    // A rounded fill plus a rounded border ring on top — the SDF fragment path.
    // Byte-exact because the shader's in_round_rect is the CPU's test verbatim
    // (binary pixel-centre coverage, no AA) under the shared REPLACE blend.
    let r = Rect {
        x: 6.0,
        y: 8.0,
        w: 48.0,
        h: 30.0,
    };
    let cmds = vec![
        DrawCmd::RoundedFill {
            rect: r,
            color: [70, 130, 210, 255],
            radius: 8.0,
        },
        DrawCmd::Border {
            rect: r,
            color: [240, 240, 120, 255],
            width: 3.0,
            radius: 8.0,
        },
    ];
    let bg = [14, 14, 20, 255];
    let soft = velora_engine::rasterize(&cmds, 64, 48, bg);
    let gpu = velora_gpu::render(&cmds, 64, 48, bg);
    let diffs = gpu
        .rgba
        .iter()
        .zip(&soft.rgba)
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(
        diffs, 0,
        "{diffs} bytes differ: GPU SDF rounding must match the software rasterizer"
    );
    // sanity: a corner pixel is cut (background), the centre is filled — so the
    // test isn't vacuously comparing two all-background images.
    assert_eq!(gpu.pixel(6, 8), bg, "top-left corner is rounded away");
    assert_eq!(gpu.pixel(30, 23), [70, 130, 210, 255], "centre is filled");
}
