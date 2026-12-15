//! Reads a picture once to frame and tone it: where the content and the subject are,
//! what the background color is, and which levels make the glyph ramp work.

use crate::media::Frame;

/// Boxes are `[x0, y0, x1, y1]` in upright uv (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Everything that isn't plain background.
    pub content: [f32; 4],
    /// The part worth keeping when the screen's shape forces a choice.
    pub focus: [f32; 4],
    /// The background color, used for the bars when the picture doesn't cover the screen.
    pub pad: [f32; 3],
    /// Luma that maps to the emptiest glyph, and to the densest.
    pub black: f32,
    pub white: f32,
    /// Applied after the levels; below 1 lifts the midtones.
    pub gamma: f32,
}

impl Default for Look {
    /// Leaves the picture as it is.
    fn default() -> Self {
        Self { content: [0.0, 0.0, 1.0, 1.0], focus: [0.0, 0.0, 1.0, 1.0], pad: [0.0; 3], black: 0.0, white: 1.0, gamma: 1.0 }
    }
}

/// Longest side of the grid we analyze; enough for framing and averages out film grain.
const SIDE: usize = 160;
/// How far (max channel difference) a pixel can be from the background and still count as it.
const BG_DIST: f32 = 0.12;
/// Midtone target after levels. Glyphs only cover ~half a cell, so this sits above 0.5.
const MID: f32 = 0.58;

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max)
}

/// Value at `q` (0..1) of a sorted slice.
fn quantile(sorted: &[f32], q: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f32 * q).round() as usize]
}

/// The index range along one axis that leaves out `trim.0` of `mass` before it and `trim.1` after.
fn span(mass: &[f32], trim: (f32, f32)) -> (usize, usize) {
    let total: f32 = mass.iter().sum();
    if total <= 0.0 {
        return (0, mass.len());
    }
    let (mut acc, mut lo, mut hi) = (0.0, 0, mass.len());
    for (i, m) in mass.iter().enumerate() {
        if acc + m > total * trim.0 {
            lo = i;
            break;
        }
        acc += m;
    }
    acc = 0.0;
    for (i, m) in mass.iter().enumerate().rev() {
        if acc + m > total * trim.1 {
            hi = i + 1;
            break;
        }
        acc += m;
    }
    (lo, hi.max(lo + 1))
}

/// A box-averaged, upright copy of the frame, at most `SIDE` px on the longest side.
fn shrink(frame: &Frame) -> (usize, usize, Vec<[f32; 3]>) {
    let (sw, sh) = (frame.width as usize, frame.height as usize);
    let (uw, uh) = if frame.turns % 2 == 1 { (sh, sw) } else { (sw, sh) };
    let k = uw.max(uh).div_ceil(SIDE).max(1);
    let (w, h) = (uw.div_ceil(k), uh.div_ceil(k));
    let mut sum = vec![[0.0f32; 4]; w * h];
    for uy in 0..uh {
        for ux in 0..uw {
            // Upright pixel -> stored pixel (clockwise quarter turns, like the shader).
            let (x, y) = match frame.turns % 4 {
                1 => (uy, sh - 1 - ux),
                2 => (sw - 1 - ux, sh - 1 - uy),
                3 => (sw - 1 - uy, ux),
                _ => (ux, uy),
            };
            let p = &frame.data[(y * sw + x) * 4..][..4];
            let (r, b) = if frame.bgra { (p[2], p[0]) } else { (p[0], p[2]) };
            let s = &mut sum[(uy / k) * w + ux / k];
            s[0] += r as f32;
            s[1] += p[1] as f32;
            s[2] += b as f32;
            s[3] += 1.0;
        }
    }
    let px = sum.iter().map(|s| [s[0] / s[3] / 255.0, s[1] / s[3] / 255.0, s[2] / s[3] / 255.0]).collect();
    (w, h, px)
}

