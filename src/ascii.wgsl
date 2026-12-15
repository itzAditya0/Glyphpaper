// Glyphpaper: cell-average compute pass + glow compute pass + ASCII/transition fragment pass.

struct Uniforms {
    surface: vec2<f32>,    // target size, px
    cell: vec2<f32>,       // cell size, whole px
    grid: vec2<f32>,       // cols, rows
    uv_scale: vec2<f32>,   // target uv -> source uv (fill/fit)
    uv_offset: vec2<f32>,
    contrast: f32,
    brightness: f32,
    time: f32,             // seconds, drives scramble + cursor blink
    progress: f32,         // transition 0..1
    kind: u32,             // 0 = decode, 1 = terminal print
    seed: u32,
    prompt_len: u32,
    transitioning: u32,
    turns: u32,            // clockwise quarter turns that show the source upright
    crt: u32,              // 1 = glow, scanlines and vignette
};

@group(0) @binding(0) var<uniform> u: Uniforms;

// ---------- cell pass: average the source under each cell ----------

@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var src_sampler: sampler;
@group(0) @binding(3) var cells_out: texture_storage_2d<rgba8unorm, write>;

// Upright uv -> where that point sits in the stored (possibly sideways) source.
fn stored_uv(uv: vec2<f32>) -> vec2<f32> {
    switch u.turns {
        case 1u: { return vec2<f32>(uv.y, 1.0 - uv.x); }
        case 2u: { return 1.0 - uv; }
        case 3u: { return vec2<f32>(1.0 - uv.y, uv.x); }
        default: { return uv; }
    }
}

