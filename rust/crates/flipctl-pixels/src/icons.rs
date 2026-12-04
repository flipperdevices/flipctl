//! The icon set, parsed once from `icons.txt`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// A named icon: a resting frame plus optional animation frames.
#[derive(Debug)]
pub struct Icon {
    pub name: String,
    pub w: i32,
    pub h: i32,
    pub frame_ms: u32,
    /// `frames[0]` is the resting icon; the rest play in a loop. Each pixel is
    /// a gray level (0 ink .. 255 paper) or transparent.
    frames: Vec<Vec<Option<u8>>>,
}

impl Icon {
    pub fn animated(&self) -> bool {
        self.frames.len() > 1
    }

    /// The frame to show `ms` into an animation (resting if not animated).
    pub fn frame_at(&self, ms: f64) -> usize {
        let n = self.frames.len() - 1;
        if n == 0 || self.frame_ms == 0 {
            return 0;
        }
        1 + (ms.max(0.0) as u64 / self.frame_ms as u64 % n as u64) as usize
    }

    /// Calls `put(x, y, level)` for every opaque pixel of `frame`.
    pub fn draw(&self, frame: usize, mut put: impl FnMut(i32, i32, u8)) {
        let f = &self.frames[frame.min(self.frames.len() - 1)];
        for (i, p) in f.iter().enumerate() {
            if let Some(v) = p {
                put(i as i32 % self.w, i as i32 / self.w, *v);
            }
        }
    }
}

const DIM: u8 = 128;

fn level(c: char) -> Option<u8> {
    Some(match c {
        '#' => 0,
        '%' => 64,
        '+' => 128,
        '-' => 192,
        'o' => 255,
        _ => return None,
    })
}

#[derive(PartialEq)]
enum Mode {
    Frames,
    Build,
    Cycle,
}

fn parse(src: &str) -> BTreeMap<String, Icon> {
    let mut out = BTreeMap::new();
    let mut lines = src.lines();
    while let Some(line) = lines.next() {
        let mut head = line.split_whitespace();
        if head.next() != Some("icon") {
            continue;
        }
        let name = head.next().expect("icon name").to_string();
        let frame_ms: u32 = head.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let mode = match head.next() {
            Some("build") => Mode::Build,
            Some("cycle") => Mode::Cycle,
            _ => Mode::Frames,
        };
        let mut arts: Vec<Vec<&str>> = vec![vec![]];
        for l in lines.by_ref() {
            match l.trim() {
                "end" => break,
                "--" => arts.push(vec![]),
                row => arts.last_mut().unwrap().push(row),
            }
        }
        let h = arts[0].len() as i32;
        let w = arts[0].iter().map(|r| r.chars().count()).max().unwrap_or(0) as i32;
        let render = |art: &[&str], show: &dyn Fn(u32) -> Option<u8>| -> Vec<Option<u8>> {
            let mut px = vec![None; (w * h) as usize];
            for (y, row) in art.iter().enumerate() {
                for (x, c) in row.chars().enumerate() {
                    px[y * w as usize + x] = match c.to_digit(10) {
                        Some(d) if d > 0 => show(d),
                        _ => level(c),
                    };
                }
            }
            px
        };
        let layers = arts[0].iter().flat_map(|r| r.chars()).filter_map(|c| c.to_digit(10)).max().unwrap_or(0);
        let all = |_| Some(0u8);
        let frames = match mode {
            Mode::Frames => {
                let mut f: Vec<_> = arts.iter().map(|a| render(a, &all)).collect();
                if f.len() > 1 {
                    let first = f[0].clone();
                    f.insert(0, first);
                }
                f
            }
            Mode::Build => {
                let mut f = vec![render(&arts[0], &all)];
                for k in 1..=layers {
                    f.push(render(&arts[0], &|d| (d <= k).then_some(0)));
                }
                // Hold the finished icon a little.
                f.push(f[0].clone());
                f.push(f[0].clone());
                f
            }
            Mode::Cycle => {
                let mut f = vec![render(&arts[0], &all)];
                for k in 1..=layers {
                    f.push(render(&arts[0], &|d| Some(if d == k { 0 } else { DIM })));
                }
                f
            }
        };
        out.insert(name.clone(), Icon { name, w, h, frame_ms, frames });
    }
    out
}

fn set() -> &'static BTreeMap<String, Icon> {
    static SET: OnceLock<BTreeMap<String, Icon>> = OnceLock::new();
    SET.get_or_init(|| parse(include_str!("icons.txt")))
}

/// An icon by name.
pub fn icon(name: &str) -> Option<&'static Icon> {
    set().get(name)
}

/// Every icon name, for docs and validation.
pub fn icon_names() -> impl Iterator<Item = &'static str> {
    set().keys().map(|s| s.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_parse() {
        let wifi = icon("wifi").unwrap();
        assert_eq!((wifi.w, wifi.h), (14, 14));
        assert!(wifi.animated());
        assert_eq!(icon("dice").unwrap().frames.len(), 5);
        assert!(!icon("wifi-small").unwrap().animated());
        for i in set().values() {
            for f in &i.frames {
                assert_eq!(f.len(), (i.w * i.h) as usize, "{}", i.name);
            }
        }
    }

    #[test]
    fn fonts_measure() {
        let f = crate::face("operator").unwrap();
        assert!(f.width("Wi-Fi") > f.width("ii"));
        assert_eq!(f.width(""), 0);
        let cut = f.fit("A rather long label", 40);
        assert!(cut.ends_with('…') && f.width(&cut) <= 40);
        assert!(crate::bold("operator").is_some() && crate::bold("operator-8").is_some());
    }
}