#[allow(clippy::needless_range_loop)] // 2D grids read clearest with x/y indices
/// Read one picture. For moving media, `combine` the looks of many frames.
pub fn analyze(frame: &Frame) -> Look {
    if frame.width == 0 || frame.height == 0 || frame.data.len() < (frame.width * frame.height * 4) as usize {
        return Look::default();
    }
    let (w, h, px) = shrink(frame);
    let at = |x: usize, y: usize| px[y * w + x];

    // Background: the median of the outer ring, if most of the ring agrees with it.
    let ring = (w.min(h) / 40).max(1);
    let border: Vec<[f32; 3]> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| x < ring || y < ring || x >= w - ring || y >= h - ring)
        .map(|(x, y)| at(x, y))
        .collect();
    let mut bg = [0.0; 3];
    for (i, c) in bg.iter_mut().enumerate() {
        let mut v: Vec<f32> = border.iter().map(|p| p[i]).collect();
        v.sort_by(f32::total_cmp);
        *c = quantile(&v, 0.5);
    }
    let agree = border.iter().filter(|p| dist(**p, bg) < BG_DIST).count() as f32 / border.len() as f32;
    let has_bg = agree > 0.5;

    // Content: what stands out from the background (or everything, without one).
    let is_content = |c: [f32; 3]| !has_bg || dist(c, bg) >= BG_DIST;
    let mut cols = vec![0.0f32; w];
    let mut rows = vec![0.0f32; h];
    for y in 0..h {
        for x in 0..w {
            if is_content(at(x, y)) {
                cols[x] += 1.0;
                rows[y] += 1.0;
            }
        }
    }
    let ((cx0, cx1), (cy0, cy1)) = if has_bg { (span(&cols, (0.003, 0.003)), span(&rows, (0.003, 0.003))) } else { ((0, w), (0, h)) };

    // Focus: where the detail and the light are, inside the content.
    let mut fcols = vec![0.0f32; w];
    let mut frows = vec![0.0f32; h];
    for y in cy0.max(1)..cy1.min(h - 1) {
        for x in cx0.max(1)..cx1.min(w - 1) {
            let c = at(x, y);
            if !is_content(c) {
                continue;
            }
            let l = luma(c);
            let grad = (luma(at(x + 1, y)) - luma(at(x - 1, y))).abs() + (luma(at(x, y + 1)) - luma(at(x, y - 1))).abs();
            let m = (dist(c, bg) + 0.1) * (0.2 + l + 4.0 * grad);
            fcols[x] += m;
            frows[y] += m;
        }
    }
    // Heads are small next to bodies, so barely trim the top; the bottom can go.
    let ((fx0, fx1), (fy0, fy1)) = (span(&fcols, (0.03, 0.03)), span(&frows, (0.004, 0.08)));

    // Levels from the content's own luma.
    let mut lumas: Vec<f32> = (cy0..cy1)
        .flat_map(|y| (cx0..cx1).map(move |x| (x, y)))
        .map(|(x, y)| at(x, y))
        .filter(|c| is_content(*c))
        .map(luma)
        .collect();
    lumas.sort_by(f32::total_cmp);
    // With a plain dark background, its grain sits under the black point and drops out. Without
    // one, dark areas are part of the picture: keep them as sparse glyphs.
    let dark_bg = has_bg && bg.iter().all(|&c| c < 0.08);
    let black = if dark_bg { quantile(&lumas, 0.01).max(luma(bg) + 0.04) } else { quantile(&lumas, 0.005) * 0.5 }.min(0.5);
    let white = quantile(&lumas, 0.995).max(black + 0.2).min(1.0);
    let mid = ((quantile(&lumas, 0.5) - black) / (white - black)).clamp(0.02, 0.98);
    // Never darken: glyphs only cover part of a cell, so the picture already loses light.
    let gamma = (MID.ln() / mid.ln()).clamp(0.55, 1.0);

    let bx = |x0: usize, y0: usize, x1: usize, y1: usize| {
        [x0 as f32 / w as f32, y0 as f32 / h as f32, x1 as f32 / w as f32, y1 as f32 / h as f32]
    };
    Look {
        content: bx(cx0, cy0, cx1, cy1),
        focus: bx(fx0.max(cx0), fy0.max(cy0), fx1.min(cx1), fy1.min(cy1)),
        pad: if has_bg { bg } else { [0.0; 3] },
        black,
        white,
        gamma,
    }
}