@compute @workgroup_size(8, 8)
fn cells(@builtin(global_invocation_id) id: vec3<u32>) {
    if (f32(id.x) >= u.grid.x || f32(id.y) >= u.grid.y) {
        return;
    }
    let origin = floor((u.surface - u.grid * u.cell) * 0.5);
    var sum = vec3<f32>(0.0);
    var n = 0.0;
    for (var j = 0u; j < 4u; j++) {
        for (var i = 0u; i < 4u; i++) {
            let sub = (vec2<f32>(f32(i), f32(j)) + 0.5) / 4.0;
            let px = origin + (vec2<f32>(id.xy) + sub) * u.cell;
            let suv = (px / u.surface) * u.uv_scale + u.uv_offset;
            if (all(suv >= vec2<f32>(0.0)) && all(suv <= vec2<f32>(1.0))) {
                sum += textureSampleLevel(src, src_sampler, stored_uv(suv), 0.0).rgb;
                n += 1.0;
            }
        }
    }
    var c = vec3<f32>(0.0); // letterbox stays black whatever the brightness
    if (n > 0.0) {
        c = clamp((sum / n - 0.5) * u.contrast + 0.5 + u.brightness, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    textureStore(cells_out, vec2<i32>(id.xy), vec4<f32>(c, 1.0));
}

// ---------- ASCII pass ----------

@group(0) @binding(4) var cells_in: texture_2d<f32>;
@group(0) @binding(5) var old_in: texture_2d<f32>;
@group(0) @binding(6) var atlas: texture_2d<f32>;
// [0, 70): ramp as atlas indices, least ink first. [70, ..): prompt text as atlas indices.
@group(0) @binding(7) var<storage, read> glyphs: array<u32>;

const RAMP_LEN: u32 = 70u;
const SOLID: u32 = 0xffffffffu;
const BLANK: u32 = 0xfffffffeu;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn ramp_glyph(c: vec3<f32>) -> u32 {
    let luma = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    return glyphs[min(u32(luma * f32(RAMP_LEN)), RAMP_LEN - 1u)];
}

fn hash(x: u32) -> u32 {
    let s = x * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn rand(a: u32, b: u32) -> f32 {
    return f32(hash(a ^ hash(b + u.seed)) >> 8u) / 16777216.0;
}

// What a cell shows right now: its glyph (or SOLID/BLANK) and color, transitions included.
struct Shown {
    glyph: u32,
    color: vec3<f32>,
};

fn shown(cell: vec2<u32>) -> Shown {
    let new_color = textureLoad(cells_in, cell, 0).rgb;
    var glyph = ramp_glyph(new_color);
    var color = new_color;

    if (u.transitioning == 1u) {
        let old_cell = vec2<u32>((vec2<f32>(cell) + 0.5) / u.grid * vec2<f32>(textureDimensions(old_in)));
        let old_color = textureLoad(old_in, old_cell, 0).rgb;
        let id = cell.y * 65536u + cell.x;
        let t = u.progress;
        if (u.kind == 0u) {
            // decode: old glyph -> scrambling random glyphs -> locked onto the new glyph
            let start = rand(id, 1u) * 0.6;
            let end = start + 0.15 + rand(id, 2u) * 0.25;
            if (t < start) {
                glyph = ramp_glyph(old_color);
                color = old_color;
            } else if (t < end) {
                let tick = u32(u.time * 20.0);
                glyph = glyphs[1u + u32(rand(id, tick + 3u) * f32(RAMP_LEN - 1u))];
                color = max(mix(old_color, new_color, (t - start) / (end - start)), vec3<f32>(0.3));
            }
        } else {
            // terminal print: clear, type the command, print rows with a cursor
            let blink = fract(u.time * 2.0) < 0.5;
            let row = f32(cell.y);
            if (t < 0.15) {
                if (row < t / 0.15 * u.grid.y) {
                    glyph = BLANK;
                } else {
                    glyph = ramp_glyph(old_color);
                    color = old_color;
                }
            } else {
                let typed = u32(clamp((t - 0.15) / 0.2, 0.0, 1.0) * f32(u.prompt_len));
                let printed = floor(clamp((t - 0.35) / 0.65, 0.0, 1.0) * (u.grid.y - 1.0));
                color = vec3<f32>(1.0);
                if (cell.y == 0u) {
                    if (cell.x < typed) {
                        glyph = glyphs[RAMP_LEN + cell.x];
                    } else if (cell.x == typed && t < 0.35 && blink) {
                        glyph = SOLID;
                    } else {
                        glyph = BLANK;
                    }
                } else if (row - 1.0 < printed) {
                    color = new_color;
                } else if (row - 1.0 == printed && cell.x == 0u && t >= 0.35 && blink) {
                    glyph = SOLID;
                } else {
                    glyph = BLANK;
                }
            }
        }
    }
    return Shown(glyph, color);
}

// Glyph density already carries brightness, so glyphs are drawn in the cell's hue at full strength.
fn vivid(c: vec3<f32>) -> vec3<f32> {
    return min(c / max(max(c.r, max(c.g, c.b)), 0.25), vec3<f32>(1.0));
}

// ---------- glow pass: what each cell shows, for the CRT glow ----------

// rgb = how bright the cell looks on average (for the wide bloom).
@group(0) @binding(8) var glow_out: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(9) var glow_in: texture_2d<f32>;
// rgb = glyph color, a = glyph code (atlas index, or SOLID_CODE / BLANK_CODE), for the halo.
@group(0) @binding(10) var shown_out: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(11) var shown_in: texture_2d<f32>;

const SOLID_CODE: u32 = 255u;
const BLANK_CODE: u32 = 254u;

@compute @workgroup_size(8, 8)
fn glow(@builtin(global_invocation_id) id: vec3<u32>) {
    if (f32(id.x) >= u.grid.x || f32(id.y) >= u.grid.y) {
        return;
    }
    let s = shown(id.xy);
    var c = vec3<f32>(0.0);
    if (s.glyph == SOLID) {
        c = vivid(s.color);
    } else if (s.glyph != BLANK) {
        // The glyph's ink coverage, from every other atlas pixel.
        let size = vec2<u32>(u.cell);
        var ink = 0.0;
        var n = 0.0;
        for (var y = 0u; y < size.y; y += 2u) {
            for (var x = 0u; x < size.x; x += 2u) {
                ink += textureLoad(atlas, vec2<u32>(s.glyph * size.x + x, y), 0).r;
                n += 1.0;
            }
        }
        c = vivid(s.color) * ink / max(n, 1.0);
    }
    textureStore(glow_out, vec2<i32>(id.xy), vec4<f32>(c, 1.0));
    var code = s.glyph;
    if (s.glyph == SOLID) {
        code = SOLID_CODE;
    } else if (s.glyph == BLANK) {
        code = BLANK_CODE;
    }
    textureStore(shown_out, vec2<i32>(id.xy), vec4<f32>(vivid(s.color), f32(code) / 255.0));
}

// The drawn glyph image at a pixel (relative to the grid), from the glow pass's cell states.
fn ink_at(p: vec2<f32>) -> vec3<f32> {
    if (any(p < vec2<f32>(0.0)) || any(p >= u.grid * u.cell)) {
        return vec3<f32>(0.0);
    }
    let cell = vec2<u32>(p / u.cell);
    let t = textureLoad(shown_in, cell, 0);
    let code = u32(round(t.a * 255.0));
    if (code == BLANK_CODE) {
        return vec3<f32>(0.0);
    }
    if (code == SOLID_CODE) {
        return t.rgb;
    }
    let inner = vec2<u32>(p) - cell * vec2<u32>(u.cell);
    return t.rgb * textureLoad(atlas, vec2<u32>(code * u32(u.cell.x) + inner.x, inner.y), 0).r;
}

// Light bleeding off the strokes themselves: eight taps around the pixel, alternating
// near (weighted double) and far.
fn halo(p: vec2<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var k = 0u; k < 8u; k++) {
        let a = (f32(k) + 0.5) * 0.7853982; // eighths of a turn, offset half a step
        let near = (k & 1u) == 0u;
        let r = select(0.5, 0.25, near) * u.cell.x;
        sum += ink_at(p + vec2<f32>(cos(a), sin(a)) * r) * select(1.0, 2.0, near);
    }
    return sum / 12.0;
}

// Glow strength: a halo around each stroke, and a wide soft bloom.
const HALO: f32 = 1.3;
const BLOOM: f32 = 0.35;
// How dark every third pixel row gets, and the corners.
const SCANLINE: f32 = 0.2;
const VIGNETTE: f32 = 0.35;

// Four bilinear taps of the cell-brightness grid, `r` cells out on the diagonals.
fn blur(uv: vec2<f32>, r: f32) -> vec3<f32> {
    let d = r / u.grid;
    var sum = vec3<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let sx = select(-1.0, 1.0, (k & 1u) == 1u);
        let sy = select(-1.0, 1.0, (k & 2u) == 2u);
        sum += textureSampleLevel(glow_in, src_sampler, uv + vec2<f32>(sx, sy) * d, 0.0).rgb;
    }
    return sum / 4.0;
}

fn crt(base: vec3<f32>, p: vec2<f32>, pos: vec2<f32>) -> vec3<f32> {
    let uv = p / (u.grid * u.cell);
    let g = halo(p) * HALO + blur(uv, 1.5) * BLOOM;
    // Screen blend: light adds without blowing glyph cores past white.
    var c = 1.0 - (1.0 - base) * (1.0 - min(g, vec3<f32>(1.0)));
    c *= 1.0 - SCANLINE * step(0.66, fract(pos.y / 3.0));
    let q = (pos / u.surface - 0.5) * 2.0;
    c *= 1.0 - VIGNETTE * smoothstep(0.6, 1.6, dot(q, q));
    return c;
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let black = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    let origin = floor((u.surface - u.grid * u.cell) * 0.5);
    let p = pos.xy - origin;
    if (any(p < vec2<f32>(0.0)) || any(p >= u.grid * u.cell)) {
        return black;
    }
    let cell = vec2<u32>(p / u.cell);
    let inner = vec2<u32>(p) - cell * vec2<u32>(u.cell);
    let s = shown(cell);
    var c = vec3<f32>(0.0);
    if (s.glyph != BLANK) {
        var ink = 1.0;
        if (s.glyph != SOLID) {
            ink = textureLoad(atlas, vec2<u32>(s.glyph * u32(u.cell.x) + inner.x, inner.y), 0).r;
        }
        c = vivid(s.color) * ink;
    }
    if (u.crt == 1u) {
        c = crt(c, p, pos.xy);
    }
    return vec4<f32>(c, 1.0);
}
