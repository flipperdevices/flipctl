//! Proportional bitmap fonts.

/// One rasterized character.
#[derive(Debug)]
pub struct Glyph {
    pub ch: char,
    /// Pen advance, including spacing.
    pub advance: u8,
    /// Bitmap offset from the pen position (x) and the baseline (y, up is negative).
    pub x: i8,
    pub y: i8,
    pub w: u8,
    /// One bitmask per row, most significant bit leftmost.
    pub rows: &'static [u32],
}

/// A bitmap typeface at one size.
#[derive(Debug)]
pub struct Face {
    /// Baseline distance from the top of a line.
    pub ascent: i32,
    /// Line height.
    pub line: i32,
    /// Sorted by `ch`.
    pub glyphs: &'static [Glyph],
}

impl Face {
    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        self.glyphs.binary_search_by(|g| g.ch.cmp(&c)).ok().map(|i| &self.glyphs[i])
    }

    /// Unknown characters fall back to `?`.
    fn glyph_or_fallback(&self, c: char) -> Option<&Glyph> {
        self.glyph(c).or_else(|| self.glyph('?'))
    }

    /// Width of `s` in pixels, without the trailing spacing column.
    pub fn width(&self, s: &str) -> i32 {
        let w: i32 = s.chars().filter_map(|c| self.glyph_or_fallback(c)).map(|g| g.advance as i32).sum();
        (w - 1).max(0)
    }

    /// The longest prefix of `s` that fits in `max_w`, with `…` if cut.
    pub fn fit(&self, s: &str, max_w: i32) -> String {
        if self.width(s) <= max_w {
            return s.to_string();
        }
        let ell = self.width("…") + 1;
        let mut out = String::new();
        let mut w = 0;
        for c in s.chars() {
            let a = self.glyph_or_fallback(c).map(|g| g.advance as i32).unwrap_or(0);
            if w + a + ell > max_w + 1 {
                break;
            }
            w += a;
            out.push(c);
        }
        let trimmed = out.trim_end().to_string();
        trimmed + "…"
    }

    /// Calls `put(x, y)` for every ink pixel of `s` drawn with its line top at `(x, y)`.
    pub fn draw(&self, s: &str, x: i32, y: i32, mut put: impl FnMut(i32, i32)) {
        let base = y + self.ascent;
        let mut pen = x;
        for c in s.chars() {
            let Some(g) = self.glyph_or_fallback(c) else { continue };
            for (j, row) in g.rows.iter().enumerate() {
                for i in 0..g.w as i32 {
                    if row >> (g.w as i32 - 1 - i) & 1 == 1 {
                        put(pen + g.x as i32 + i, base + g.y as i32 + j as i32);
                    }
                }
            }
            pen += g.advance as i32;
        }
    }
}