/// One look for a whole video or GIF from its frames' looks: the subject's box covers
/// where it goes over time (ignoring the odd outlier frame, like a flash or a cut), and the
/// levels suit most frames.
pub fn combine(looks: &[Look]) -> Look {
    let Some(first) = looks.first() else { return Look::default() };
    if looks.len() == 1 {
        return *first;
    }
    let pick = |f: &dyn Fn(&Look) -> f32, q: f32| {
        let mut v: Vec<f32> = looks.iter().map(f).collect();
        v.sort_by(f32::total_cmp);
        quantile(&v, q)
    };
    let edges = |b: &dyn Fn(&Look) -> [f32; 4], lo: f32| {
        [pick(&|l| b(l)[0], lo), pick(&|l| b(l)[1], lo), pick(&|l| b(l)[2], 1.0 - lo), pick(&|l| b(l)[3], 1.0 - lo)]
    };
    let content = edges(&|l| l.content, 0.05);
    let mut focus = edges(&|l| l.focus, 0.1);
    for i in 0..2 {
        focus[i] = focus[i].max(content[i]);
        focus[i + 2] = focus[i + 2].min(content[i + 2]).max(focus[i] + 1e-3);
    }
    let black = pick(&|l| l.black, 0.25);
    Look {
        content,
        focus,
        pad: [pick(&|l| l.pad[0], 0.5), pick(&|l| l.pad[1], 0.5), pick(&|l| l.pad[2], 0.5)],
        black,
        white: pick(&|l| l.white, 0.75).max(black + 0.2).min(1.0),
        gamma: pick(&|l| l.gamma, 0.5),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    /// Keep the subject whole; crop only what doesn't matter, bars only when it must.
    #[default]
    Auto,
    /// Cover the screen, cropping around the subject.
    Fill,
    /// Show the whole picture, with bars.
    Fit,
}

/// Which part of the picture the screen shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Target uv -> source uv: `src = target * scale + offset` (may reach outside 0..1: bars).
    pub scale: [f32; 2],
    pub offset: [f32; 2],
    /// Fade width (source uv) at each picture edge a bar meets: left, top, right, bottom.
    pub feather: [f32; 4],
}

/// How much of a picture edge fades into the bar beside it.
const FEATHER: f32 = 0.06;
/// Room kept around the subject, as a share of the content box.
const MARGIN: f32 = 0.04;

