//! velora-engine — the headless core of Velora's renderer: a scene graph, an
//! intrinsic flexbox-ish layout pass, and a list of draw commands. Everything
//! here is deterministic and GPU-free so it can be unit-tested; a wgpu backend
//! consumes the `DrawCmd`s to actually paint (deferred).
//!
//! Coordinates are `f32`, origin top-left, y grows downward.

/// Stacking direction of a `Box`'s children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Row,
    Col,
    /// Overlay: all children share the box's origin and are painted in order
    /// (later = on top), like Flutter's Stack. `cross` aligns them horizontally,
    /// `main` vertically. Enables overlays, dialogs and badges.
    Stack,
}

/// How children are positioned within free space along an axis. `Start` is the
/// default and reproduces the pack-from-the-top-left behavior. On the main axis
/// it needs a pinned box size to have free space to distribute; on the cross
/// axis it aligns each child within the box's cross extent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    /// Cross-axis only: force each child to fill the box's cross extent
    /// (Flutter's CrossAxisAlignment.stretch). On the main axis it behaves like
    /// `Start` — distributing main space is flex's job, not alignment's.
    Stretch,
}

/// RGBA, 0–255.
pub type Color = [u8; 4];

/// Box styling. `w`/`h` pin a size; otherwise it's measured from children.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub w: Option<f32>,
    pub h: Option<f32>,
    pub gap: f32,
    pub pad: f32,
    pub color: Option<Color>,
    /// Corner radius for the background fill and border (0 = square).
    pub radius: f32,
    /// An outline drawn on top of the fill: `(width, color)`.
    pub border: Option<(f32, Color)>,
    /// Clip this box's children to its own bounds (scissor).
    pub clip: bool,
    /// Translate this box (and its subtree) by `(dx, dy)` without affecting the
    /// layout flow of its siblings (relative-position semantics).
    pub offset: (f32, f32),
    /// Uniform scale of this box and its subtree about the box's own top-left,
    /// applied after `offset` and not affecting siblings' flow (`measure`
    /// ignores it, like `offset`). `1.0` = no scaling; values `<= 0.0` are
    /// treated as `1.0`. Rotation is the next transform.
    pub scale: f32,
    /// Alignment of children along the stacking (main) axis within free space.
    /// Only has an effect when the box is larger than its content on that axis
    /// (a pinned `w` for a Row / `h` for a Col). Flutter's MainAxisAlignment.
    pub main: Align,
    /// Alignment of each child across the cross axis within the box's cross
    /// extent (its measured or pinned cross size). Flutter's CrossAxisAlignment.
    pub cross: Align,
    /// Flex weight: when `> 0`, this box is a flexible child that splits its
    /// parent's leftover main-axis space in proportion to its weight (the other
    /// weighted siblings get the rest), overriding its intrinsic main size.
    /// `0` (default) means inflexible — it keeps its measured size. Flutter's
    /// Expanded/Flexible. Only meaningful for a child of a pinned-size box.
    pub flex: f32,
    /// Rotation of this box and its subtree, in radians, about the box's own
    /// centre. Applied after `offset`/`scale`, not affecting siblings' flow
    /// (`measure` ignores it). `0.0` = none. Emitted as a Push/PopTransform pair
    /// the backend maps draws through; hit-testing undoes it on the query point
    /// (inverse rotation about the same centre), so clicks follow the rotation.
    pub rotation: f32,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            w: None,
            h: None,
            gap: 0.0,
            pad: 0.0,
            color: None,
            radius: 0.0,
            border: None,
            clip: false,
            offset: (0.0, 0.0),
            scale: 1.0,
            main: Align::Start,
            cross: Align::Start,
            flex: 0.0,
            rotation: 0.0,
        }
    }
}

/// A scene-graph node.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// A container that stacks its children along `dir`.
    Box {
        dir: Dir,
        style: Style,
        children: Vec<Node>,
    },
    /// A text leaf. `w` is the box width, `h` the font/line size. When `wrap`
    /// is set, `w` is a max width: the engine word-wraps `content` into lines
    /// ≤ `w` (metric below), grows `h` per line, and emits one line each — so
    /// paragraphs reflow instead of clipping. `align` positions each line within
    /// `w` (Start = left, the default; Center; End = right) by shifting the
    /// emitted draw command — backends stay left-drawing. `color` is the glyph
    /// color; `None` lets the backend use its default.
    Text {
        content: String,
        w: f32,
        h: f32,
        color: Option<Color>,
        wrap: bool,
        align: Align,
    },
    /// A raw-RGBA image leaf, `w*h` pixels (`rgba.len() == w*h*4`), blitted 1:1.
    Image { w: u32, h: u32, rgba: Vec<u8> },
}

impl Node {
    pub fn text(content: impl Into<String>, w: f32, h: f32) -> Node {
        Node::Text {
            content: content.into(),
            w,
            h,
            color: None,
            wrap: false,
            align: Align::Start,
        }
    }
    /// A text leaf with an explicit glyph color.
    pub fn text_colored(content: impl Into<String>, w: f32, h: f32, color: Color) -> Node {
        Node::Text {
            content: content.into(),
            w,
            h,
            color: Some(color),
            wrap: false,
            align: Align::Start,
        }
    }
    /// A text leaf with an explicit color, wrap flag and alignment (general form).
    pub fn text_full(
        content: impl Into<String>,
        w: f32,
        h: f32,
        color: Option<Color>,
        wrap: bool,
        align: Align,
    ) -> Node {
        Node::Text {
            content: content.into(),
            w,
            h,
            color,
            wrap,
            align,
        }
    }
    pub fn image(w: u32, h: u32, rgba: Vec<u8>) -> Node {
        Node::Image { w, h, rgba }
    }
    pub fn boxed(dir: Dir, style: Style, children: Vec<Node>) -> Node {
        Node::Box {
            dir,
            style,
            children,
        }
    }
}

/// A positioned rectangle (absolute coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// What the backend paints, in painter's order.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawCmd {
    Fill {
        rect: Rect,
        color: Color,
    },
    /// A fill with rounded corners (radius in pixels, clamped to half the
    /// shorter side). Emitted instead of `Fill` only when radius > 0.
    RoundedFill {
        rect: Rect,
        color: Color,
        radius: f32,
    },
    /// An outline of `width` pixels drawn inside `rect`, following `radius`.
    Border {
        rect: Rect,
        color: Color,
        width: f32,
        radius: f32,
    },
    Text {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        content: String,
        /// Glyph color; `None` means the backend's default text color.
        color: Option<Color>,
    },
    /// Blit a raw-RGBA image at `(x, y)`. The source is `w*h` pixels; `scale`
    /// (1.0 = no change, grown by an enclosing `Style.scale`) sets the drawn size
    /// — the backend samples the source to `w*scale × h*scale` (nearest-neighbor).
    Image {
        x: f32,
        y: f32,
        w: u32,
        h: u32,
        scale: f32,
        rgba: Vec<u8>,
    },
    /// Push a clip rectangle: subsequent draws are confined to it (intersected
    /// with any clip already active) until the matching `PopClip`.
    PushClip {
        rect: Rect,
    },
    /// Pop the most recent clip rectangle.
    PopClip,
    /// Push an affine transform (a 2×3 matrix `[a,b,c,d,e,f]`, screen→screen:
    /// `x' = a·x + c·y + e`, `y' = b·x + d·y + f`) applied to every subsequent
    /// draw until the matching `PopTransform`. Used for rotation about a pivot;
    /// nested transforms compose. Draw coordinates stay absolute/axis-aligned —
    /// the backend maps them through the active transform.
    PushTransform {
        m: [f32; 6],
    },
    /// Pop the most recent transform.
    PopTransform,
}

/// Affine `[a,b,c,d,e,f]` for a rotation of `angle` radians about `(px, py)`:
/// translate to the pivot, rotate, translate back.
pub fn rot_about(angle: f32, px: f32, py: f32) -> [f32; 6] {
    let (s, c) = angle.sin_cos();
    // x' = px + (x-px)c - (y-py)s ; y' = py + (x-px)s + (y-py)c
    [c, s, -s, c, px - px * c + py * s, py - px * s - py * c]
}

