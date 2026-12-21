//! Zero-dependency Set-of-Mark (SoM) pixel renderer on BGRA frames.
//! Draws crisp bounding boxes and `#N` badges directly onto the image for VLM grounding.

use crate::capture::BgraImage;
use crate::types::UiElement;

/// 5x7 bitmap font for digits `0`–`9` and `#` (each row is 5 bits, MSB on the left).
fn glyph(ch: char) -> [u8; 7] {
    match ch {
        '#' => [0b01010, 0b11111, 0b01010, 0b01010, 0b11111, 0b01010, 0b00000],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        _ => [0; 7],
    }
}

/// Distinct high-contrast BGRA colors cycled by element index.
const PALETTE: [[u8; 4]; 6] = [
    [0x44, 0x44, 0xEF, 0xFF], // red
    [0xF6, 0x82, 0x3B, 0xFF], // blue
    [0x81, 0xB9, 0x10, 0xFF], // emerald
    [0x0B, 0x9E, 0xF5, 0xFF], // amber
    [0xF7, 0x55, 0xA8, 0xFF], // purple
    [0xD4, 0xB6, 0x06, 0xFF], // cyan
];

#[inline]
fn set_px(img: &mut BgraImage, x: i32, y: i32, bgra: [u8; 4]) {
    if x >= 0 && y >= 0 && (x as u32) < img.width && (y as u32) < img.height {
        let idx = ((y as u32 * img.width + x as u32) * 4) as usize;
        img.pixels[idx..idx + 4].copy_from_slice(&bgra);
    }
}

fn fill_rect(img: &mut BgraImage, x: i32, y: i32, w: i32, h: i32, bgra: [u8; 4]) {
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w).min(img.width as i32);
    let y1 = (y + h).min(img.height as i32);
    for py in y0..y1 {
        for px in x0..x1 {
            set_px(img, px, py, bgra);
        }
    }
}

fn stroke_rect(img: &mut BgraImage, x: i32, y: i32, w: i32, h: i32, thickness: i32, bgra: [u8; 4]) {
    if w <= 0 || h <= 0 {
        return;
    }
    fill_rect(img, x, y, w, thickness, bgra);
    fill_rect(img, x, y + h - thickness, w, thickness, bgra);
    fill_rect(img, x, y, thickness, h, bgra);
    fill_rect(img, x + w - thickness, y, thickness, h, bgra);
}

fn draw_label(img: &mut BgraImage, x: i32, y: i32, text: &str, bg: [u8; 4]) {
    let char_w = 6;
    let pad_x = 3;
    let pad_y = 2;
    let box_w = text.len() as i32 * char_w + pad_x * 2 - 1;
    let box_h = 7 + pad_y * 2;
    let bx = x.clamp(0, (img.width as i32 - box_w).max(0));
    let by = y.clamp(0, (img.height as i32 - box_h).max(0));
    fill_rect(img, bx, by, box_w, box_h, bg);

    let white = [0xFF, 0xFF, 0xFF, 0xFF];
    for (ci, ch) in text.chars().enumerate() {
        let bits = glyph(ch);
        let ox = bx + pad_x + ci as i32 * char_w;
        let oy = by + pad_y;
        for (ry, row) in bits.iter().enumerate() {
            for rx in 0..5 {
                if (row & (1 << (4 - rx))) != 0 {
                    set_px(img, ox + rx, oy + ry as i32, white);
                }
            }
        }
    }
}

#[inline]
fn blend_px(img: &mut BgraImage, x: i32, y: i32, bgra: [u8; 4], alpha: u16) {
    if x >= 0 && y >= 0 && (x as u32) < img.width && (y as u32) < img.height {
        let idx = ((y as u32 * img.width + x as u32) * 4) as usize;
        let inv = 255 - alpha;
        img.pixels[idx] = ((img.pixels[idx] as u16 * inv + bgra[0] as u16 * alpha) / 255) as u8;
        img.pixels[idx + 1] = ((img.pixels[idx + 1] as u16 * inv + bgra[1] as u16 * alpha) / 255) as u8;
        img.pixels[idx + 2] = ((img.pixels[idx + 2] as u16 * inv + bgra[2] as u16 * alpha) / 255) as u8;
        img.pixels[idx + 3] = 0xFF;
    }
}