/// Frame a `src`-px picture (upright) on a `dst`-px screen.
pub fn view(look: &Look, src: [u32; 2], dst: [u32; 2], shape: Shape) -> View {
    let (sw, sh) = (src[0].max(1) as f32, src[1].max(1) as f32);
    let aspect = dst[0].max(1) as f32 / dst[1].max(1) as f32;
    // Work in source pixels so aspect ratios are real.
    let px = |b: [f32; 4]| [b[0] * sw, b[1] * sh, b[2] * sw, b[3] * sh];
    let image = [0.0, 0.0, sw, sh];
    let content = px(look.content);
    let pad = |b: [f32; 4], m: f32| {
        let (mx, my) = ((content[2] - content[0]) * m, (content[3] - content[1]) * m);
        [(b[0] - mx).max(0.0), (b[1] - my).max(0.0), (b[2] + mx).min(sw), (b[3] + my).min(sh)]
    };
    let focus = pad(px(look.focus), MARGIN);
    let center = |b: [f32; 4]| [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
    // Largest screen-shaped rect inside `b`, and smallest one around it.
    let inside = |b: [f32; 4]| {
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        if w / h > aspect { [h * aspect, h] } else { [w, w / aspect] }
    };
    let around = |b: [f32; 4]| {
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        if w / h > aspect { [w, w / aspect] } else { [h * aspect, h] }
    };
    // Place a `size` window near `want`, inside `within` where it fits, always covering `keep`.
    let place = |size: [f32; 2], want: [f32; 2], within: [f32; 4], keep: [f32; 4]| {
        let mut o = [0.0; 2];
        for a in 0..2 {
            let (lo, hi) = (within[a], within[a + 2]);
            let mut c = if size[a] <= hi - lo {
                clamp(want[a], lo + size[a] / 2.0, hi - size[a] / 2.0)
            } else {
                (lo + hi) / 2.0
            };
            c = clamp(c, keep[a + 2] - size[a] / 2.0, keep[a] + size[a] / 2.0);
            o[a] = c - size[a] / 2.0;
        }
        [o[0], o[1], o[0] + size[0], o[1] + size[1]]
    };
    let rect = match shape {
        Shape::Fill => place(inside(image), center(focus), image, center_box(focus)),
        Shape::Fit => place(around(image), center(image), image, image),
        Shape::Auto => {
            let covers = |r: [f32; 4]| r[0] <= focus[0] + 0.5 && r[1] <= focus[1] + 0.5 && r[2] >= focus[2] - 0.5 && r[3] >= focus[3] - 0.5;
            // Prefer the most context without bars: the whole picture, then just its content.
            let whole = place(inside(image), center(focus), image, center_box(focus));
            let tight = place(inside(content), center(focus), content, center_box(focus));
            if covers(whole) {
                whole
            } else if covers(tight) {
                tight
            } else {
                // Bars are unavoidable: keep the subject whole, and as large as possible.
                let mut size = around(focus);
                // Don't blow a small subject up past half the picture.
                let min = [(content[2] - content[0]) * 0.5, (content[3] - content[1]) * 0.5];
                if size[0] < min[0] && size[1] < min[1] {
                    let k = (min[0] / size[0]).min(min[1] / size[1]);
                    size = [size[0] * k, size[1] * k];
                }
                place(size, center(focus), content, focus)
            }
        }
    };
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    let bar = |gap: f32| if gap > 0.5 { FEATHER } else { 0.0 };
    View {
        scale: [w / sw, h / sh],
        offset: [rect[0] / sw, rect[1] / sh],
        feather: [bar(-rect[0]), bar(-rect[1]), bar(rect[2] - sw), bar(rect[3] - sh)],
    }
}

/// `f32::clamp` panics when rounding leaves `lo` a hair above `hi`; meet in the middle instead.
fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if lo <= hi { v.clamp(lo, hi) } else { (lo + hi) / 2.0 }
}