/// Compose two affines: `affine_mul(m, n)` applies `n` first, then `m`.
fn affine_mul(m: [f32; 6], n: [f32; 6]) -> [f32; 6] {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

/// Apply an affine to a point.
fn affine_apply(m: [f32; 6], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// Invert an affine (undefined if degenerate; returns identity then).
fn affine_inv(m: [f32; 6]) -> [f32; 6] {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    }
    let id = 1.0 / det;
    let (a, b, c, d, e, f) = (m[0], m[1], m[2], m[3], m[4], m[5]);
    [
        d * id,
        -b * id,
        -c * id,
        a * id,
        (c * f - d * e) * id,
        (b * e - a * f) * id,
    ]
}

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

/// Monospace advance as a fraction of the font pixel size. Matches the web
/// canvas `ui-monospace` metric (measured at exactly 0.6 em), so the engine's
/// line-break decisions agree with what the browser actually fits.
pub const TEXT_ADVANCE: f32 = 0.6;

/// Pixel width of one line `s` at `font_px` (monospace: one advance per char).
fn line_px(s: &str, font_px: f32) -> f32 {
    s.chars().count() as f32 * font_px * TEXT_ADVANCE
}

/// Pixel width that `content` needs at `font_px`: the widest line (splitting on
/// `\n`), using the same monospace metric the renderer draws with (so a box
/// sized to this fits the text exactly). Empty content is width 0.
pub fn text_width(content: &str, font_px: f32) -> f32 {
    content
        .split('\n')
        .map(|l| line_px(l, font_px))
        .fold(0.0, f32::max)
}

/// Greedily word-wrap `content` into lines no wider than `max_w` at `font_px`.
/// Honors existing `\n` and hard-breaks a word longer than a line. Lines are
/// kept strictly within `max_w` (the backends clip to that box), so a line
/// never spills its last glyph past the right edge.
pub fn wrap_lines(content: &str, font_px: f32, max_w: f32) -> Vec<String> {
    let budget = max_w;
    let mut out = Vec::new();
    for para in content.split('\n') {
        if line_px(para, font_px) <= budget {
            out.push(para.to_string());
            continue;
        }
        let mut line = String::new();
        for word in para.split(' ') {
            // a word too wide for any line: flush, then hard-break by chars
            if line_px(word, font_px) > budget {
                if !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                let mut chunk = String::new();
                for ch in word.chars() {
                    let mut t = chunk.clone();
                    t.push(ch);
                    if line_px(&t, font_px) > budget && !chunk.is_empty() {
                        out.push(std::mem::take(&mut chunk));
                    }
                    chunk.push(ch);
                }
                line = chunk;
                continue;
            }
            let cand = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if line_px(&cand, font_px) > budget && !line.is_empty() {
                out.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = cand;
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Intrinsic size of a node (children + gaps + padding, unless pinned).
pub fn measure(node: &Node) -> Size {
    match node {
        Node::Text {
            content,
            w,
            h,
            wrap,
            ..
        } => {
            if *wrap {
                let n = wrap_lines(content, *h, *w).len().max(1) as f32;
                Size { w: *w, h: *h * n }
            } else {
                Size { w: *w, h: *h }
            }
        }
        Node::Image { w, h, .. } => Size {
            w: *w as f32,
            h: *h as f32,
        },
        Node::Box {
            dir,
            style,
            children,
        } => {
            let sizes: Vec<Size> = children.iter().map(measure).collect();
            let gaps = if children.is_empty() {
                0.0
            } else {
                style.gap * (children.len() - 1) as f32
            };
            let (content_w, content_h) = match dir {
                Dir::Row => (
                    sizes.iter().map(|s| s.w).sum::<f32>() + gaps,
                    sizes.iter().map(|s| s.h).fold(0.0, f32::max),
                ),
                Dir::Col => (
                    sizes.iter().map(|s| s.w).fold(0.0, f32::max),
                    sizes.iter().map(|s| s.h).sum::<f32>() + gaps,
                ),
                // overlay: the box is as big as its largest child on each axis
                Dir::Stack => (
                    sizes.iter().map(|s| s.w).fold(0.0, f32::max),
                    sizes.iter().map(|s| s.h).fold(0.0, f32::max),
                ),
            };
            let pad2 = style.pad * 2.0;
            Size {
                w: style.w.unwrap_or(content_w + pad2),
                h: style.h.unwrap_or(content_h + pad2),
            }
        }
    }
}

/// Lay out `root` with its top-left at (x, y) and emit draw commands.
pub fn layout_at(root: &Node, x: f32, y: f32) -> Vec<DrawCmd> {
    let mut out = Vec::new();
    place(root, x, y, None, None, &mut out);
    out
}

/// Flex weight of a node (0 for non-Box leaves, which are never flexible).
fn node_flex(n: &Node) -> f32 {
    match n {
        Node::Box { style, .. } => style.flex.max(0.0),
        _ => 0.0,
    }
}

/// Where one child lands relative to its parent box's (post-offset) top-left,
/// plus any forced size for a flex child. The single source of layout truth:
/// both `place` (paint) and `hit` (pointer routing) consume this, so alignment
/// and flex are applied identically to pixels and to hit rects.
struct ChildPlace {
    dx: f32,
    dy: f32,
    fw: Option<f32>,
    fh: Option<f32>,
}

/// Lay out `children` inside a box of the given `size` (its final, possibly
/// pinned/forced size): apply padding, flex distribution along the main axis,
/// main-axis alignment of the slack, and cross-axis alignment of each child.
fn child_places(dir: Dir, style: &Style, children: &[Node], size: Size) -> Vec<ChildPlace> {
    let inner_w = size.w - style.pad * 2.0;
    let inner_h = size.h - style.pad * 2.0;
    let child_sizes: Vec<Size> = children.iter().map(measure).collect();
    // overlay: every child sits at the box origin, aligned within it (cross = x,
    // main = y); later children paint on top. No gap, flex or main-advance.
    if let Dir::Stack = dir {
        let al = |a: Align, slack: f32| match a {
            Align::Center => slack / 2.0,
            Align::End => slack,
            Align::Start | Align::Stretch => 0.0,
        };
        return children
            .iter()
            .zip(&child_sizes)
            .map(|(_, cs)| ChildPlace {
                dx: style.pad + al(style.cross, inner_w - cs.w),
                dy: style.pad + al(style.main, inner_h - cs.h),
                fw: None,
                fh: None,
            })
            .collect();
    }
    let gaps = if children.is_empty() {
        0.0
    } else {
        style.gap * (children.len() - 1) as f32
    };
    let avail_main = match dir {
        Dir::Row => inner_w,
        _ => inner_h,
    };
    let intrinsic_main = |cs: &Size| match dir {
        Dir::Row => cs.w,
        _ => cs.h,
    };
    // flex: weighted children split the main space left after the inflexible
    // children and gaps, in proportion to their weight.
    let total_flex: f32 = children.iter().map(node_flex).sum();
    let nonflex_main: f32 = children
        .iter()
        .zip(&child_sizes)
        .filter(|(c, _)| node_flex(c) == 0.0)
        .map(|(_, cs)| intrinsic_main(cs))
        .sum();
    let flex_pool = if total_flex > 0.0 {
        (avail_main - nonflex_main - gaps).max(0.0)
    } else {
        0.0
    };
    let eff_main: Vec<f32> = children
        .iter()
        .zip(&child_sizes)
        .map(|(c, cs)| {
            let f = node_flex(c);
            if f > 0.0 {
                flex_pool * f / total_flex
            } else {
                intrinsic_main(cs)
            }
        })
        .collect();
    // main-axis slack that alignment distributes (flex, when present, took it)
    let content_main = eff_main.iter().sum::<f32>() + gaps;
    let free = (avail_main - content_main).max(0.0);
    let lead = match style.main {
        Align::Center => free / 2.0,
        Align::End => free,
        // Start, and Stretch (meaningless on the main axis), pack from the lead
        Align::Start | Align::Stretch => 0.0,
    };
    let mut main_cursor = style.pad + lead;
    let mut out = Vec::with_capacity(children.len());
    for ((child, cs), &em) in children.iter().zip(&child_sizes).zip(&eff_main) {
        let (child_cross, avail_cross) = match dir {
            Dir::Row => (cs.h, inner_h),
            _ => (cs.w, inner_w),
        };
        // cross offset, plus (for Stretch) a forced cross size to fill the box
        let (cross_off, cross_forced) = match style.cross {
            Align::Start => (0.0, None),
            Align::Center => ((avail_cross - child_cross) / 2.0, None),
            Align::End => (avail_cross - child_cross, None),
            Align::Stretch => (0.0, Some(avail_cross)),
        };
        let cross = style.pad + cross_off;
        let (dx, dy) = match dir {
            Dir::Row => (main_cursor, cross),
            _ => (cross, main_cursor),
        };
        // force the flex child's main-axis size and, under Stretch, every
        // child's cross-axis size; otherwise keep the intrinsic size.
        let mut fw = None;
        let mut fh = None;
        if node_flex(child) > 0.0 {
            match dir {
                Dir::Row => fw = Some(em),
                _ => fh = Some(em),
            }
        }
        if let Some(cf) = cross_forced {
            match dir {
                Dir::Row => fh = Some(cf),
                _ => fw = Some(cf),
            }
        }
        out.push(ChildPlace { dx, dy, fw, fh });
        main_cursor += em + style.gap;
    }
    out
}

/// Lay out `root` at the origin.
pub fn layout(root: &Node) -> Vec<DrawCmd> {
    layout_at(root, 0.0, 0.0)
}

/// Place `node` with its top-left at `(x, y)`. `forced_w`/`forced_h` override
/// the node's measured size on that axis (used by the parent to size a flex
/// child); leaves ignore them. Most callers pass `None, None`.
fn place(
    node: &Node,
    x: f32,
    y: f32,
    forced_w: Option<f32>,
    forced_h: Option<f32>,
    out: &mut Vec<DrawCmd>,
) {
    match node {
        Node::Text {
            content,
            w,
            h,
            color,
            wrap,
            align,
        } => {
            let lines: Vec<String> = if *wrap {
                wrap_lines(content, *h, *w)
            } else {
                vec![content.clone()]
            };
            for (i, line) in lines.iter().enumerate() {
                // position the line within the w box; Start keeps the full-box
                // width (unchanged), Center/End shift x and tighten to the line.
                let (lx, lw) = match *align {
                    Align::Center => {
                        let tw = line_px(line, *h).min(*w);
                        (x + (*w - tw) / 2.0, tw)
                    }
                    Align::End => {
                        let tw = line_px(line, *h).min(*w);
                        (x + (*w - tw), tw)
                    }
                    _ => (x, *w),
                };
                out.push(DrawCmd::Text {
                    x: lx,
                    y: y + i as f32 * *h,
                    w: lw,
                    h: *h,
                    content: line.clone(),
                    color: *color,
                });
            }
        }
        Node::Image { w, h, rgba } => out.push(DrawCmd::Image {
            x,
            y,
            w: *w,
            h: *h,
            scale: 1.0,
            rgba: rgba.clone(),
        }),
        Node::Box {
            dir,
            style,
            children,
        } => {
            // translate: the box and its subtree shift; siblings are unaffected
            // because flow uses `measure`, which ignores offset.
            let (x, y) = (x + style.offset.0, y + style.offset.1);
            let start = out.len(); // commands from here on belong to this subtree
            let mut size = measure(node);
            // a flex child is sized by its parent along one axis
            if let Some(w) = forced_w {
                size.w = w;
            }
            if let Some(h) = forced_h {
                size.h = h;
            }
            let rect = Rect {
                x,
                y,
                w: size.w,
                h: size.h,
            };
            if let Some(color) = style.color {
                out.push(if style.radius > 0.0 {
                    DrawCmd::RoundedFill {
                        rect,
                        color,
                        radius: style.radius,
                    }
                } else {
                    DrawCmd::Fill { rect, color }
                });
            }
            if let Some((width, color)) = style.border {
                if width > 0.0 {
                    out.push(DrawCmd::Border {
                        rect,
                        color,
                        width,
                        radius: style.radius,
                    });
                }
            }
            if style.clip {
                out.push(DrawCmd::PushClip { rect });
            }
            // Lay out children via the shared layout pass (padding, flex, and
            // main/cross alignment). With main=cross=Start and no flex this
            // packs from the top-left exactly as before.
            for (child, p) in children
                .iter()
                .zip(child_places(*dir, style, children, size))
            {
                place(child, x + p.dx, y + p.dy, p.fw, p.fh, out);
            }
            if style.clip {
                out.push(DrawCmd::PopClip);
            }
            // uniform scale about this box's origin, applied to everything this
            // subtree emitted (nested scales already applied → they compose).
            let s = if style.scale > 0.0 { style.scale } else { 1.0 };
            if s != 1.0 {
                scale_cmds(&mut out[start..], s, x, y);
            }
            // rotation about the (scaled) box centre: wrap the subtree's cmds in
            // a Push/PopTransform pair so the backend rotates them. Outermost of
            // the box's own transforms, so it composes with any ancestor's.
            if style.rotation != 0.0 {
                let (cx, cy) = (x + size.w * s / 2.0, y + size.h * s / 2.0);
                let m = rot_about(style.rotation, cx, cy);
                out.insert(start, DrawCmd::PushTransform { m });
                out.push(DrawCmd::PopTransform);
            }
        }
    }
}

/// Scale a subtree's draw commands by `s` about anchor `(ox, oy)`: positions map
/// `p -> o + (p - o) * s`, lengths/radii/stroke widths multiply by `s`.
fn scale_cmds(cmds: &mut [DrawCmd], s: f32, ox: f32, oy: f32) {
    let sx = |v: f32| ox + (v - ox) * s;
    let sy = |v: f32| oy + (v - oy) * s;
    let sr = |r: Rect| Rect {
        x: sx(r.x),
        y: sy(r.y),
        w: r.w * s,
        h: r.h * s,
    };
    for c in cmds {
        match c {
            DrawCmd::Fill { rect, .. } => *rect = sr(*rect),
            DrawCmd::RoundedFill { rect, radius, .. } => {
                *rect = sr(*rect);
                *radius *= s;
            }
            DrawCmd::Border {
                rect,
                width,
                radius,
                ..
            } => {
                *rect = sr(*rect);
                *width *= s;
                *radius *= s;
            }
            DrawCmd::Text { x, y, w, h, .. } => {
                *x = sx(*x);
                *y = sy(*y);
                *w *= s;
                *h *= s;
            }
            // image position scales, and `scale` accumulates so the backend
            // resamples the source to the scaled size (nested scales compose).
            DrawCmd::Image { x, y, scale, .. } => {
                *x = sx(*x);
                *y = sy(*y);
                *scale *= s;
            }
            DrawCmd::PushClip { rect } => *rect = sr(*rect),
            DrawCmd::PopClip => {}
            // a nested transform must be re-expressed in the scaled frame:
            // m' = S · m · S⁻¹, where S scales by `s` about the anchor.
            DrawCmd::PushTransform { m } => {
                let big = [s, 0.0, 0.0, s, ox * (1.0 - s), oy * (1.0 - s)];
                let inv = [
                    1.0 / s,
                    0.0,
                    0.0,
                    1.0 / s,
                    ox * (1.0 - 1.0 / s),
                    oy * (1.0 - 1.0 / s),
                ];
                *m = affine_mul(affine_mul(big, *m), inv);
            }
            DrawCmd::PopTransform => {}
        }
    }
}

/// Hit-test a point against a laid-out scene. Returns the index path (child
/// indices from the root) of the deepest node whose box contains `(px, py)`,
/// or `None` if the point falls outside the root. An empty path means the root
/// itself. This is the basis for routing pointer events to widgets; it uses the
/// same placement as `place`, and the same half-open rects as `fill_rect`.
pub fn hit_test(root: &Node, px: f32, py: f32) -> Option<Vec<usize>> {
    hit(root, 0.0, 0.0, None, None, px, py)
}

fn hit(
    node: &Node,
    x: f32,
    y: f32,
    forced_w: Option<f32>,
    forced_h: Option<f32>,
    px: f32,
    py: f32,
) -> Option<Vec<usize>> {
    let sized = |n: &Node| {
        let mut s = measure(n);
        if let Some(w) = forced_w {
            s.w = w;
        }
        if let Some(h) = forced_h {
            s.h = h;
        }
        s
    };
    let Node::Box {
        dir,
        style,
        children,
    } = node
    else {
        // leaf: a plain unscaled box test in the caller's space.
        let size = sized(node);
        if px < x || py < y || px >= x + size.w || py >= y + size.h {
            return None;
        }
        return Some(vec![]);
    };
    // mirror place(): offset shifts this box and its subtree; scale grows it
    // about its top-left; a forced size (flex) overrides the measured one.
    let (x, y) = (x + style.offset.0, y + style.offset.1);
    let s = if style.scale > 0.0 { style.scale } else { 1.0 };
    let size = sized(node);
    // rotation is the outermost transform in `place()` (about the scaled box
    // centre), so a rotated box's on-screen hit area is the rotated rect. Undo
    // it on the query point — rotate by -θ about the same centre — before the
    // axis-aligned bounds test and child recursion, which then run in the box's
    // own unrotated space exactly as `place` laid them out.
    let (px, py) = if style.rotation != 0.0 {
        let (cx, cy) = (x + size.w * s / 2.0, y + size.h * s / 2.0);
        affine_apply(rot_about(-style.rotation, cx, cy), px, py)
    } else {
        (px, py)
    };
    if px < x || py < y || px >= x + size.w * s || py >= y + size.h * s {
        return None;
    }
    // map the point back into this box's unscaled child space
    let (lpx, lpy) = (x + (px - x) / s, y + (py - y) / s);
    // same placement as place(), so clicks land where pixels do. Stack children
    // overlap, so the last-painted (topmost) one wins: test them back-to-front.
    let places: Vec<(usize, (&Node, ChildPlace))> = children
        .iter()
        .zip(child_places(*dir, style, children, size))
        .enumerate()
        .collect();
    let ordered: Vec<_> = if let Dir::Stack = dir {
        places.into_iter().rev().collect()
    } else {
        places
    };
    for (i, (child, p)) in ordered {
        if let Some(mut path) = hit(child, x + p.dx, y + p.dy, p.fw, p.fh, lpx, lpy) {
            let mut full = vec![i];
            full.append(&mut path);
            return Some(full);
        }
    }
    Some(vec![]) // inside this node, no child hit
}

/// A pointer event, carrying the index path of the node it targets
/// (empty path = the root).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PointerEvent {
    /// The pointer entered this node (it wasn't under the pointer before).
    Enter(Vec<usize>),
    /// The pointer left this node.
    Leave(Vec<usize>),
    /// The pointer moved while this node holds capture (see `press`) — delivered
    /// instead of enter/leave so a drag keeps targeting the captured node.
    Move(Vec<usize>),
}

/// Stateful pointer router over a scene: turns raw moves into enter/leave
/// events (DOM semantics), tracks hover + focus, and supports pointer capture
/// (a pressed node keeps receiving moves until release). Keyboard events route
/// to `focused()`. Hold one per input device.
#[derive(Debug, Default, Clone)]
pub struct Pointer {
    hover: Option<Vec<usize>>,
    focus: Option<Vec<usize>>,
    capture: Option<Vec<usize>>,
}

impl Pointer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuild a pointer from previously-read paths. For hosts that thread the
    /// router state through their own value type (e.g. Vela's `pointer_route`,
    /// which stores hover/focus/captured in a Map and reconstructs the pointer
    /// each call) rather than holding a `Pointer` directly.
    pub fn from_parts(
        hover: Option<Vec<usize>>,
        focus: Option<Vec<usize>>,
        capture: Option<Vec<usize>>,
    ) -> Self {
        Self {
            hover,
            focus,
            capture,
        }
    }

    /// The node path currently under the pointer, or `None` if outside the root.
    pub fn hover(&self) -> Option<&[usize]> {
        self.hover.as_deref()
    }

    /// The focused node path (set by the last in-bounds `press`), if any. This
    /// is where keyboard events are dispatched.
    pub fn focused(&self) -> Option<&[usize]> {
        self.focus.as_deref()
    }

    /// The node capturing the pointer (during a press/drag), if any.
    pub fn captured(&self) -> Option<&[usize]> {
        self.capture.as_deref()
    }

    /// The target for a keyboard event: the focused node (keys go to focus).
    pub fn key_target(&self) -> Option<&[usize]> {
        self.focused()
    }

    /// Move the pointer to `(x, y)`. While a node holds capture, this returns a
    /// single `Move(captured)` and leaves hover unchanged (drag semantics).
    /// Otherwise it returns the hover change: nodes left (deepest-first), then
    /// nodes entered (shallowest-first).
    pub fn moved(&mut self, root: &Node, x: f32, y: f32) -> Vec<PointerEvent> {
        if let Some(cap) = &self.capture {
            return vec![PointerEvent::Move(cap.clone())];
        }
        let new_path = hit_test(root, x, y);
        let events = hover_diff(self.hover.as_deref(), new_path.as_deref());
        self.hover = new_path;
        events
    }

    /// Press at `(x, y)`: if a node is hit, focus it and start capturing it;
    /// returns the hit path.
    pub fn press(&mut self, root: &Node, x: f32, y: f32) -> Option<Vec<usize>> {
        let hit = hit_test(root, x, y);
        if hit.is_some() {
            self.focus.clone_from(&hit);
            self.capture.clone_from(&hit);
        }
        hit
    }

    /// Release pointer capture (e.g. on button-up) and re-sync hover to the
    /// geometry at `(x, y)`, returning the enter/leave events that reconciles.
    pub fn release(&mut self, root: &Node, x: f32, y: f32) -> Vec<PointerEvent> {
        self.capture = None;
        self.moved(root, x, y)
    }
}

/// The chain of node paths from the root (`[]`) down to `path`, inclusive —
/// e.g. `[0, 1]` → `[[], [0], [0, 1]]`.
fn node_chain(path: &[usize]) -> Vec<Vec<usize>> {
    (0..=path.len()).map(|k| path[..k].to_vec()).collect()
}

/// The enter/leave events when the hovered node path changes from `old` to
/// `new` (either `None` = outside the scene): the nodes left, deepest-first,
/// then the nodes entered, shallowest-first, touching only the nodes that
/// actually changed (shared ancestors are untouched). This is the stateless
/// core of `Pointer::moved`, exposed so a caller holding its own hover state
/// (e.g. a Vela program) can compute the same events.
pub fn hover_diff(old: Option<&[usize]>, new: Option<&[usize]>) -> Vec<PointerEvent> {
    let old = old.map(node_chain).unwrap_or_default();
    let new = new.map(node_chain).unwrap_or_default();
    let common = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let mut events = Vec::new();
    for node in old[common..].iter().rev() {
        events.push(PointerEvent::Leave(node.clone()));
    }
    for node in &new[common..] {
        events.push(PointerEvent::Enter(node.clone()));
    }
    events
}

/// A rendered RGBA pixel buffer (`w*h*4` bytes).
pub struct Pixmap {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

impl Pixmap {
    pub fn pixel(&self, x: u32, y: u32) -> Color {
        let i = ((y * self.w + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

/// Software-rasterize draw commands into a pixel buffer (no GPU). Fills paint
/// their color; text is drawn as a muted placeholder block (no font shaping).
pub fn rasterize(cmds: &[DrawCmd], w: u32, h: u32, bg: Color) -> Pixmap {
    let rgba: Vec<u8> = bg
        .iter()
        .copied()
        .cycle()
        .take((w * h * 4) as usize)
        .collect();
    let mut pm = Pixmap { w, h, rgba };
    // Clip stack; the base is the whole canvas. Each PushClip intersects.
    let full = Rect {
        x: 0.0,
        y: 0.0,
        w: w as f32,
        h: h as f32,
    };
    let mut clips = vec![full];
    // Transform stack; `cur` is the composed active transform (screen→screen).
    // Identity is the fast, axis-aligned path; a rotation triggers the slow,
    // per-pixel inverse-mapped path below.
    let mut tstack: Vec<[f32; 6]> = Vec::new();
    let mut cur = IDENTITY;
    for cmd in cmds {
        let clip = *clips.last().unwrap();
        let rot = cur != IDENTITY;
        match cmd {
            DrawCmd::Fill { rect, color } => {
                if rot {
                    draw_rect_tf(&mut pm, *rect, 0.0, *color, 0.0, cur, clip)
                } else {
                    fill_rect(&mut pm, rect.x, rect.y, rect.w, rect.h, *color, clip)
                }
            }
            DrawCmd::RoundedFill {
                rect,
                color,
                radius,
            } => {
                if rot {
                    draw_rect_tf(&mut pm, *rect, *radius, *color, 0.0, cur, clip)
                } else {
                    fill_round_rect(&mut pm, *rect, *radius, *color, clip)
                }
            }
            DrawCmd::Border {
                rect,
                color,
                width,
                radius,
            } => {
                if rot {
                    draw_rect_tf(&mut pm, *rect, *radius, *color, *width, cur, clip)
                } else {
                    stroke_round_rect(&mut pm, *rect, *radius, *width, *color, clip)
                }
            }
            DrawCmd::Text {
                x,
                y,
                w: tw,
                h: th,
                content,
                color,
            } => {
                let c = color.unwrap_or([200, 200, 210, 255]);
                // shortcut: glyphs aren't rotated — under a transform they are
                // placed at the mapped origin but drawn axis-aligned.
                let (ox, oy) = if rot {
                    affine_apply(cur, *x, *y)
                } else {
                    (*x, *y)
                };
                for p in text_pixels(content, ox, oy, *tw, *th) {
                    fill_rect(&mut pm, p.x, p.y, p.w, p.h, c, clip);
                }
            }
            DrawCmd::Image {
                x,
                y,
                w: iw,
                h: ih,
                scale,
                rgba,
            } => {
                // shortcut: images aren't rotated either (blit stays axis-aligned)
                let (ox, oy) = if rot {
                    affine_apply(cur, *x, *y)
                } else {
                    (*x, *y)
                };
                blit(&mut pm, ox, oy, *iw, *ih, *scale, rgba, clip)
            }
            DrawCmd::PushClip { rect } => clips.push(intersect(clip, *rect)),
            DrawCmd::PopClip => {
                if clips.len() > 1 {
                    clips.pop();
                }
            }
            DrawCmd::PushTransform { m } => {
                tstack.push(cur);
                cur = affine_mul(cur, *m);
            }
            DrawCmd::PopTransform => {
                cur = tstack.pop().unwrap_or(IDENTITY);
            }
        }
    }
    pm
}

/// Fill or stroke a rect under an active transform `cur`, by inverse-mapping
/// each candidate pixel back into the rect's local space. `width == 0` fills;
/// `width > 0` strokes a border ring of that width. `radius` rounds the corners.
/// The `clip` is applied in screen space (axis-aligned).
fn draw_rect_tf(
    pm: &mut Pixmap,
    rect: Rect,
    radius: f32,
    color: Color,
    width: f32,
    cur: [f32; 6],
    clip: Rect,
) {
    // screen-space bounding box of the four transformed corners
    let corners = [
        (rect.x, rect.y),
        (rect.x + rect.w, rect.y),
        (rect.x, rect.y + rect.h),
        (rect.x + rect.w, rect.y + rect.h),
    ];
    let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (lx, ly) in corners {
        let (sx, sy) = affine_apply(cur, lx, ly);
        minx = minx.min(sx);
        miny = miny.min(sy);
        maxx = maxx.max(sx);
        maxy = maxy.max(sy);
    }
    let x0 = minx.max(0.0).max(clip.x).floor().max(0.0) as u32;
    let y0 = miny.max(0.0).max(clip.y).floor().max(0.0) as u32;
    let x1 = ((maxx.min(clip.x + clip.w).min(pm.w as f32)).ceil().max(0.0) as u32).min(pm.w);
    let y1 = ((maxy.min(clip.y + clip.h).min(pm.h as f32)).ceil().max(0.0) as u32).min(pm.h);
    let inv = affine_inv(cur);
    // inner rect for a border ring (empty for a fill)
    let iw = (rect.w - 2.0 * width).max(0.0);
    let ih = (rect.h - 2.0 * width).max(0.0);
    let ir = (radius - width).max(0.0);
    for py in y0..y1 {
        for px in x0..x1 {
            let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
            if cx < clip.x || cy < clip.y || cx >= clip.x + clip.w || cy >= clip.y + clip.h {
                continue;
            }
            let (lx, ly) = affine_apply(inv, cx, cy);
            let inside = if width <= 0.0 {
                in_round_rect(lx, ly, rect.x, rect.y, rect.w, rect.h, radius)
            } else {
                in_round_rect(lx, ly, rect.x, rect.y, rect.w, rect.h, radius)
                    && !in_round_rect(lx, ly, rect.x + width, rect.y + width, iw, ih, ir)
            };
            if inside {
                let i = ((py * pm.w + px) * 4) as usize;
                pm.rgba[i..i + 4].copy_from_slice(&color);
            }
        }
    }
}

/// Intersection of two rects (empty — zero size — if they don't overlap).
fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    Rect {
        x,
        y,
        w: (right - x).max(0.0),
        h: (bottom - y).max(0.0),
    }
}

/// Pixel bounds `[x0,x1) × [y0,y1)` a rect covers in the pixmap — half-open
/// integer bounds (low truncated, high rounded, as the original `fill_rect`),
/// clamped to the buffer and to the active `clip` rect. Empty if they miss.
fn pixel_bounds(pm: &Pixmap, x: f32, y: f32, w: f32, h: f32, clip: Rect) -> (u32, u32, u32, u32) {
    let lo_x = x.max(0.0).max(clip.x);
    let lo_y = y.max(0.0).max(clip.y);
    let hi_x = (x + w).min(clip.x + clip.w);
    let hi_y = (y + h).min(clip.y + clip.h);
    let x0 = (lo_x as i64).clamp(0, pm.w as i64) as u32;
    let y0 = (lo_y as i64).clamp(0, pm.h as i64) as u32;
    let x1 = (hi_x.round() as i64).clamp(0, pm.w as i64) as u32;
    let y1 = (hi_y.round() as i64).clamp(0, pm.h as i64) as u32;
    (x0, y0, x1.max(x0), y1.max(y0))
}

/// Is the pixel-center `(cx, cy)` inside the rounded rect? A point is inside
/// when its distance to the nearest point of the corner-inset inner rect is
/// `<= r` (r = 0 degenerates to a plain rectangle test).
fn in_round_rect(cx: f32, cy: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    if w <= 0.0 || h <= 0.0 {
        return false;
    }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if cx < x || cy < y || cx >= x + w || cy >= y + h {
        return false;
    }
    let nx = cx.clamp(x + r, x + w - r);
    let ny = cy.clamp(y + r, y + h - r);
    let (dx, dy) = (cx - nx, cy - ny);
    dx * dx + dy * dy <= r * r
}

fn fill_round_rect(pm: &mut Pixmap, rect: Rect, radius: f32, color: Color, clip: Rect) {
    let (x0, y0, x1, y1) = pixel_bounds(pm, rect.x, rect.y, rect.w, rect.h, clip);
    for py in y0..y1 {
        for px in x0..x1 {
            if in_round_rect(
                px as f32 + 0.5,
                py as f32 + 0.5,
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                radius,
            ) {
                let i = ((py * pm.w + px) * 4) as usize;
                pm.rgba[i..i + 4].copy_from_slice(&color);
            }
        }
    }
}

/// Stroke an outline of `width` px just inside `rect`: inside the outer rounded
/// shape but outside the shape inset by `width` (radius shrinks with it).
fn stroke_round_rect(
    pm: &mut Pixmap,
    rect: Rect,
    radius: f32,
    width: f32,
    color: Color,
    clip: Rect,
) {
    if width <= 0.0 {
        return;
    }
    let (x0, y0, x1, y1) = pixel_bounds(pm, rect.x, rect.y, rect.w, rect.h, clip);
    let inner = (
        rect.x + width,
        rect.y + width,
        rect.w - 2.0 * width,
        rect.h - 2.0 * width,
        (radius - width).max(0.0),
    );
    for py in y0..y1 {
        for px in x0..x1 {
            let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
            let outer = in_round_rect(cx, cy, rect.x, rect.y, rect.w, rect.h, radius);
            let hole = in_round_rect(cx, cy, inner.0, inner.1, inner.2, inner.3, inner.4);
            if outer && !hole {
                let i = ((py * pm.w + px) * 4) as usize;
                pm.rgba[i..i + 4].copy_from_slice(&color);
            }
        }
    }
}

/// Blit a `iw*ih` RGBA image 1:1 with its top-left at `(x, y)`, clipped to the
/// buffer and the active `clip`. No scaling; out-of-range source pixels skipped.
fn blit(pm: &mut Pixmap, x: f32, y: f32, iw: u32, ih: u32, scale: f32, rgba: &[u8], clip: Rect) {
    let s = if scale > 0.0 { scale } else { 1.0 };
    // destination size in pixels; `s == 1.0` keeps the exact 1:1 blit
    let dw = (iw as f32 * s).round().max(0.0);
    let dh = (ih as f32 * s).round().max(0.0);
    let (x0, y0, x1, y1) = pixel_bounds(pm, x, y, dw, dh, clip);
    let (ox, oy) = (x.floor() as i64, y.floor() as i64);
    for py in y0..y1 {
        for px in x0..x1 {
            let dx = px as i64 - ox;
            let dy = py as i64 - oy;
            if dx < 0 || dy < 0 || dx as f32 >= dw || dy as f32 >= dh {
                continue;
            }
            // nearest source pixel (centre-sampled); for s == 1.0 this is dx, dy
            let sx = ((dx as f32 + 0.5) / s) as i64;
            let sy = ((dy as f32 + 0.5) / s) as i64;
            if sx < 0 || sy < 0 || sx >= iw as i64 || sy >= ih as i64 {
                continue;
            }
            let si = ((sy as u32 * iw + sx as u32) * 4) as usize;
            if si + 4 > rgba.len() {
                continue;
            }
            let di = ((py * pm.w + px) * 4) as usize;
            pm.rgba[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
}

fn fill_rect(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: Color, clip: Rect) {
    let (x0, y0, x1, y1) = pixel_bounds(pm, x, y, w, h, clip);
    for py in y0..y1 {
        for px in x0..x1 {
            let i = ((py * pm.w + px) * 4) as usize;
            pm.rgba[i..i + 4].copy_from_slice(&color);
        }
    }
}

/// 5x7 bitmap glyph, 7 rows top→bottom; in each row bit 4 is the leftmost of 5
/// columns. Covers A–Z, a–z, 0–9, space and common punctuation; anything else
/// renders as a box.
///
/// shortcut: 5x7 bitmap, fixed advance, no kerning/shaping; descenders (g j p
/// q y) are clipped into the 7th row rather than dropping below the baseline.
/// upgrade: a real font (cosmic-text/glyphon) with an atlas and proportional
/// metrics.
fn glyph(c: char) -> [u8; 7] {
    match c {
        ' ' => [0, 0, 0, 0, 0, 0, 0],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0E],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0x06],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x06, 0x06, 0x00, 0x06, 0x06, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x0E, 0x00, 0x00, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04],
        '\'' => [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        // lowercase: x-height in rows 2–6; ascenders reach rows 0–1,
        // descenders (g j p q y) are folded into row 6.
        'a' => [0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F],
        'b' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x1E],
        'c' => [0x00, 0x00, 0x0E, 0x11, 0x10, 0x11, 0x0E],
        'd' => [0x01, 0x01, 0x0D, 0x13, 0x11, 0x11, 0x0F],
        'e' => [0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E],
        'f' => [0x06, 0x09, 0x08, 0x1C, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x00, 0x0F, 0x11, 0x0F, 0x01, 0x0E],
        'h' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0C],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'm' => [0x00, 0x00, 0x1A, 0x15, 0x15, 0x11, 0x11],
        'n' => [0x00, 0x00, 0x16, 0x19, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E],
        'p' => [0x00, 0x00, 0x1E, 0x11, 0x1E, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0D, 0x13, 0x0F, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0F, 0x10, 0x0E, 0x01, 0x1E],
        't' => [0x08, 0x08, 0x1C, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0D],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0A],
        'x' => [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'z' => [0x00, 0x00, 0x1F, 0x02, 0x04, 0x08, 0x1F],
        _ => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F], // unknown → box
    }
}

/// Lay out `content` as 5x7 bitmap glyphs inside the box `(x, y, w, h)`: one
/// `Rect` per lit pixel, scaled to fit the height, advancing `6*scale` per
/// char, and stopping before a glyph would overflow the right edge. Shared by
/// the software rasterizer and the GPU backend so on-screen text matches the
/// readback byte-for-byte (both fill these same integer-edged rects).
pub fn text_pixels(content: &str, x: f32, y: f32, w: f32, h: f32) -> Vec<Rect> {
    let scale = (h / 7.0).floor().max(1.0);
    let adv = 6.0 * scale;
    let oy = y + ((h - 7.0 * scale) / 2.0).floor().max(0.0);
    let mut out = Vec::new();
    let mut cx = x;
    for ch in content.chars() {
        if cx + 5.0 * scale > x + w {
            break; // the next glyph would overflow the text box
        }
        let g = glyph(ch);
        for (r, row) in g.iter().enumerate() {
            for col in 0..5u32 {
                if row & (1 << (4 - col)) != 0 {
                    out.push(Rect {
                        x: cx + col as f32 * scale,
                        y: oy + r as f32 * scale,
                        w: scale,
                        h: scale,
                    });
                }
            }
        }
        cx += adv;
    }
    out
}

/// Encode a pixmap as an uncompressed 24-bit BMP (BGR, bottom-up) — no deps,
/// widely viewable.
pub fn to_bmp(pm: &Pixmap) -> Vec<u8> {
    let row_bytes = (pm.w * 3 + 3) & !3; // rows padded to a multiple of 4
    let pixel_data = row_bytes * pm.h;
    let file_size = 54 + pixel_data;
    let mut out = Vec::with_capacity(file_size as usize);
    // BITMAPFILEHEADER (14 bytes)
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(pm.w as i32).to_le_bytes());
    out.extend_from_slice(&(pm.h as i32).to_le_bytes()); // positive => bottom-up
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&pixel_data.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    // pixel rows, bottom-up, BGR
    let pad = row_bytes - pm.w * 3;
    for y in (0..pm.h).rev() {
        for x in 0..pm.w {
            let i = ((y * pm.w + x) * 4) as usize;
            out.push(pm.rgba[i + 2]);
            out.push(pm.rgba[i + 1]);
            out.push(pm.rgba[i]);
        }
        out.resize(out.len() + pad as usize, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn text_pixels_render_glyphs_and_clip_to_width() {
        // a letter produces lit pixels; a space produces none
        assert!(!text_pixels("A", 0.0, 0.0, 40.0, 14.0).is_empty());
        assert!(text_pixels("   ", 0.0, 0.0, 40.0, 14.0).is_empty());
        // all glyph pixels stay within the box; none spills past the right edge
        let (bx, bw) = (0.0f32, 40.0f32);
        for p in text_pixels("WIDE TEXT", bx, 0.0, bw, 14.0) {
            assert!(
                p.x + p.w <= bx + bw,
                "glyph pixel at {} spills past {bw}",
                p.x
            );
        }
        // more characters that fit → more pixels (advance works)
        let short = text_pixels("A", 0.0, 0.0, 100.0, 14.0).len();
        let long = text_pixels("AAAA", 0.0, 0.0, 100.0, 14.0).len();
        assert_eq!(long, short * 4, "each glyph contributes the same pixels");
        // lowercase has its own glyph now, distinct from the uppercase shape
        assert_ne!(
            glyph('a'),
            glyph('A'),
            "lowercase is no longer folded to uppercase"
        );
        assert!(!text_pixels("hello", 0.0, 0.0, 100.0, 14.0).is_empty());
    }

    #[test]
    fn wrap_lines_breaks_width_newlines_and_keeps_short_whole() {
        let fp = 10.0; // 0.6 advance => 6px/char
                       // fits on one line -> returned unchanged (no regression for fixed labels)
        assert_eq!(wrap_lines("short", fp, 1000.0), vec!["short".to_string()]);
        // explicit newlines split into lines
        assert_eq!(
            wrap_lines("a\nb", fp, 1000.0),
            vec!["a".to_string(), "b".to_string()]
        );
        // a long sentence wraps into several lines, each strictly within max_w
        let ls = wrap_lines("one two three four five", fp, 60.0);
        assert!(ls.len() >= 2, "expected multiple lines, got {ls:?}");
        for l in &ls {
            assert!(line_px(l, fp) <= 60.0 + 0.01, "line too wide: {l:?}");
        }
        // words are preserved (no characters dropped)
        assert_eq!(ls.join(" "), "one two three four five");
        // a single word longer than the line is hard-broken, not dropped
        let hb = wrap_lines("aaaaaaaaaaaaaaaa", fp, 30.0);
        assert!(hb.len() >= 2);
        assert_eq!(hb.concat(), "aaaaaaaaaaaaaaaa");
    }

    #[test]
    fn wrapped_text_measures_taller_and_emits_a_line_each() {
        let fp = 10.0;
        let n = Node::text_full(
            "one two three four five",
            60.0,
            fp,
            None,
            true,
            Align::Start,
        );
        let lines = wrap_lines("one two three four five", fp, 60.0).len() as f32;
        assert_eq!(measure(&n).h, fp * lines);
        assert_eq!(measure(&n).w, 60.0);
        let cmds = layout(&n);
        let text_cmds = cmds
            .iter()
            .filter(|c| matches!(c, DrawCmd::Text { .. }))
            .count();
        assert_eq!(text_cmds as f32, lines, "one Text cmd per wrapped line");
        // an unwrapped node stays a single line at the given size
        let u = Node::text("one two three four five", 60.0, fp);
        assert_eq!(measure(&u).h, fp);
        assert_eq!(
            layout(&u)
                .iter()
                .filter(|c| matches!(c, DrawCmd::Text { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn text_align_center_and_end_shift_x_and_tighten_width() {
        let fp = 10.0; // 0.6 advance => "abc" is 18px wide in a 100px box
        if let DrawCmd::Text { x, w, .. } = layout(&Node::text_full(
            "abc",
            100.0,
            fp,
            None,
            false,
            Align::Center,
        ))[0]
        {
            assert!((x - 41.0).abs() < 0.5, "center x = {x} (want 41)");
            assert!((w - 18.0).abs() < 0.5, "center w = {w} (want 18)");
        } else {
            panic!("expected a Text cmd");
        }
        if let DrawCmd::Text { x, w, .. } =
            layout(&Node::text_full("abc", 100.0, fp, None, false, Align::End))[0]
        {
            assert!((x - 82.0).abs() < 0.5, "end x = {x} (want 82)");
            assert!((w - 18.0).abs() < 0.5);
        } else {
            panic!("expected a Text cmd");
        }
        // Start (default) is unchanged: left edge, full box width
        if let DrawCmd::Text { x, w, .. } = layout(&Node::text("abc", 100.0, fp))[0] {
            assert_eq!(x, 0.0);
            assert_eq!(w, 100.0);
        } else {
            panic!("expected a Text cmd");
        }
    }

    #[test]
    fn row_lays_children_left_to_right_with_gap() {
        let node = Node::boxed(
            Dir::Row,
            Style {
                gap: 5.0,
                ..Default::default()
            },
            vec![Node::text("a", 10.0, 10.0), Node::text("b", 20.0, 10.0)],
        );
        // measured width = 10 + 5 + 20 = 35, height = max(10,10) = 10
        assert_eq!(measure(&node), Size { w: 35.0, h: 10.0 });
        assert_eq!(
            layout(&node),
            vec![
                DrawCmd::Text {
                    x: 0.0,
                    y: 0.0,
                    w: 10.0,
                    h: 10.0,
                    content: "a".into(),
                    color: None,
                },
                DrawCmd::Text {
                    x: 15.0,
                    y: 0.0,
                    w: 20.0,
                    h: 10.0,
                    content: "b".into(),
                    color: None,
                },
            ]
        );
    }

    #[test]
    fn gap_is_only_added_between_children() {
        // gap counts (n-1) times, so 0 or 1 child adds no gap — guards the
        // `children.len() - 1` boundary in `measure` against an off-by-one.
        let empty = Node::boxed(
            Dir::Row,
            Style {
                gap: 7.0,
                ..Default::default()
            },
            vec![],
        );
        assert_eq!(
            measure(&empty),
            Size { w: 0.0, h: 0.0 },
            "no children → no gap"
        );

        let one = Node::boxed(
            Dir::Row,
            Style {
                gap: 7.0,
                ..Default::default()
            },
            vec![Node::text("a", 10.0, 10.0)],
        );
        assert_eq!(
            measure(&one),
            Size { w: 10.0, h: 10.0 },
            "one child → no gap added"
        );

        // three children → gap added exactly twice (10+7+10+7+10 = 44)
        let three = Node::boxed(
            Dir::Row,
            Style {
                gap: 7.0,
                ..Default::default()
            },
            vec![
                Node::text("a", 10.0, 10.0),
                Node::text("b", 10.0, 10.0),
                Node::text("c", 10.0, 10.0),
            ],
        );
        assert_eq!(measure(&three).w, 44.0, "gap counted (n-1) = 2 times");
    }

    #[test]
    fn col_stacks_top_to_bottom() {
        let node = Node::boxed(
            Dir::Col,
            Style {
                gap: 4.0,
                ..Default::default()
            },
            vec![Node::text("a", 10.0, 8.0), Node::text("b", 10.0, 12.0)],
        );
        assert_eq!(measure(&node), Size { w: 10.0, h: 24.0 });
        let cmds = layout(&node);
        assert_eq!(
            cmds[1],
            DrawCmd::Text {
                x: 0.0,
                y: 12.0,
                w: 10.0,
                h: 12.0,
                content: "b".into(),
                color: None,
            }
        );
    }

    #[test]
    fn box_fill_uses_measured_size_and_padding() {
        let node = Node::boxed(
            Dir::Col,
            Style {
                gap: 0.0,
                pad: 3.0,
                color: Some([10, 20, 30, 255]),
                ..Default::default()
            },
            vec![Node::text("x", 10.0, 10.0)],
        );
        // measured: content 10x10 + pad 3 on each side = 16x16
        assert_eq!(measure(&node), Size { w: 16.0, h: 16.0 });
        let cmds = layout_at(&node, 100.0, 50.0);
        assert_eq!(
            cmds[0],
            DrawCmd::Fill {
                rect: rect(100.0, 50.0, 16.0, 16.0),
                color: [10, 20, 30, 255],
            }
        );
        // the child sits inside the padding
        assert_eq!(
            cmds[1],
            DrawCmd::Text {
                x: 103.0,
                y: 53.0,
                w: 10.0,
                h: 10.0,
                content: "x".into(),
                color: None,
            }
        );
    }

    #[test]
    fn clip_wraps_children_in_push_pop() {
        // a clipped box emits PushClip(bounds) before its children and PopClip
        // after, so the child draw is sandwiched between them.
        let node = Node::boxed(
            Dir::Col,
            Style {
                pad: 2.0,
                color: Some([1, 2, 3, 255]),
                clip: true,
                ..Default::default()
            },
            vec![Node::text("x", 8.0, 8.0)],
        );
        let cmds = layout_at(&node, 0.0, 0.0);
        // Fill (box), PushClip (box bounds), Text (child), PopClip
        let bounds = rect(0.0, 0.0, 12.0, 12.0); // 8 + pad 2 each side
        assert!(matches!(cmds[0], DrawCmd::Fill { rect, .. } if rect == bounds));
        assert_eq!(cmds[1], DrawCmd::PushClip { rect: bounds });
        assert!(matches!(&cmds[2], DrawCmd::Text { content, .. } if content == "x"));
        assert_eq!(cmds[3], DrawCmd::PopClip);
        // exactly one push, one pop, and the pop is last
        assert_eq!(
            cmds.iter()
                .filter(|c| matches!(c, DrawCmd::PushClip { .. }))
                .count(),
            1
        );
        assert_eq!(cmds.last(), Some(&DrawCmd::PopClip));
    }

    #[test]
    fn no_clip_emits_no_clip_commands() {
        // same box without `clip` must not emit any clip commands
        let node = Node::boxed(
            Dir::Col,
            Style {
                color: Some([1, 2, 3, 255]),
                ..Default::default()
            },
            vec![Node::text("x", 8.0, 8.0)],
        );
        let cmds = layout_at(&node, 0.0, 0.0);
        assert!(!cmds
            .iter()
            .any(|c| matches!(c, DrawCmd::PushClip { .. } | DrawCmd::PopClip)));
    }

    #[test]
    fn rasterize_paints_fill_and_leaves_bg() {
        let cmds = vec![DrawCmd::Fill {
            rect: rect(2.0, 2.0, 3.0, 3.0),
            color: [255, 0, 0, 255],
        }];
        let pm = rasterize(&cmds, 10, 10, [0, 0, 0, 255]);
        assert_eq!(pm.pixel(3, 3), [255, 0, 0, 255]); // inside the rect
        assert_eq!(pm.pixel(0, 0), [0, 0, 0, 255]); // background
        assert_eq!(pm.pixel(5, 5), [0, 0, 0, 255]); // x1/y1 are exclusive
    }

    #[test]
    fn rotation_turns_a_wide_rect_upright() {
        // a 40x20 rect centred at (50,50) covers x[30,70] y[40,60] unrotated.
        // rotated 90° about its centre it becomes 20 wide x 40 tall: x[40,60]
        // y[30,70]. So a point above the centre (only inside once rotated) fills,
        // and a point to the left (inside only UNrotated) does not — proving the
        // rasterizer actually rotated rather than drawing the axis-aligned rect.
        let red = [200, 10, 10, 255];
        let cmds = vec![
            DrawCmd::PushTransform {
                m: rot_about(std::f32::consts::FRAC_PI_2, 50.0, 50.0),
            },
            DrawCmd::Fill {
                rect: rect(30.0, 40.0, 40.0, 20.0),
                color: red,
            },
            DrawCmd::PopTransform,
        ];
        let pm = rasterize(&cmds, 100, 100, [0, 0, 0, 0]);
        assert_eq!(pm.pixel(50, 35), red, "top: inside only after rotation");
        assert_eq!(pm.pixel(50, 65), red, "bottom: inside only after rotation");
        assert_eq!(
            pm.pixel(33, 50),
            [0, 0, 0, 0],
            "left: inside only unrotated"
        );
        assert_eq!(
            pm.pixel(67, 50),
            [0, 0, 0, 0],
            "right: inside only unrotated"
        );
        assert_eq!(pm.pixel(50, 50), red, "centre is always covered");
    }

    #[test]
    fn transform_stack_pops_back_to_identity() {
        // after a Push/Pop pair, drawing resumes axis-aligned (no leftover rot).
        let blue = [10, 10, 200, 255];
        let cmds = vec![
            DrawCmd::PushTransform {
                m: rot_about(std::f32::consts::FRAC_PI_2, 50.0, 50.0),
            },
            DrawCmd::PopTransform,
            DrawCmd::Fill {
                rect: rect(30.0, 40.0, 40.0, 20.0),
                color: blue,
            },
        ];
        let pm = rasterize(&cmds, 100, 100, [0, 0, 0, 0]);
        assert_eq!(
            pm.pixel(33, 50),
            blue,
            "left is covered again (axis-aligned)"
        );
        assert_eq!(pm.pixel(50, 35), [0, 0, 0, 0], "top is empty again");
    }

    #[test]
    fn bmp_has_valid_header_and_size() {
        let pm = rasterize(&[], 4, 4, [1, 2, 3, 255]);
        let bmp = to_bmp(&pm);
        assert_eq!(&bmp[0..2], b"BM");
        // w=4 → 12 row bytes (already 4-aligned); data = 12*4 = 48; file = 54+48
        assert_eq!(bmp.len(), 102);
    }

    #[test]
    fn nested_row_in_col() {
        let row = Node::boxed(
            Dir::Row,
            Style {
                gap: 2.0,
                ..Default::default()
            },
            vec![Node::text("a", 5.0, 5.0), Node::text("b", 5.0, 5.0)],
        );
        let col = Node::boxed(
            Dir::Col,
            Style {
                gap: 1.0,
                ..Default::default()
            },
            vec![Node::text("title", 30.0, 6.0), row],
        );
        // width = max(30, row(5+2+5=12)) = 30; height = 6 + 1 + 5 = 12
        assert_eq!(measure(&col), Size { w: 30.0, h: 12.0 });
    }

    /// A known layout, hit-tested at points whose owning node we can hand-verify.
    fn hit_scene() -> Node {
        Node::boxed(
            Dir::Col,
            Style {
                gap: 8.0,
                pad: 10.0,
                ..Default::default()
            },
            vec![
                // child 0: Row(pad 6) wrapping a Text, at (10,10), size 102x30
                Node::boxed(
                    Dir::Row,
                    Style {
                        pad: 6.0,
                        ..Default::default()
                    },
                    vec![Node::text("A", 90.0, 18.0)], // Text at (16,16) 90x18
                ),
                // child 1: Text at (10,48), 140x16
                Node::text("B", 140.0, 16.0),
                // child 2: Row(gap 8) of two pills at (10,72), each 56x26
                Node::boxed(
                    Dir::Row,
                    Style {
                        gap: 8.0,
                        ..Default::default()
                    },
                    vec![pill(), pill()],
                ),
            ],
        )
    }

    fn pill() -> Node {
        Node::boxed(
            Dir::Row,
            Style {
                w: Some(56.0),
                h: Some(26.0),
                ..Default::default()
            },
            vec![],
        )
    }

    #[test]
    fn hit_test_routes_to_deepest_node() {
        let s = hit_scene();
        assert_eq!(hit_test(&s, 20.0, 20.0), Some(vec![0, 0])); // the Text in the Row
        assert_eq!(hit_test(&s, 12.0, 18.0), Some(vec![0])); // the Row's padding, not its Text
        assert_eq!(hit_test(&s, 100.0, 50.0), Some(vec![1])); // Text "B"
        assert_eq!(hit_test(&s, 15.0, 80.0), Some(vec![2, 0])); // first pill
        assert_eq!(hit_test(&s, 80.0, 80.0), Some(vec![2, 1])); // second pill
        assert_eq!(hit_test(&s, 5.0, 5.0), Some(vec![])); // root's padding
        assert_eq!(hit_test(&s, 500.0, 500.0), None); // outside everything
    }

    #[test]
    fn pointer_enter_leave_follows_dom_order() {
        use PointerEvent::{Enter, Leave};
        let s = hit_scene();
        let mut p = Pointer::new();

        // Entering from outside: enter the whole chain, shallowest-first.
        assert_eq!(
            p.moved(&s, 20.0, 20.0),
            vec![Enter(vec![]), Enter(vec![0]), Enter(vec![0, 0])]
        );
        assert_eq!(p.hover(), Some([0, 0].as_slice()));

        // A move that stays on the same node emits nothing.
        assert_eq!(p.moved(&s, 21.0, 21.0), vec![]);

        // [0,0] -> [1]: leave the Text and its Row (deepest-first), enter "B".
        assert_eq!(
            p.moved(&s, 100.0, 50.0),
            vec![Leave(vec![0, 0]), Leave(vec![0]), Enter(vec![1])]
        );

        // Moving out of the scene leaves the current chain, deepest-first.
        assert_eq!(
            p.moved(&s, 500.0, 500.0),
            vec![Leave(vec![1]), Leave(vec![])]
        );
        assert_eq!(p.hover(), None);
    }

    #[test]
    fn hover_diff_is_the_stateless_core() {
        use PointerEvent::{Enter, Leave};
        // outside -> [0,0]: enter the whole chain shallowest-first
        assert_eq!(
            hover_diff(None, Some(&[0, 0])),
            vec![Enter(vec![]), Enter(vec![0]), Enter(vec![0, 0])]
        );
        // sibling switch under a shared ancestor: only the leaves swap
        assert_eq!(
            hover_diff(Some(&[2, 0]), Some(&[2, 1])),
            vec![Leave(vec![2, 0]), Enter(vec![2, 1])]
        );
        // leaving the scene: leave the chain deepest-first
        assert_eq!(
            hover_diff(Some(&[1]), None),
            vec![Leave(vec![1]), Leave(vec![])]
        );
        // no change: nothing
        assert_eq!(hover_diff(Some(&[0]), Some(&[0])), vec![]);
    }

    #[test]
    fn pointer_switches_siblings_without_touching_shared_ancestor() {
        use PointerEvent::{Enter, Leave};
        let s = hit_scene();
        let mut p = Pointer::new();
        p.moved(&s, 15.0, 80.0); // onto the first pill [2,0]
                                 // -> second pill [2,1]: shared Row [2] stays; only the pills swap.
        assert_eq!(
            p.moved(&s, 80.0, 80.0),
            vec![Leave(vec![2, 0]), Enter(vec![2, 1])]
        );
    }

    #[test]
    fn pointer_press_sets_focus_and_misses_keep_it() {
        let s = hit_scene();
        let mut p = Pointer::new();
        assert_eq!(p.press(&s, 15.0, 80.0), Some(vec![2, 0]));
        assert_eq!(p.focused(), Some([2, 0].as_slice()));
        // A press outside hits nothing and leaves focus untouched.
        assert_eq!(p.press(&s, 500.0, 500.0), None);
        assert_eq!(p.focused(), Some([2, 0].as_slice()));
    }

    #[test]
    fn capture_keeps_target_during_drag_then_release_resyncs() {
        let s = hit_scene();
        let mut p = Pointer::new();
        // press on the first pill: focus + capture, and keys go to it
        assert_eq!(p.press(&s, 15.0, 80.0), Some(vec![2, 0]));
        assert_eq!(p.captured(), Some([2, 0].as_slice()));
        assert_eq!(p.key_target(), Some([2, 0].as_slice()));
        // dragging far outside still targets the captured node (no leave)
        assert_eq!(
            p.moved(&s, 500.0, 500.0),
            vec![PointerEvent::Move(vec![2, 0])]
        );
        assert_eq!(p.hover(), None, "hover is untouched during capture");
        // release over the Text "B": capture clears, hover reconciles to geometry
        p.release(&s, 100.0, 50.0);
        assert_eq!(p.captured(), None);
        assert_eq!(p.hover(), Some([1].as_slice()));
    }

    fn styled(style: Style) -> Node {
        Node::boxed(Dir::Col, style, vec![])
    }

    #[test]
    fn offset_translates_fill_and_hit() {
        let red = [255, 0, 0, 255];
        let white = [255, 255, 255, 255];
        let node = styled(Style {
            w: Some(4.0),
            h: Some(4.0),
            color: Some(red),
            offset: (3.0, 2.0),
            ..Default::default()
        });
        let pm = rasterize(&layout(&node), 10, 10, white);
        assert_eq!(pm.pixel(0, 0), white, "origin is empty — the box moved");
        assert_eq!(pm.pixel(3, 2), red, "fill shifted to the offset");
        assert_eq!(pm.pixel(6, 5), red, "and spans its size from there");
        // hit-testing mirrors the translate
        assert_eq!(hit_test(&node, 4.0, 3.0), Some(vec![]));
        assert_eq!(hit_test(&node, 1.0, 1.0), None);
    }

    #[test]
    fn scale_grows_box_about_its_origin_and_hits() {
        let red = [255, 0, 0, 255];
        let white = [255, 255, 255, 255];
        // a 4x4 box at (2,2) scaled 2x → 8x8 covering [2,10)
        let node = Node::boxed(
            Dir::Col,
            Style {
                w: Some(4.0),
                h: Some(4.0),
                color: Some(red),
                offset: (2.0, 2.0),
                scale: 2.0,
                ..Default::default()
            },
            vec![],
        );
        let cmds = layout(&node);
        assert_eq!(
            cmds[0],
            DrawCmd::Fill {
                rect: rect(2.0, 2.0, 8.0, 8.0),
                color: red,
            },
            "fill anchored at origin, size doubled"
        );
        let pm = rasterize(&cmds, 16, 16, white);
        assert_eq!(pm.pixel(9, 9), red, "scaled box reaches to (10,10)");
        assert_eq!(pm.pixel(11, 11), white, "but no further");
        // hit-testing mirrors the scale: inside the grown bounds, outside past them
        assert_eq!(hit_test(&node, 9.0, 9.0), Some(vec![]));
        assert_eq!(hit_test(&node, 11.0, 11.0), None);
    }

    #[test]
    fn scale_composes_with_child_offsets() {
        // parent scale 2x; a child text at local (pad 1 → (1,1)) 2x2 should land
        // at screen (2,2) with size 4x4.
        let node = Node::boxed(
            Dir::Col,
            Style {
                pad: 1.0,
                scale: 2.0,
                ..Default::default()
            },
            vec![Node::text("x", 2.0, 2.0)],
        );
        let cmds = layout(&node);
        assert_eq!(
            cmds[0],
            DrawCmd::Text {
                x: 2.0,
                y: 2.0,
                w: 4.0,
                h: 4.0,
                content: "x".into(),
                color: None,
            }
        );
    }

    fn child_xy(cmds: &[DrawCmd]) -> (f32, f32) {
        match cmds.iter().find(|c| matches!(c, DrawCmd::Text { .. })) {
            Some(DrawCmd::Text { x, y, .. }) => (*x, *y),
            _ => panic!("no text command"),
        }
    }

    #[test]
    fn main_and_cross_alignment_place_the_child() {
        // a 100x100 Col with one 20x10 child; check where the child lands for
        // each alignment. Col: main axis = vertical, cross axis = horizontal.
        let mk = |main, cross| {
            Node::boxed(
                Dir::Col,
                Style {
                    w: Some(100.0),
                    h: Some(100.0),
                    main,
                    cross,
                    ..Default::default()
                },
                vec![Node::text("x", 20.0, 10.0)],
            )
        };
        // default start/start packs top-left — unchanged behavior
        assert_eq!(
            child_xy(&layout(&mk(Align::Start, Align::Start))),
            (0.0, 0.0)
        );
        // main centers vertically (free 90 → lead 45); cross centers horiz (40)
        assert_eq!(
            child_xy(&layout(&mk(Align::Center, Align::Center))),
            (40.0, 45.0)
        );
        // end pins to the far edge on each axis
        assert_eq!(child_xy(&layout(&mk(Align::End, Align::End))), (80.0, 90.0));
    }

    #[test]
    fn flex_children_split_main_space_after_inflexible() {
        let gray = [9, 9, 9, 255];
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let fixed = |c, w| {
            Node::boxed(
                Dir::Col,
                Style {
                    w: Some(w),
                    h: Some(10.0),
                    color: Some(c),
                    ..Default::default()
                },
                vec![],
            )
        };
        let flexed = |c, f| {
            Node::boxed(
                Dir::Col,
                Style {
                    h: Some(10.0),
                    color: Some(c),
                    flex: f,
                    ..Default::default()
                },
                vec![],
            )
        };
        // Row 100 wide: a fixed 40-wide child, then flex 1 and flex 3 split the
        // remaining 60 → 15 and 45.
        let row = Node::boxed(
            Dir::Row,
            Style {
                w: Some(100.0),
                h: Some(10.0),
                ..Default::default()
            },
            vec![fixed(gray, 40.0), flexed(red, 1.0), flexed(blue, 3.0)],
        );
        let fills: Vec<Rect> = layout(&row)
            .iter()
            .filter_map(|c| match c {
                DrawCmd::Fill { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(
            fills[0],
            rect(0.0, 0.0, 40.0, 10.0),
            "fixed keeps its width"
        );
        assert_eq!(fills[1], rect(40.0, 0.0, 15.0, 10.0), "flex 1 → 1/4 of 60");
        assert_eq!(fills[2], rect(55.0, 0.0, 45.0, 10.0), "flex 3 → 3/4 of 60");
    }

    #[test]
    fn text_carries_its_color_or_none() {
        let green = [0, 200, 0, 255];
        let cmds = layout(&Node::text_colored("x", 8.0, 8.0, green));
        assert!(
            matches!(cmds[0], DrawCmd::Text { color: Some(c), .. } if c == green),
            "colored text keeps its color in the draw command"
        );
        let plain = layout(&Node::text("x", 8.0, 8.0));
        assert!(
            matches!(plain[0], DrawCmd::Text { color: None, .. }),
            "plain text leaves color to the backend default"
        );
    }

    #[test]
    fn cross_stretch_fills_child_to_box_cross_extent() {
        // a child with no pinned height has intrinsic h=0; under cross=Stretch
        // it is forced to the row's full inner height.
        let child = Node::boxed(
            Dir::Col,
            Style {
                w: Some(20.0),
                color: Some([255, 0, 0, 255]),
                ..Default::default()
            },
            vec![],
        );
        let row = Node::boxed(
            Dir::Row,
            Style {
                w: Some(60.0),
                h: Some(40.0),
                cross: Align::Stretch,
                ..Default::default()
            },
            vec![child],
        );
        let fill = layout(&row)
            .iter()
            .find_map(|c| match c {
                DrawCmd::Fill { rect, .. } => Some(*rect),
                _ => None,
            })
            .unwrap();
        assert_eq!(fill, rect(0.0, 0.0, 20.0, 40.0), "stretched to full height");
    }

    #[test]
    fn hit_test_follows_center_alignment() {
        // a 100x100 Col centering its one 20x10 child → child spans [40,60)x[45,55).
        let child = Node::boxed(
            Dir::Col,
            Style {
                w: Some(20.0),
                h: Some(10.0),
                color: Some([1, 2, 3, 255]),
                ..Default::default()
            },
            vec![],
        );
        let root = Node::boxed(
            Dir::Col,
            Style {
                w: Some(100.0),
                h: Some(100.0),
                main: Align::Center,
                cross: Align::Center,
                ..Default::default()
            },
            vec![child],
        );
        // click in the centered child routes to it; the old top-left spot does not
        assert_eq!(hit_test(&root, 50.0, 50.0), Some(vec![0]));
        assert_eq!(hit_test(&root, 5.0, 5.0), Some(vec![]));
    }

    #[test]
    fn stack_overlaps_children_and_topmost_wins_hits() {
        // a Stack shares one origin across children, painting them in order
        // (z-order). Here a full 100x100 background with a 40x40 overlay on top.
        let bg = Node::boxed(
            Dir::Col,
            Style {
                w: Some(100.0),
                h: Some(100.0),
                color: Some([1, 1, 1, 255]),
                ..Default::default()
            },
            vec![],
        );
        let overlay = Node::boxed(
            Dir::Col,
            Style {
                w: Some(40.0),
                h: Some(40.0),
                color: Some([2, 2, 2, 255]),
                ..Default::default()
            },
            vec![],
        );
        let root = Node::boxed(
            Dir::Stack,
            Style {
                w: Some(100.0),
                h: Some(100.0),
                ..Default::default()
            },
            vec![bg, overlay],
        );
        // both children sit at the same top-left origin
        let cmds = layout(&root);
        let fills: Vec<_> = cmds
            .iter()
            .filter_map(|c| match c {
                DrawCmd::Fill { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(fills[0], rect(0.0, 0.0, 100.0, 100.0), "background fills");
        assert_eq!(
            fills[1],
            rect(0.0, 0.0, 40.0, 40.0),
            "overlay at same origin"
        );
        // where they overlap, the topmost (overlay, index 1) takes the hit
        assert_eq!(hit_test(&root, 10.0, 10.0), Some(vec![1]));
        // outside the overlay, the background (index 0) takes it
        assert_eq!(hit_test(&root, 70.0, 70.0), Some(vec![0]));
    }

    #[test]
    fn main_alignment_is_inert_without_free_space() {
        // no pinned main size → box hugs content → nothing to distribute, so
        // main alignment can't move the child off the top-left.
        let node = Node::boxed(
            Dir::Col,
            Style {
                main: Align::Center,
                cross: Align::Center,
                ..Default::default()
            },
            vec![Node::text("x", 20.0, 10.0)],
        );
        assert_eq!(child_xy(&layout(&node)), (0.0, 0.0));
    }

    #[test]
    fn scale_scales_the_clip_rect() {
        // clip and scale are each tested alone; their interaction is not. A
        // clipping box that is also scaled must scale its PushClip rect with
        // the subtree — otherwise children get confined to the wrong, unscaled
        // region. Locks the PushClip arm of `scale_cmds`.
        let node = Node::boxed(
            Dir::Col,
            Style {
                w: Some(20.0),
                h: Some(20.0),
                clip: true,
                scale: 2.0,
                ..Default::default()
            },
            vec![Node::text("x", 2.0, 2.0)],
        );
        let cmds = layout(&node);
        let clip = cmds
            .iter()
            .find_map(|c| match c {
                DrawCmd::PushClip { rect } => Some(*rect),
                _ => None,
            })
            .expect("a clipping box should emit a PushClip");
        assert_eq!(
            (clip.x, clip.y, clip.w, clip.h),
            (0.0, 0.0, 40.0, 40.0),
            "the clip rect must scale 2x about the origin with the subtree"
        );
    }

    #[test]
    fn rounded_fill_clips_corners_keeps_center() {
        let red = [255, 0, 0, 255];
        let white = [255, 255, 255, 255];
        let node = styled(Style {
            w: Some(20.0),
            h: Some(20.0),
            color: Some(red),
            radius: 6.0,
            ..Default::default()
        });
        let pm = rasterize(&layout(&node), 20, 20, white);
        assert_eq!(
            pm.pixel(0, 0),
            white,
            "corner should be clipped by the radius"
        );
        assert_eq!(pm.pixel(10, 10), red, "the center stays filled");
    }

    #[test]
    fn border_strokes_edge_not_center() {
        let blue = [0, 0, 255, 255];
        let white = [255, 255, 255, 255];
        let node = styled(Style {
            w: Some(20.0),
            h: Some(20.0),
            border: Some((2.0, blue)),
            ..Default::default()
        });
        let pm = rasterize(&layout(&node), 20, 20, white);
        assert_eq!(pm.pixel(0, 10), blue, "the edge is stroked");
        assert_eq!(
            pm.pixel(10, 10),
            white,
            "the interior is untouched (no fill)"
        );
    }

    #[test]
    fn clip_confines_children_to_the_box() {
        let green = [0, 200, 0, 255];
        let white = [255, 255, 255, 255];
        let child = styled(Style {
            w: Some(40.0),
            h: Some(40.0),
            color: Some(green),
            ..Default::default()
        });
        let parent = |clip| {
            Node::boxed(
                Dir::Col,
                Style {
                    w: Some(20.0),
                    h: Some(20.0),
                    clip,
                    ..Default::default()
                },
                vec![child.clone()],
            )
        };

        // Clipped: the oversized child is confined to the 20x20 parent.
        let pm = rasterize(&layout(&parent(true)), 40, 40, white);
        assert_eq!(pm.pixel(10, 10), green, "inside the clip stays painted");
        assert_eq!(pm.pixel(30, 30), white, "outside the clip is cut away");

        // Unclipped: the same child paints past the parent's bounds.
        let pm2 = rasterize(&layout(&parent(false)), 40, 40, white);
        assert_eq!(pm2.pixel(30, 30), green, "without clip the child overflows");
    }

    #[test]
    fn image_blits_pixels_at_its_position() {
        let white = [255, 255, 255, 255];
        // 2x2 image: red, green / blue, black
        let r = [255, 0, 0, 255];
        let g = [0, 255, 0, 255];
        let b = [0, 0, 255, 255];
        let k = [0, 0, 0, 255];
        let rgba: Vec<u8> = [r, g, b, k].concat();
        // placed at (1,1) inside a padded box so the blit lands at an offset
        let node = Node::boxed(
            Dir::Col,
            Style {
                pad: 1.0,
                ..Default::default()
            },
            vec![Node::image(2, 2, rgba)],
        );
        let pm = rasterize(&layout(&node), 6, 6, white);
        assert_eq!(pm.pixel(1, 1), r);
        assert_eq!(pm.pixel(2, 1), g);
        assert_eq!(pm.pixel(1, 2), b);
        assert_eq!(pm.pixel(2, 2), k);
        assert_eq!(
            pm.pixel(4, 4),
            white,
            "nothing painted beyond the 2x2 image"
        );
    }

    #[test]
    fn scaled_image_resamples_source_pixels() {
        let white = [255, 255, 255, 255];
        // 2x2 image: red, green / blue, black
        let r = [255, 0, 0, 255];
        let g = [0, 255, 0, 255];
        let b = [0, 0, 255, 255];
        let k = [0, 0, 0, 255];
        let rgba: Vec<u8> = [r, g, b, k].concat();
        // the box scales its subtree 2x about its own top-left, so the 2x2 image
        // is drawn at 4x4 — each source pixel becomes a 2x2 block (nearest).
        let node = Node::boxed(
            Dir::Col,
            Style {
                scale: 2.0,
                ..Default::default()
            },
            vec![Node::image(2, 2, rgba)],
        );
        let pm = rasterize(&layout(&node), 8, 8, white);
        // top-left source pixel (red) fills dest (0..2, 0..2)
        assert_eq!(pm.pixel(0, 0), r);
        assert_eq!(pm.pixel(1, 1), r);
        // the other three source pixels land in their own 2x2 blocks
        assert_eq!(pm.pixel(2, 0), g, "src (1,0) → dest x 2..4");
        assert_eq!(pm.pixel(0, 2), b, "src (0,1) → dest y 2..4");
        assert_eq!(pm.pixel(3, 3), k, "src (1,1) → dest (2..4, 2..4)");
        // the image now covers 4x4; just past it is still background
        assert_eq!(
            pm.pixel(4, 4),
            white,
            "nothing painted beyond the 4x4 image"
        );
    }

    #[test]
    fn hit_test_follows_a_rotated_box() {
        // A 100x100 root rotated 180° about its centre (50,50): that maps every
        // point (x,y) -> (100-x, 100-y), swapping opposite corners. Its only
        // child is a 20x20 box pinned at the local top-left (0,0)-(20,20), so on
        // screen the child paints at the bottom-right (80,80)-(100,100).
        let child = Node::boxed(
            Dir::Col,
            Style {
                w: Some(20.0),
                h: Some(20.0),
                ..Default::default()
            },
            vec![],
        );
        let root = Node::boxed(
            Dir::Col,
            Style {
                w: Some(100.0),
                h: Some(100.0),
                rotation: std::f32::consts::PI, // 180°
                ..Default::default()
            },
            vec![child],
        );
        // The rotated child's on-screen corner hits the child...
        assert_eq!(hit_test(&root, 90.0, 90.0), Some(vec![0]));
        // ...while the child's *unrotated* corner now lands inside the root only
        // (the child has rotated away from it) — the old bug returned vec![0].
        assert_eq!(hit_test(&root, 10.0, 10.0), Some(vec![]));
        // A point outside the (rotation-invariant, centre-symmetric) root misses.
        assert_eq!(hit_test(&root, 120.0, 50.0), None);
    }
}
