//! Glyph atlas: printable ASCII rasterized in a monospace font, plus the 70-level ramp
//! re-ordered by how much ink each glyph really has in that font.

use font_kit::canvas::{Canvas, Format, RasterizationOptions};
use font_kit::family_name::FamilyName;
use font_kit::font::Font;
use font_kit::hinting::HintingOptions;
use font_kit::properties::Properties;
use font_kit::source::SystemSource;
use pathfinder_geometry::transform2d::Transform2F;
use pathfinder_geometry::vector::{Vector2F, Vector2I};

/// Paul Bourke's 70-character ramp.
pub const RAMP: &str = "$@B%8&WM#*oahkbdpqwmZO0QLCJUYXzcvunxrjft/\\|()1{}[]?-_+~<>i!lI;:,\"^`'. ";
pub const RAMP_LEN: usize = 70;
/// Atlas holds ASCII 32..=126.
pub const FIRST: u8 = 32;
pub const COUNT: u32 = 95;

pub struct Atlas {
    pub cell_w: u32,
    pub cell_h: u32,
    /// R8, `COUNT` cells side by side.
    pub pixels: Vec<u8>,
    /// Atlas indices of `RAMP`, least ink first.
    pub ramp: [u32; RAMP_LEN],
}

fn load_font(family: &str) -> Result<Font, String> {
    SystemSource::new()
        .select_best_match(
            &[FamilyName::Title(family.into()), FamilyName::Monospace],
            &Properties::new(),
        )
        .map_err(|e| format!("font {family}: {e}"))?
        .load()
        .map_err(|e| format!("font {family}: {e}"))
}

/// Rasterize at `px` pixels per em.
pub fn build(family: &str, px: f32) -> Result<Atlas, String> {
    let font = load_font(family)?;
    let m = font.metrics();
    let scale = px / m.units_per_em as f32;
    let advance = font
        .glyph_for_char('M')
        .and_then(|g| font.advance(g).ok())
        .map_or(px * 0.6, |a| a.x() * scale);
    let cell_w = advance.ceil().max(1.0) as u32;
    let cell_h = ((m.ascent - m.descent) * scale).ceil().max(1.0) as u32;
    let baseline = (m.ascent * scale).round();

    let (w, h) = (cell_w as usize, cell_h as usize);
    let mut pixels = vec![0u8; w * COUNT as usize * h];
    let mut coverage = vec![0.0f32; COUNT as usize];
    for (i, coverage) in coverage.iter_mut().enumerate() {
        let Some(glyph) = font.glyph_for_char((FIRST + i as u8) as char) else { continue };
        // Own canvas per glyph so overhangs get clipped instead of bleeding into neighbors.
        let mut canvas = Canvas::new(Vector2I::new(w as i32, h as i32), Format::A8);
        let _ = font.rasterize_glyph(
            &mut canvas,
            glyph,
            px,
            Transform2F::from_translation(Vector2F::new(0.0, baseline)),
            HintingOptions::None,
            RasterizationOptions::GrayscaleAa,
        );
        let mut ink = 0u64;
        for y in 0..h {
            let row = &canvas.pixels[y * canvas.stride..y * canvas.stride + w];
            ink += row.iter().map(|&p| p as u64).sum::<u64>();
            let start = y * w * COUNT as usize + i * w;
            pixels[start..start + w].copy_from_slice(row);
        }
        *coverage = ink as f32 / (w * h * 255) as f32;
    }

    let mut ramp: Vec<u32> = RAMP.bytes().map(|b| (b - FIRST) as u32).collect();
    ramp.sort_by(|a, b| coverage[*a as usize].total_cmp(&coverage[*b as usize]));
    Ok(Atlas { cell_w, cell_h, pixels, ramp: ramp.try_into().unwrap() })
}

/// Installed monospace families (slow: loads one face per family, so call off the main thread).
pub fn monospace_families() -> Vec<String> {
    let source = SystemSource::new();
    let mut out: Vec<String> = source
        .all_families()
        .unwrap_or_default()
        .into_iter()
        .filter(|f| !f.starts_with('.'))
        .filter(|f| {
            source
                .select_family_by_name(f)
                .ok()
                .and_then(|fam| fam.fonts().first()?.load().ok())
                .is_some_and(|font| font.is_monospace())
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// A `size`x`size` RGBA template icon of one character (black, alpha = ink).
pub fn icon(ch: char, size: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let Ok(font) = load_font("Menlo") else { return rgba };
    let Some(glyph) = font.glyph_for_char(ch) else { return rgba };
    let px = size as f32 * 0.95;
    let m = font.metrics();
    let scale = px / m.units_per_em as f32;
    let adv = font.advance(glyph).map_or(px * 0.6, |a| a.x() * scale);
    let x = ((size as f32 - adv) / 2.0).round();
    let y = ((size as f32 + (m.cap_height * scale)) / 2.0).round();
    let mut canvas = Canvas::new(Vector2I::new(size as i32, size as i32), Format::A8);
    let _ = font.rasterize_glyph(
        &mut canvas,
        glyph,
        px,
        Transform2F::from_translation(Vector2F::new(x, y)),
        HintingOptions::None,
        RasterizationOptions::GrayscaleAa,
    );
    for py in 0..size as usize {
        for pxl in 0..size as usize {
            rgba[(py * size as usize + pxl) * 4 + 3] = canvas.pixels[py * canvas.stride + pxl];
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_is_sorted_by_ink() {
        assert_eq!(RAMP.len(), RAMP_LEN);
        let a = build("Menlo", 24.0).unwrap();
        assert!(a.cell_w > 8 && a.cell_h > a.cell_w, "monospace cell is taller than wide");
        assert_eq!(a.ramp[0], (b' ' - FIRST) as u32, "space has no ink");
        let (w, h) = (a.cell_w as usize, a.cell_h as usize);
        let ink_of = |g: usize| -> u64 {
            (0..h).flat_map(|y| &a.pixels[y * w * COUNT as usize + g * w..][..w]).map(|&p| p as u64).sum()
        };
        let ink: Vec<u64> = a.ramp.iter().map(|&i| ink_of(i as usize)).collect();
        assert!(ink.windows(2).all(|w| w[0] <= w[1]));
        assert!(ink[RAMP_LEN - 1] > ink[1] * 4, "densest glyph has much more ink than the lightest");
    }
}