/// A zero-size box at the center of `b`: "keep the center in view".
fn center_box(b: [f32; 4]) -> [f32; 4] {
    let c = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
    [c[0], c[1], c[0], c[1]]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `w`x`h` black picture with a white rectangle at `r` (px).
    fn picture(w: u32, h: u32, r: [u32; 4]) -> Frame {
        let data = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let v = if x >= r[0] && x < r[2] && y >= r[1] && y < r[3] { 230 } else { 4 };
                [v, v, v, 255]
            })
            .collect();
        Frame { width: w, height: h, bgra: false, turns: 0, data, time: 0.0 }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn finds_the_content_on_a_plain_background() {
        let look = analyze(&picture(400, 800, [100, 400, 300, 800]));
        let c = look.content;
        assert!(near(c[0], 0.25) && near(c[1], 0.5) && near(c[2], 0.75) && near(c[3], 1.0), "{c:?}");
        assert!(look.pad.iter().all(|&v| v < 0.05), "black background: {:?}", look.pad);
        assert!(look.black > 0.03, "the background's grain stays below the black point: {}", look.black);
    }

    #[test]
    fn auto_keeps_a_portrait_subject_whole_and_fill_covers() {
        // Portrait phone wallpaper: subject in the bottom half, black above.
        let look = analyze(&picture(400, 800, [40, 380, 360, 800]));
        let dst = [2560, 1440];
        let v = view(&look, [400, 800], dst, Shape::Auto);
        // Every point of the subject lands on screen.
        let on_screen = |x: f32, y: f32| {
            let t = [(x - v.offset[0]) / v.scale[0], (y - v.offset[1]) / v.scale[1]];
            t.iter().all(|t| (-0.001..=1.001).contains(t))
        };
        // (The bottom may be trimmed a little: heads matter, waists less.)
        assert!(on_screen(0.1, 0.475) && on_screen(0.9, 0.95), "{v:?}");
        // The black top half is mostly cropped instead of shrinking the subject.
        assert!(v.scale[1] < 0.65, "{v:?}");
        // Bars left and right, so those picture edges fade; the bottom isn't a bar.
        assert!(v.feather[0] > 0.0 && v.feather[2] > 0.0 && v.feather[3] == 0.0, "{v:?}");

        let fill = view(&look, [400, 800], dst, Shape::Fill);
        assert!(fill.feather == [0.0; 4] && fill.offset.iter().all(|&o| o >= 0.0), "{fill:?}");
        let fit = view(&look, [400, 800], dst, Shape::Fit);
        assert!(near(fit.scale[1], 1.0) && fit.offset[0] < 0.0, "{fit:?}");
    }

    #[test]
    fn any_picture_and_screen_frame_without_panicking() {
        let sizes = [1u32, 2, 3, 7, 64, 413, 736, 1200, 4000];
        let boxes = [[0.0, 0.0, 1.0, 1.0], [0.3, 0.3, 0.3, 0.3], [0.0, 0.5, 1.0, 1.0], [0.1, 0.0, 0.11, 1.0], [0.9, 0.9, 1.0, 1.0]];
        for (&w, &h) in sizes.iter().flat_map(|w| sizes.iter().map(move |h| (w, h))) {
            for &content in &boxes {
                for &focus in &boxes {
                    let look = Look { content, focus, ..Look::default() };
                    for dst in [[2560, 1440], [1, 1], [1440, 2560], [7, 3]] {
                        for shape in [Shape::Auto, Shape::Fill, Shape::Fit] {
                            let v = view(&look, [w, h], dst, shape);
                            assert!(v.scale.iter().chain(&v.offset).all(|x| x.is_finite()), "{w}x{h} {dst:?} {shape:?} {v:?}");
                        }
                    }
                }
            }
        }
        // And the analysis itself, on degenerate frames.
        for (w, h) in [(1, 1), (1, 500), (500, 1), (3, 3)] {
            let f = picture(w, h, [0, 0, w / 2, h / 2]);
            let look = analyze(&f);
            assert!(look.black.is_finite() && look.white > look.black && look.gamma.is_finite(), "{w}x{h} {look:?}");
        }
    }

    #[test]
    fn moving_subject_stays_in_frame_and_outlier_frames_dont_count() {
        // A subject drifting left to right across a portrait video, plus one white flash frame.
        let mut looks: Vec<Look> = (0..20)
            .map(|i| {
                let x = 40 + i * 8;
                analyze(&picture(400, 800, [x, 300, x + 160, 800]))
            })
            .collect();
        looks.push(analyze(&picture(400, 800, [0, 0, 400, 800])));
        let all = combine(&looks);
        // Covers where the subject went (x 40..352 of 400) ...
        assert!(all.focus[0] < 0.15 && all.focus[2] > 0.85, "{all:?}");
        // ... but not the flash, which would mean the whole black top too.
        assert!(all.focus[1] > 0.3, "{all:?}");
        assert_eq!(combine(&looks[..1]), looks[0]);
        assert_eq!(combine(&[]), Look::default());
    }

    #[test]
    fn same_shape_pictures_are_left_alone() {
        let look = analyze(&picture(1600, 900, [0, 0, 1600, 900]));
        for shape in [Shape::Auto, Shape::Fill, Shape::Fit] {
            let v = view(&look, [1600, 900], [2560, 1440], shape);
            assert!(near(v.scale[0], 1.0) && near(v.scale[1], 1.0) && near(v.offset[0], 0.0) && near(v.offset[1], 0.0), "{shape:?} {v:?}");
        }
    }
}
