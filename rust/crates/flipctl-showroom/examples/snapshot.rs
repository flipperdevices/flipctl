//! Renders a screen (YAML/JSON) on every built-in profile.
//! usage: cargo run -p flipctl-showroom --example snapshot -- SCREEN.yaml OUT_DIR [FOCUS_STEPS]

use flipctl_contract::{from_yaml, profiles, Key, Screen};
use flipctl_layout::{layout, navigate, UiState};
use flipctl_painter_lcd as lcd;
use flipctl_painter_tui as tui;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let screen: Screen = from_yaml(&std::fs::read_to_string(&args[1]).unwrap()).unwrap();
    let out = std::path::PathBuf::from(&args[2]);
    let steps: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
    std::fs::create_dir_all(&out).unwrap();
    for p in profiles::all() {
        let mut ui = UiState::default();
        let mut frame = layout(&screen, &p, &mut ui);
        for _ in 0..steps {
            navigate(&frame, &mut ui, Key::Down);
            frame = layout(&screen, &p, &mut ui);
        }
        match p.screen.unit {
            flipctl_contract::profile::Unit::Cell => {
                let buf = tui::paint(&frame);
                std::fs::write(out.join(format!("{}.txt", p.id)), tui::to_text(&buf)).unwrap();
            }
            _ => {
                let img = lcd::paint(&frame, &p);
                let rgba = lcd::to_rgba(&img);
                let scale = if p.id == "web" { 1 } else { 3 };
                let (w, h) = (img.width * scale, img.height * scale);
                let mut big = vec![0u8; (w * h * 4) as usize];
                for y in 0..h {
                    for x in 0..w {
                        let s = (((y / scale) * img.width + x / scale) * 4) as usize;
                        let d = ((y * w + x) * 4) as usize;
                        big[d..d + 4].copy_from_slice(&rgba[s..s + 4]);
                    }
                }
                let f = std::fs::File::create(out.join(format!("{}.png", p.id))).unwrap();
                let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header().unwrap().write_image_data(&big).unwrap();
            }
        }
        std::fs::write(out.join(format!("{}.frame.json", p.id)), serde_json::to_string_pretty(&frame).unwrap()).unwrap();
    }
}