/// Overlay a subtle coordinate ruler grid (e.g. every 100px) with top & left pixel tick labels.
/// Gives multimodal LLMs exact pixel coordinate anchors for accurate clicking (<1ms on 960p).
pub fn draw_coord_grid(img: &mut BgraImage, step_px: u32) {
    let step = step_px.max(40) as i32;
    let w = img.width as i32;
    let h = img.height as i32;
    if w < step || h < step {
        return;
    }
    let line_color = [0xFF, 0xA8, 0x1E, 0xFF]; // crisp sky-cyan in BGRA
    let badge_bg = [0x45, 0x2A, 0x10, 0xFF]; // dark slate-blue pill

    // Vertical grid lines + top X-axis coordinate labels
    let mut x = step;
    while x < w {
        for y in 0..h {
            if y % 3 != 2 {
                blend_px(img, x, y, line_color, 72);
            }
        }
        let lbl = x.to_string();
        draw_label(img, (x - 12).max(2), 2, &lbl, badge_bg);
        x += step;
    }

    // Horizontal grid lines + left Y-axis coordinate labels
    let mut y = step;
    while y < h {
        for gx in 0..w {
            if gx % 3 != 2 {
                blend_px(img, gx, y, line_color, 72);
            }
        }
        let lbl = y.to_string();
        draw_label(img, 2, (y - 6).max(16), &lbl, badge_bg);
        y += step;
    }
}

/// Overlay a high-contrast white-rimmed red crosshair target at `(cx, cy)` to show the model
/// where the previous click actually landed (closed-loop visual drift correction, <0.1ms).
pub fn draw_click_marker(img: &mut BgraImage, cx: i32, cy: i32) {
    let white = [0xFF, 0xFF, 0xFF, 0xFF];
    let red = [0x20, 0x20, 0xFF, 0xFF]; // bright red in BGRA
    let rad = 14i32;

    // 1) White outer ring (r in 13..=16) + bright red target ring (r in 12..=14)
    for dy in -(rad + 2)..=(rad + 2) {
        for dx in -(rad + 2)..=(rad + 2) {
            let d2 = dx * dx + dy * dy;
            if (196..=260).contains(&d2) {
                set_px(img, cx + dx, cy + dy, white);
            }
        }
    }
    for dy in -(rad + 1)..=(rad + 1) {
        for dx in -(rad + 1)..=(rad + 1) {
            let d2 = dx * dx + dy * dy;
            if (135..=210).contains(&d2) {
                set_px(img, cx + dx, cy + dy, red);
            }
        }
    }

    // 2) Crosshair arms extending outside the ring
    let arm = rad + 7;
    fill_rect(img, cx - arm, cy - 1, arm * 2 + 1, 2, red);
    fill_rect(img, cx - 1, cy - arm, 2, arm * 2 + 1, red);

    // 3) Solid center dot with white border
    for dy in -4..=4 {
        for dx in -4..=4 {
            let d2 = dx * dx + dy * dy;
            if d2 <= 9 {
                set_px(img, cx + dx, cy + dy, red);
            } else if d2 <= 16 {
                set_px(img, cx + dx, cy + dy, white);
            }
        }
    }
}

/// Overlay Set-of-Mark bounding boxes and `#id` badges onto `img` in place.
pub fn draw_som_overlay(img: &mut BgraImage, elements: &[UiElement]) {
    for el in elements {
        let [x, y, w, h] = el.rect;
        if w < 4 || h < 4 {
            continue;
        }
        let color = PALETTE[(el.id.saturating_sub(1)) % PALETTE.len()];
        stroke_rect(img, x, y, w, h, 2, color);
        let label = format!("#{}", el.id);
        let label_y = if y >= 12 { y - 11 } else { y + 1 };
        draw_label(img, x, label_y, &label, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_coord_grid_without_panic() {
        let mut img = BgraImage {
            width: 960,
            height: 540,
            pixels: vec![0xFF; 960 * 540 * 4],
        };
        draw_coord_grid(&mut img, 100);
        // Pixel at (100, 30) should be blended with the grid line color (no longer pure white)
        let idx = (30 * 960 + 100) * 4;
        assert!(img.pixels[idx + 2] < 0xFF);
    }

    #[test]
    fn draws_click_marker_center_and_edges_safely() {
        let mut img = BgraImage {
            width: 200,
            height: 200,
            pixels: vec![0x00; 200 * 200 * 4],
        };
        draw_click_marker(&mut img, 100, 100);
        // Center pixel must be bright red in BGRA: [0x20, 0x20, 0xFF, 0xFF]
        let idx = (100 * 200 + 100) * 4;
        assert_eq!(&img.pixels[idx..idx + 4], &[0x20, 0x20, 0xFF, 0xFF]);
        // Edge clipping must never panic
        draw_click_marker(&mut img, 0, 0);
        draw_click_marker(&mut img, 199, 199);
    }
}
