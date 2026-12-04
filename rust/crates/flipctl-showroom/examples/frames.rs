//! Drives the showroom natively and saves the Flipper One screen as PNGs,
//! for checking the look and motion without a browser.
//! usage: cargo run -p flipctl-showroom --example frames -- OUT_DIR "script"
//! The script is comma-separated: `down`, `ok`, `sk:run`, `act:{json}`,
//! `gen:ID` (register a generated app as a remote client), `w:MS` (advance time), `snap` (save a frame), `film:MS` (save every 16 ms).

use flipctl_showroom::Showroom;

fn save(path: &std::path::Path, rgba: &[u8], w: u32, h: u32, scale: u32) {
    let (bw, bh) = (w * scale, h * scale);
    let mut big = vec![0u8; (bw * bh * 4) as usize];
    for y in 0..bh {
        for x in 0..bw {
            let s = (((y / scale) * w + x / scale) * 4) as usize;
            let d = ((y * bw + x) * 4) as usize;
            big[d..d + 4].copy_from_slice(&rgba[s..s + 4]);
        }
    }
    let f = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), bw, bh);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&big).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = std::path::PathBuf::from(&args[1]);
    let viewer = args.get(3).map(|s| s.as_str()).unwrap_or("flipper-one");
    std::fs::create_dir_all(&out).unwrap();
    let mut room = Showroom::new();
    let (w, h) = (room.width(viewer), room.height(viewer));
    let mut now = 1000.0;
    let mut n = 0;
    room.tick(now);
    for step in args[2].split(',') {
        let mut snap = |room: &mut Showroom, now: f64| {
            room.tick(now);
            let px = room.lcd(viewer);
            save(&out.join(format!("{n:03}.png")), &px, w, h, 3);
            n += 1;
        };
        match step.split_once(':') {
            Some(("w", ms)) => {
                let end = now + ms.parse::<f64>().unwrap();
                while now < end {
                    now += 16.0;
                    room.tick(now);
                    room.lcd(viewer);
                }
            }
            Some(("film", ms)) => {
                let end = now + ms.parse::<f64>().unwrap();
                while now < end {
                    now += 16.0;
                    snap(&mut room, now);
                }
            }
            Some(("sk", role)) => room.softkey(viewer, role),
            Some(("act", json)) => room.act(json).unwrap(),
            Some(("gen", id)) => {
                let yaml = room.generated(id).expect("generated app");
                room.register(&yaml, "ephemeral", None).unwrap();
            }
            _ if step == "snap" => snap(&mut room, now),
            _ => room.key(viewer, step),
        }
    }
}
