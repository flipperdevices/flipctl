//! Pixel-exact drawing: everything lands on whole pixels, corners are
//! hand-shaped, and nothing is antialiased.

use flipctl_pixels::Face;

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
    /// Drawing is limited to this rectangle when set.
    pub clip: Option<(i32, i32, i32, i32)>,
}

/// Per-row inset of a rounded corner, from the outermost row in.
fn insets(r: i32) -> &'static [i32] {
    match r {
        0 => &[],
        1 | 2 => &[1],
        3 => &[2, 1],
        _ => &[3, 1, 1],
    }
}

impl Canvas {
    pub fn new(w: i32, h: i32, bg: u8) -> Self {
        Self { w, h, px: vec![bg; (w.max(0) * h.max(0)) as usize], clip: None }
    }

    pub fn set(&mut self, x: i32, y: i32, v: u8) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        if let Some((cx, cy, cw, ch)) = self.clip {
            if x < cx || y < cy || x >= cx + cw || y >= cy + ch {
                return;
            }
        }
        self.px[(y * self.w + x) as usize] = v;
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, v: u8) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.set(xx, yy, v);
            }
        }
    }

    pub fn hline(&mut self, x: i32, y: i32, w: i32, v: u8) {
        self.fill(x, y, w, 1, v);
    }

    pub fn vline(&mut self, x: i32, y: i32, h: i32, v: u8) {
        self.fill(x, y, 1, h, v);
    }

    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, v: u8) {
        let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
        let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
        let (mut x, mut y, mut err) = (x0, y0, dx + dy);
        loop {
            self.set(x, y, v);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Inset of row `j` (0 = top) of a box `h` tall with corner radius `r`.
    fn row_inset(h: i32, r: i32, j: i32) -> i32 {
        let ins = insets(r);
        let k = j.min(h - 1 - j);
        ins.get(k as usize).copied().unwrap_or(0)
    }

    pub fn round_fill(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, v: u8) {
        if w <= 0 || h <= 0 {
            return;
        }
        let r = r.min(w / 2).min(h / 2);
        for j in 0..h {
            let i = Self::row_inset(h, r, j);
            self.hline(x + i, y + j, w - 2 * i, v);
        }
    }

    pub fn round_frame(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, v: u8) {
        if w <= 0 || h <= 0 {
            return;
        }
        let r = r.min(w / 2).min(h / 2);
        for j in 0..h {
            let i = Self::row_inset(h, r, j);
            if j == 0 || j == h - 1 {
                self.hline(x + i, y + j, w - 2 * i, v);
                continue;
            }
            // Join to the neighbouring row so the curve has no gaps.
            let toward_edge = if j < h / 2 { j - 1 } else { j + 1 };
            let n = Self::row_inset(h, r, toward_edge);
            let span = (n - i).max(1);
            self.hline(x + i, y + j, span, v);
            self.hline(x + w - i - span, y + j, span, v);
        }
    }

    pub fn text(&mut self, f: &Face, s: &str, x: i32, y: i32, v: u8) {
        f.draw(s, x, y, |px, py| self.set(px, py, v));
    }
}
