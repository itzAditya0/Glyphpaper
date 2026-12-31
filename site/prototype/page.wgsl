// Appended to the app's src/ascii.wgsl: draws its cells as separate glyphs that can leave their place,
// over the web page, which shows through every cell the decode hasn't reached yet.

struct Page {
    origin: vec2<f32>, // the cell the decode spreads from
    reach: f32,        // cells from there to the farthest corner
    t: f32,            // 0 = plain page, 1 = all characters
    time: f32,
    scroll: f32,       // rows
    split: u32,        // 1 = the text layer; 2 = the picture layer, whose cells are half the size
};

@group(1) @binding(0) var<uniform> page: Page;
// The page's own small text: atlas index + 1 in the low byte (0 = none), rgb above it.
@group(1) @binding(1) var<storage, read> letters: array<u32>;
@group(1) @binding(2) var<storage, read> push: array<vec2<f32>>; // px

fn decode_start(cell: vec2<u32>) -> f32 {
    let far = distance((vec2<f32>(cell) - page.origin) * vec2<f32>(0.5, 1.0), vec2<f32>(0.0)) / page.reach;
    return 0.6 * far + 0.2 * rand(cell.y * 65536u + cell.x, 1u);
}

struct Glyph {
    @builtin(position) pos: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) glyph: u32,
    @location(2) @interpolate(flat) color: vec3<f32>,
    @location(3) @interpolate(flat) fill: vec3<f32>,
};

// How far the characters around a point (in text cells) are pushed.
fn push_at(at: vec2<f32>) -> vec2<f32> {
    let size = vec2<i32>(u.grid) / i32(page.split);
    let q = at - 0.5;
    let a = clamp(vec2<i32>(floor(q)), vec2<i32>(0), size - 1);
    let b = min(a + 1, size - 1);
    let f = clamp(q - vec2<f32>(a), vec2<f32>(0.0), vec2<f32>(1.0));
    return mix(mix(push[a.y * size.x + a.x], push[a.y * size.x + b.x], f.x), mix(push[b.y * size.x + a.x], push[b.y * size.x + b.x], f.x), f.y);
}

@vertex
fn page_vs(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Glyph {
    let cols = u32(u.grid.x);
    let cell = vec2<u32>(i % cols, i / cols);
    let parent = cell / page.split;
    let here = vec2<f32>(cell) / f32(page.split);
    let letter = letters[parent.y * (cols / page.split) + parent.x];
    let start = decode_start(parent);
    let scrambling = page.t < start + 0.16;
    var out: Glyph;
    out.fill = vec3<f32>(0.0);

    // The text layer draws the page's letters and the scramble; the picture layer all the rest.
    if (page.t <= start || (page.split == 1u) != (scrambling || letter != 0u)) {
        out.pos = vec4<f32>(2.0, 2.0, 0.0, 1.0);
        return out;
    }
    if (scrambling) {
        out.glyph = glyphs[1u + u32(rand(cell.y * 65536u + cell.x, u32(page.time * 24.0) + 3u) * f32(RAMP_LEN - 1u))];
        out.color = mix(vec3<f32>(0.5, 0.91, 0.95), vec3<f32>(0.94, 0.42, 0.89), here.x / u.grid.x);
    } else if (letter != 0u) {
        out.glyph = (letter & 0xffu) - 1u;
        out.color = vec3<f32>(vec3<u32>(letter >> 8u, letter >> 16u, letter >> 24u) & vec3<u32>(0xffu)) / 255.0;
    } else {
        let toned = textureLoad(cells_in, cell, 0);
        if (toned.a > 0.015) {
            out.glyph = ramp_glyph(toned.a);
            out.color = vivid(toned.rgb);
            out.fill = out.color * tint(toned.a);
        } else {
            // The empty paper: a dim drift of light characters where the sheet's bars were.
            let y = floor(here.y) + page.scroll;
            let n = sin(here.x * 0.09 + page.time * 0.5) + sin(y * 0.31 - page.time * 0.35 + here.x * 0.04) + sin((here.x - y) * 0.13 + page.time * 0.22);
            let d = max(n * 0.33, 0.0) * step(3.0, y - 6.0 * floor(y / 6.0));
            out.glyph = ramp_glyph(d * 0.35);
            out.color = vec3<f32>(0.10, 0.24, 0.19) * (0.5 + d);
        }
    }

    let corner = vec2<f32>(vec2<u32>(v & 1u, (v >> 1u) & 1u));
    let px = (vec2<f32>(cell) + corner) * u.cell + round(push_at(here + 0.5 / f32(page.split)));
    out.local = corner * u.cell;
    out.pos = vec4<f32>(px / u.surface * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    return out;
}

@fragment
fn page_fs(g: Glyph) -> @location(0) vec4<f32> {
    let p = min(vec2<u32>(g.local), vec2<u32>(u.cell) - 1u);
    let ink = textureLoad(atlas, vec2<u32>(g.glyph * u32(u.cell.x) + p.x, p.y), 0).r;
    let c = max(g.color * ink, g.fill);
    return vec4<f32>(c, max(c.r, max(c.g, c.b)));
}

// Black behind every cell the decode has reached.
@fragment
fn sheet_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    if (page.t <= decode_start(vec2<u32>(pos.xy / u.cell))) {
        discard;
    }
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}
