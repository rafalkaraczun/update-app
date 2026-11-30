//! Procedurally drawn tray icon (blue rounded square, white arrow) with a red
//! counter badge, so no image decoding or extra assets are needed.

use tauri::image::Image;

const S: usize = 32;

// 3x5 glyphs, one row per entry, bit 2 = left column.
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b001, 0b001, 0b001],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];
const PLUS: [u8; 5] = [0b000, 0b010, 0b111, 0b010, 0b000];

fn put(buf: &mut [u8], x: usize, y: usize, rgba: [u8; 4]) {
    if x < S && y < S {
        let i = (y * S + x) * 4;
        buf[i..i + 4].copy_from_slice(&rgba);
    }
}

fn glyph(buf: &mut [u8], g: &[u8; 5], x0: usize, y0: usize, scale: usize) {
    for (row, bits) in g.iter().enumerate() {
        for col in 0..3 {
            if bits & (0b100 >> col) != 0 {
                for dy in 0..scale {
                    for dx in 0..scale {
                        put(buf, x0 + col * scale + dx, y0 + row * scale + dy, [255, 255, 255, 255]);
                    }
                }
            }
        }
    }
}

/// RGBA pixels of the tray icon for the given update count (0 = no badge).
pub fn render(count: usize) -> Vec<u8> {
    let mut buf = vec![0u8; S * S * 4];
    let blue = [37, 99, 235, 255];
    let white = [255, 255, 255, 255];
    // Rounded square.
    for y in 1..S - 1 {
        for x in 1..S - 1 {
            let (dx, dy) = ((x as i32 - 15).abs(), (y as i32 - 15).abs());
            let corner = dx > 10 && dy > 10 && ((dx - 10).pow(2) + (dy - 10).pow(2)) > 25;
            if !corner {
                put(&mut buf, x, y, blue);
            }
        }
    }
    // Up arrow.
    for y in 8..22 {
        put(&mut buf, 14, y, white);
        put(&mut buf, 15, y, white);
        put(&mut buf, 16, y, white);
    }
    for k in 0..6 {
        for x in (15 - k)..=(15 + k) {
            put(&mut buf, x, 7 + k, white); // narrow tip at the top, widening downwards
        }
    }
    if count > 0 {
        // Red badge bottom-right, with the number (9+ above nine).
        let (bx, by, bw, bh) = (13usize, 15usize, 19usize, 17usize);
        for y in by..by + bh {
            for x in bx..bx + bw {
                let (cx, cy) = ((x as i32 - (bx + bw / 2) as i32).abs(), (y as i32 - (by + bh / 2) as i32).abs());
                let r_corner = cx > (bw as i32 / 2 - 5) && cy > (bh as i32 / 2 - 5)
                    && ((cx - (bw as i32 / 2 - 5)).pow(2) + (cy - (bh as i32 / 2 - 5)).pow(2)) > 25;
                if !r_corner {
                    put(&mut buf, x, y, [220, 38, 38, 255]);
                }
            }
        }
        if count < 10 {
            glyph(&mut buf, &DIGITS[count], bx + 6, by + 3, 2);
        } else {
            glyph(&mut buf, &DIGITS[9], bx + 2, by + 3, 2);
            glyph(&mut buf, &PLUS, bx + 10, by + 3, 2);
        }
    }
    buf
}

pub fn image(count: usize) -> Image<'static> {
    Image::new_owned(render(count), S as u32, S as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red_pixels(b: &[u8]) -> usize {
        b.chunks(4).filter(|p| p[0] == 220 && p[1] == 38).count()
    }

    #[test]
    fn badge_only_when_count_positive() {
        assert_eq!(red_pixels(&render(0)), 0);
        assert!(red_pixels(&render(3)) > 50);
        assert!(red_pixels(&render(42)) > 50);
        assert_eq!(render(5).len(), 32 * 32 * 4);
    }

    #[test]
    fn different_counts_render_differently() {
        assert_ne!(render(1), render(2));
        assert_ne!(render(9), render(10));
        assert_eq!(render(10), render(99), "10+ all show 9+");
    }
}
