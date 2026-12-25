//! Renders the pictures described in the guide's Markdown files in docs/ui/ and its folders.
//! The pictures go to docs/ui/renders/.
//!
//! A picture is one hidden line:
//!
//!     <!-- render component StatusBar -->         the component alone, cut to its own size
//!     <!-- render component StatusBar size -->    with its width and height
//!     <!-- render component StatusBar icon -->    with its icon height; works with `size`
//!     <!-- render screen StatusBar -->            on the 256x144 panel; takes several names
//!     <!-- render glyphs Busy9px -->              the glyph set of Typography in the font
//!
//! What it shows is NAMEExample at the end of the component's file.
//!
//! docs/ui/ui_index.md is written whole: every component by its folder in ui/components/, with the "Description:" block of
//! its top comment and its example, then the icons in ui/assets/icons/ by category. An
//! icon is a PNG of its own, an animation (NAME_14px_anim.png, frames top to bottom) a
//! GIF, all enlarged alike so that a page shows them at one scale.

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint_interpreter::{Compiler, ComponentHandle, ComponentInstance, DiagnosticLevel, Value};
use std::{collections::HashMap, fs, path::Path, path::PathBuf, process::Command, rc::Rc, time::Duration};

const W: usize = 256;
const H: usize = 144;
/// Pictures are enlarged by whole pixels, so they stay sharp.
const SCALE: usize = 4;
/// Colours closer than this in every channel are saved as one.
const SHADE: u8 = 40;
/// How long a frame of an animated icon is shown, in hundredths of a second.
const FRAME_TIME: u16 = 10;
/// White around the largest icon, in icon pixels. The others get a square of the same size.
const ICON_MARGIN: usize = 3;
const INDEX: &str = "docs/ui/ui_index.md";
const ICON_PICTURES: &str = "docs/ui/renders/icons";
const ICONS: &str = "ui/assets/icons";

type Res<T> = Result<T, String>;

#[derive(Clone, Copy)]
enum Kind {
    Screen,
    Component,
}

struct Picture {
    w: usize,
    h: usize,
    pixels: Vec<slint::Rgb8Pixel>,
    /// The icon's y and height, when asked for.
    icon: Option<(f64, f64)>,
}

struct Panel(Rc<MinimalSoftwareWindow>);

impl Platform for Panel {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

fn main() {
    if std::env::args().any(|a| a == "--watch") {
        watch();
    }
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Panel(window.clone()))).unwrap();

    let mut failed = false;
    if let Err(e) = index(&window) {
        eprintln!("{INDEX}: {e}");
        failed = true;
    }
    for page in pages() {
        if let Err(e) = update(&page, &window) {
            eprintln!("{}: {e}", page.display());
            failed = true;
        }
    }
    if !failed {
        unused_renders();
    }
    std::process::exit(failed as i32);
}

/// Runs the renderer again whenever a page or a component is saved.
fn watch() -> ! {
    let exe = std::env::current_exe().unwrap();
    let mut seen = None;
    println!("Watching. Ctrl+C to stop.");
    loop {
        let now = stamps();
        if seen.as_ref() != Some(&now) {
            let _ = Command::new(&exe).status();
            seen = Some(stamps());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn stamps() -> Vec<(PathBuf, Option<std::time::SystemTime>)> {
    let all = pages().into_iter().chain(component_files().into_iter().map(|(_, f)| f)).chain(files("ui/tools/render", "slint"));
    let all = all.chain(icon_folders().iter().flat_map(|d| files(d, "png")).collect::<Vec<_>>()).chain(files("ui/assets/images", "png"));
    all.map(|p| (p.clone(), fs::metadata(p).and_then(|m| m.modified()).ok())).collect()
}

/// Deletes a picture in docs/ui/renders/ that no page shows any more, such as the render of a
/// component that was deleted. The icons' own folder is kept in step by index().
fn unused_renders() {
    let shown: String = pages().iter().filter_map(|p| fs::read_to_string(p).ok()).collect();
    for old in files("docs/ui/renders", "png") {
        let name = old.file_name().unwrap().to_string_lossy().to_string();
        if !shown.contains(&format!("renders/{name}")) && writable(&old).is_ok() && fs::remove_file(&old).is_ok() {
            println!("deleted {}", old.display());
        }
    }
}

/// The guide's pages: docs/ui/*.md and docs/ui/FOLDER/*.md. The rest of docs/ is flipctl's own
fn pages() -> Vec<PathBuf> {
    let mut out = files("docs/ui", "md");
    for entry in fs::read_dir("docs/ui").into_iter().flatten().flatten() {
        out.extend(files(&entry.path().to_string_lossy(), "md"));
    }
    out.sort();
    out
}

fn files(dir: &str, ext: &str) -> Vec<PathBuf> {
    let mut out: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    out.sort();
    out
}

/// Writes the list of components and icons.
/// The components a file exports, without its example and demo.
fn names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("export component "))
        .map(|rest| rest.split([' ', '{']).next().unwrap().to_string())
        .filter(|n| !n.ends_with("Example") && !n.ends_with("Demo"))
        .collect()
}

fn index(window: &Rc<MinimalSoftwareWindow>) -> Res<()> {
    let mut out = String::from("<!-- Generated by render.sh. Do not edit. -->\n\n# UI index\n\n");
    let mut components = vec![];
    for (category, file) in component_files() {
        let text = fs::read_to_string(&file).map_err(|e| e.to_string())?;
        components.push((category, file, text));
    }
    components.sort();
    // At the top, every component by category, each a link to its section below
    let mut last = String::new();
    for (category, _, text) in &components {
        if *category != last {
            out += &format!("- {category}\n");
            last = category.clone();
        }
        for name in names(text) {
            out += &format!("  - [{name}](#{})\n", name.to_lowercase());
        }
    }
    out += "\n***\n\n## Components\n";
    let mut last = String::new();
    for (category, file, text) in components {
        if category != last {
            out += &format!("\n### {category}\n");
            last = category;
        }
        let description = block(&text, "Description").split_whitespace().collect::<Vec<_>>().join(" ");
        if description.is_empty() {
            return Err(format!("{}: no \"// Description:\"", file.display()));
        }
        for name in &names(&text) {
            let name = name.as_str();
            let picture = render(Kind::Component, &[name], false, window)?;
            let image = format!("renders/{}.png", snake(name));
            save(&format!("docs/ui/{image}"), &enlarge(&picture))?;
            println!("docs/ui/{image}");
            let file = file.display();
            out += &format!("\n#### {name}\n\n{description}\n\n![{name}]({image})\n\nSource: [{file}](../../{file})\n");
        }
    }

    out += "\n***\n\n## Icons\n\nA name links to the icon's file, the one to use in the UI. The preview is enlarged.\n";
    let mut made = vec![];
    let mut side = 0;
    for folder in icon_folders() {
        for file in files(&folder, "png") {
            let (_, w, h) = read_icon(&folder, &file.file_stem().unwrap().to_string_lossy())?;
            side = side.max(w).max(h);
        }
    }
    for folder in icon_folders() {
        let mut names: Vec<_> =
            files(&folder, "png").iter().map(|f| f.file_stem().unwrap().to_string_lossy().into_owned()).collect();
        if names.is_empty() {
            continue;
        }
        names.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
        let category = folder.rsplit('/').next().unwrap();
        out += &format!("\n### {}{}\n", category[..1].to_uppercase(), &category[1..]);
        out += "\n| Preview | Name |\n| --- | --- |\n";
        for name in names {
            let image = icon(&folder, &name, side + 2 * ICON_MARGIN)?;
            out += &format!("| ![]({image}) | [{name}](../../{folder}/{name}.png) |\n");
            made.push(Path::new("docs/ui").join(image));
        }
    }
    // Pictures of icons that are gone or renamed.
    for old in files(ICON_PICTURES, "png").into_iter().chain(files(ICON_PICTURES, "gif")) {
        if !made.contains(&old) {
            writable(&old)?;
            fs::remove_file(old).map_err(|e| e.to_string())?;
        }
    }
    println!("{ICON_PICTURES}: {} icons", made.len());

    if fs::read_to_string(INDEX).ok().as_ref() != Some(&out) {
        writable(INDEX)?;
        fs::write(INDEX, out).map_err(|e| e.to_string())?;
    }
    println!("{INDEX}");
    Ok(())
}

/// An icon's pixels, its width and the height of one frame.
fn read_icon(folder: &str, name: &str) -> Res<(slint::SharedPixelBuffer<slint::Rgba8Pixel>, usize, usize)> {
    let file = format!("{folder}/{name}.png");
    let image = slint::Image::load_from_path(Path::new(&file)).ok().and_then(|i| i.to_rgba8());
    let image = image.ok_or(format!("{file}: cannot read"))?;
    let (w, total) = (image.width() as usize, image.height() as usize);
    let h = if name.ends_with("_anim") { size_in(name).unwrap_or(0) } else { total };
    if h == 0 || total % h != 0 {
        return Err(format!("{file}: not whole frames"));
    }
    Ok((image, w, h))
}

/// Draws an icon enlarged in the middle of a white square, `side` icon pixels wide.
/// Returns its path from docs/ui/.
fn icon(folder: &str, name: &str, side: usize) -> Res<String> {
    let (image, w, h) = read_icon(folder, name)?;
    let animated = name.ends_with("_anim");

    let over_white = |c: u8, a: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
    let frames: Vec<Picture> = image
        .as_slice()
        .chunks(w * h)
        .map(|frame| {
            let pixel = |p: &slint::Rgba8Pixel| {
                slint::Rgb8Pixel::new(over_white(p.r, p.a), over_white(p.g, p.a), over_white(p.b, p.a))
            };
            let (left, top) = ((side - w) / 2, (side - h) / 2);
            let mut pixels = vec![slint::Rgb8Pixel::new(255, 255, 255); side * side];
            for (i, p) in frame.iter().enumerate() {
                pixels[(i / w + top) * side + i % w + left] = pixel(p);
            }
            enlarge(&Picture { w: side, h: side, pixels, icon: None })
        })
        .collect();

    writable(ICON_PICTURES)?;
    fs::create_dir_all(ICON_PICTURES).map_err(|e| e.to_string())?;
    // "_preview", so that it is not taken for the icon itself
    let path = format!("{ICON_PICTURES}/{name}_preview.{}", if animated { "gif" } else { "png" });
    if animated {
        save_gif(&path, &frames)?;
    } else {
        save(&path, &frames[0])?;
    }
    Ok(path.trim_start_matches("docs/ui/").into())
}

fn save_gif(path: &str, frames: &[Picture]) -> Res<()> {
    let mut palette: Vec<_> = frames.iter().flat_map(|f| &f.pixels).map(|p| [p.r, p.g, p.b]).collect();
    palette.sort();
    palette.dedup();
    if palette.len() > 256 {
        return Err(format!("{path}: more than 256 colours"));
    }

    let (width, height) = (frames[0].w as u16, frames[0].h as u16);
    writable(path)?;
    let file = fs::File::create(path).map_err(|e| e.to_string())?;
    let mut encoder = gif::Encoder::new(file, width, height, &palette.concat()).map_err(|e| e.to_string())?;
    encoder.set_repeat(gif::Repeat::Infinite).map_err(|e| e.to_string())?;
    for frame in frames {
        let index = |p: &slint::Rgb8Pixel| palette.binary_search(&[p.r, p.g, p.b]).unwrap() as u8;
        let buffer = frame.pixels.iter().map(index).collect();
        let frame = gif::Frame { width, height, delay: FRAME_TIME, buffer, ..Default::default() };
        encoder.write_frame(&frame).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 14 in settings_14px_anim
fn size_in(name: &str) -> Option<usize> {
    name.split('_').find_map(|part| part.strip_suffix("px")?.parse().ok())
}

fn icon_folders() -> Vec<String> {
    let mut out: Vec<_> = fs::read_dir(ICONS)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| format!("{ICONS}/{}", e.file_name().to_string_lossy()))
        .collect();
    out.sort();
    out
}

/// By name, then by size: wifi_14px, wifi_17px, wifi_signal_0_7px, wifi_signal_25_7px.
fn sort_key(name: &str) -> (Vec<(u32, &str)>, usize, bool) {
    let animated = name.ends_with("_anim");
    let name = name.strip_suffix("_anim").unwrap_or(name);
    let base = name.rsplit_once('_').map_or(name, |(base, _)| base);
    let parts = base.split('_').map(|part| (part.parse().unwrap_or(0), part)).collect();
    (parts, size_in(name).unwrap_or(0), animated)
}

/// The indented lines under "// TITLE:" in a component's top comment.
fn block(text: &str, title: &str) -> String {
    let title = format!("// {title}:");
    text.lines()
        .skip_while(|l| l.trim() != title)
        .skip(1)
        .map_while(|l| l.strip_prefix("//").filter(|l| !l.trim().is_empty()))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// Renders a page's pictures and puts each one under its line.
fn update(page: &Path, window: &Rc<MinimalSoftwareWindow>) -> Res<()> {
    let text = fs::read_to_string(page).map_err(|e| e.to_string())?;
    let mut out: Vec<String> = vec![];
    let mut lines = text.lines().peekable();
    // From the page's folder to docs/ui/
    let up = match page.components().count() {
        2 => "ui/".to_string(),
        n => "../".repeat(n - 3),
    };

    let mut code = false;
    while let Some(line) = lines.next() {
        out.push(line.into());
        if line.trim_start().starts_with("```") {
            code = !code; // a render line inside a code block is an example of one, not a picture
        }
        if code {
            continue;
        }
        // Indented inside a list item, the picture takes the same indent
        let indent = &line[..line.len() - line.trim_start().len()];
        let Some(rest) = line.trim_start().strip_prefix("<!-- render ") else { continue };
        if let Some(font) = rest.strip_prefix("glyphs ") {
            let font = font.trim().strip_suffix("-->").ok_or(format!("no closing --> in: {line}"))?.trim();
            let picture = glyphs(font, window).map_err(|e| format!("{line}\n{e}"))?;
            let image = format!("renders/glyphs_{}.png", font.to_lowercase().replace(' ', "_"));
            save(&format!("docs/ui/{image}"), &enlarge(&picture))?;
            println!("docs/ui/{image}");
            lines.next_if(|l| l.trim_start().starts_with("![") && l.contains("renders/"));
            out.push(format!("{indent}![{font}]({up}{image})"));
            continue;
        }
        let (kind, rest) = match rest.trim().split_once(' ') {
            Some(("screen", rest)) => (Kind::Screen, rest),
            Some(("component", rest)) => (Kind::Component, rest),
            _ => return Err(format!("expected \"render screen\" or \"render component\" in: {line}")),
        };
        let rest = rest.trim().strip_suffix("-->").ok_or(format!("no closing --> in: {line}"))?;
        let (flags, names): (Vec<_>, Vec<_>) = rest.split_whitespace().partition(|w| ["size", "icon"].contains(w));
        let (size, icon) = (flags.contains(&"size"), flags.contains(&"icon"));
        if names.is_empty() || matches!(kind, Kind::Component) && names.len() > 1 {
            return Err(format!("wrong number of components in: {line}"));
        }

        if icon && matches!(kind, Kind::Screen) {
            return Err(format!("icon works with \"render component\" only: {line}"));
        }

        let picture = render(kind, &names, icon, window).map_err(|e| format!("{line}\n{e}"))?;
        let mut big = enlarge(&picture);
        if size || icon {
            big = dimensions(&picture, &big, size, window).map_err(|e| format!("dimensions.slint:\n{e}"))?;
        }
        let mut image = names.iter().map(|n| snake(n)).collect::<Vec<_>>().join("_");
        if matches!(kind, Kind::Screen) {
            image += "_screen";
        }
        if size {
            image += "_size";
        }
        if icon {
            image += "_icon";
        }
        let image = format!("renders/{image}.png");
        save(&format!("docs/ui/{image}"), &big)?;
        println!("docs/ui/{image}");

        lines.next_if(|l| l.starts_with("![") && l.contains("renders/"));
        out.push(format!("![{}]({up}{image})", names.join(", ")));
    }

    let new = out.join("\n") + "\n";
    if new != text {
        writable(page)?;
        fs::write(page, new).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The glyph set every font of Text has, a line each: the code block after `<!-- glyph set -->` in Typography.
fn glyph_set() -> Res<Vec<String>> {
    let page = "docs/ui/design_guide/typography.md";
    let text = fs::read_to_string(page).map_err(|e| e.to_string())?;
    let rest = text.split_once("<!-- glyph set -->").ok_or(format!("no <!-- glyph set --> in {page}"))?.1;
    let mut lines = rest.lines().map(str::trim).skip_while(|l| l.is_empty());
    if lines.next() != Some("```") {
        return Err(format!("no code block after <!-- glyph set --> in {page}"));
    }
    Ok(lines.take_while(|l| *l != "```").map(String::from).collect())
}

/// The glyph set, drawn by our Text in the font. Fails if the font lacks one.
fn glyphs(font: &str, window: &Rc<MinimalSoftwareWindow>) -> Res<Picture> {
    // Which Text variant draws the font: heading, bold
    let (heading, bold) = match font {
        "Born2bSportyV2" => (true, true),
        "Busy9px" => (true, false),
        "helvb08" => (false, true),
        "HaxrCorp4090" => (false, false),
        _ => return Err(format!("{font} is not a font of Text")),
    };
    let folder = format!("third_party/flipctl-fonts/{font}-FlipCTL");
    let file = files(&folder, "ttf").into_iter().next().ok_or(format!("no .ttf in {folder}"))?;
    let data = fs::read(&file).map_err(|e| e.to_string())?;
    let face = ttf_parser::Face::parse(&data, 0).map_err(|e| e.to_string())?;
    let set = glyph_set()?;
    let missing: String = set.concat().chars().filter(|&c| c != ' ' && face.glyph_index(c).is_none()).collect();
    if !missing.is_empty() {
        return Err(format!("{font} has no {missing}"));
    }
    let mut rows = String::new();
    for line in &set {
        let text = line.replace('\\', "\\\\").replace('"', "\\\"");
        rows += &format!("Text {{ heading: {heading}; bold: {bold}; text: \"{text}\"; }}\n");
    }
    let source = format!(
        "import {{ Text }} from \"ui/components/core/text.slint\";\n\
         export component Picture inherits Window {{\nbackground: #ffffff;\n\
         out property <length> w: box.preferred-width;\n\
         out property <length> h: box.preferred-height;\n\
         box := VerticalLayout {{ spacing: 2px;\n{rows}}}\n}}\n"
    );
    let view = compile(source, "picture.slint", "Picture")?;
    draw(&view, window)
}

fn render(kind: Kind, names: &[&str], icon: bool, window: &Rc<MinimalSoftwareWindow>) -> Res<Picture> {
    let mut import = String::new();
    let mut content = String::new();
    for name in names {
        let file = find(name)?;
        import += &format!("import {{ {name}Example }} from \"{}\";\n", file.display());
        content += &format!("item_{name} := {name}Example {{ }}\n");
    }
    if matches!(kind, Kind::Screen) {
        content = format!("Rectangle {{ width: {W}px; height: {H}px;\n{content}}}");
    }
    let mut values = String::new();
    if icon {
        for value in ["icon-y", "icon-height"] {
            values += &format!("out property <length> {value}: item_{}.{value};\n", names[0]);
        }
    }
    // The layout takes the content's own size, which is the picture's.
    let source = format!(
        "{import}export component Picture inherits Window {{\nbackground: #ffffff;\n{values}\
         out property <length> w: box.preferred-width;\n\
         out property <length> h: box.preferred-height;\n\
         box := HorizontalLayout {{\n{content}\n}}\n}}\n"
    );
    let view = compile(source, "picture.slint", "Picture")?;
    let mut picture = draw(&view, window)?;
    if matches!(kind, Kind::Component) && (picture.w, picture.h) == (W, H) {
        picture = crop(&picture); // a component that places itself on the screen: only what it draws
    }
    if icon {
        let number = |name: &str| match view.get_property(name) {
            Ok(Value::Number(n)) => Ok(n),
            _ => Err(format!("no {name}")),
        };
        picture.icon = Some((number("icon-y")?, number("icon-height")?));
    }
    Ok(picture)
}

/// The enlarged picture with its real sizes marked around it.
fn dimensions(real: &Picture, big: &Picture, size: bool, window: &Rc<MinimalSoftwareWindow>) -> Res<Picture> {
    let file = "ui/tools/render/dimensions.slint";
    let source = fs::read_to_string(file).map_err(|e| e.to_string())?;
    let view = compile(source, file, "Dimensions")?;
    let mut buffer = slint::SharedPixelBuffer::new(big.w as u32, big.h as u32);
    buffer.make_mut_slice().copy_from_slice(&big.pixels);

    let set = |name: &str, value: Value| view.set_property(name, value).map_err(|e| format!("{name}: {e}"));
    set("picture", Value::Image(slint::Image::from_rgb8(buffer)))?;
    set("picture-w", Value::Number(big.w as f64))?;
    set("picture-h", Value::Number(big.h as f64))?;
    set("real-w", Value::Number(real.w as f64))?;
    set("real-h", Value::Number(real.h as f64))?;
    set("size", Value::Bool(size))?;
    if let Some((y, h)) = real.icon {
        set("icon-y", Value::Number(y))?;
        set("icon-h", Value::Number(h))?;
    }
    draw(&view, window)
}

fn compile(source: String, path: &str, name: &str) -> Res<ComponentInstance> {
    let path = std::env::current_dir().unwrap().join(path);
    let built = spin_on::spin_on(Compiler::default().build_from_source(source, path));
    let errors: Vec<_> = built
        .diagnostics()
        .filter(|d| d.level() == DiagnosticLevel::Error)
        .map(|d| d.to_string())
        .collect();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    built.component(name).ok_or("nothing to render")?.create().map_err(|e| e.to_string())
}

/// Draws a view at the size it gives in its `w` and `h`.
/// The picture cut to what is drawn on it: the rows and columns that are not all white.
fn crop(p: &Picture) -> Picture {
    let white = slint::Rgb8Pixel { r: 255, g: 255, b: 255 };
    let ink = |x: usize, y: usize| p.pixels[y * p.w + x] != white;
    let rows: Vec<usize> = (0..p.h).filter(|&y| (0..p.w).any(|x| ink(x, y))).collect();
    let cols: Vec<usize> = (0..p.w).filter(|&x| (0..p.h).any(|y| ink(x, y))).collect();
    let (Some(&top), Some(&bottom), Some(&left), Some(&right)) = (rows.first(), rows.last(), cols.first(), cols.last()) else {
        return Picture { w: p.w, h: p.h, pixels: p.pixels.clone(), icon: p.icon };
    };
    let (w, h) = (right - left + 1, bottom - top + 1);
    let pixels = (top..=bottom).flat_map(|y| (left..=right).map(move |x| (x, y))).map(|(x, y)| p.pixels[y * p.w + x]).collect();
    Picture { w, h, pixels, icon: p.icon }
}

fn draw(view: &ComponentInstance, window: &Rc<MinimalSoftwareWindow>) -> Res<Picture> {
    let side = |name: &str| match view.get_property(name) {
        Ok(Value::Number(n)) if n >= 1.0 => Ok(n.ceil() as usize),
        _ => Err("the component has no size of its own".to_string()),
    };
    let (w, h) = (side("w")?, side("h")?);

    view.show().map_err(|e| e.to_string())?;
    window.set_size(slint::PhysicalSize::new(w as u32, h as u32));
    window.request_redraw();
    let mut pixels = vec![slint::Rgb8Pixel::default(); w * h];
    window.draw_if_needed(|r| {
        r.render(&mut pixels, w);
    });
    view.hide().map_err(|e| e.to_string())?;
    Ok(Picture { w, h, pixels, icon: None })
}

/// Every component's file, with its category: the folder it is in, "buttons" as "Buttons".
fn component_files() -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    for entry in fs::read_dir("ui/components").into_iter().flatten().flatten() {
        let folder = entry.file_name().to_string_lossy().replace('_', " ");
        let category = folder[..1].to_uppercase() + &folder[1..];
        for file in files(&entry.path().to_string_lossy(), "slint") {
            out.push((category.clone(), file));
        }
    }
    out.sort();
    out
}

/// The component's file in ui/components/, which must hold its example too.
fn find(name: &str) -> Res<PathBuf> {
    let export = format!("export component {name} ");
    for (_, file) in component_files() {
        let text = fs::read_to_string(&file).map_err(|e| e.to_string())?;
        if !text.lines().any(|l| l.starts_with(&export)) {
            continue;
        }
        if !text.contains(&format!("export component {name}Example ")) {
            return Err(format!("{}: no \"export component {name}Example\"", file.display()));
        }
        return Ok(file);
    }
    Err(format!("no {name} in ui/components/"))
}

/// StatusBar to status_bar
fn snake(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

fn enlarge(p: &Picture) -> Picture {
    let (w, h) = (p.w * SCALE, p.h * SCALE);
    let pixels = (0..w * h).map(|i| p.pixels[i / w / SCALE * p.w + i % w / SCALE]).collect();
    Picture { w, h, pixels, icon: None }
}

/// Refuses to write anywhere but docs/ui/ and ui/: the rest of the repository is flipctl's own.
fn writable(path: impl AsRef<Path>) -> Res<()> {
    let path = path.as_ref();
    let inside = |root: &str| path.starts_with(root) && path != Path::new(root);
    let climbs = path.components().any(|c| !matches!(c, std::path::Component::Normal(_)));
    if climbs || !(inside("docs/ui") || inside("ui")) {
        return Err(format!("{}: writes only to docs/ui/ and ui/", path.display()));
    }
    Ok(())
}

fn save(path: &str, picture: &Picture) -> Res<()> {
    // Keep the most used colours; a smoothing shade close to one of them becomes it.
    // Greys are the components' own, so they stay exact.
    let mut counts = HashMap::new();
    for p in &picture.pixels {
        *counts.entry((p.r, p.g, p.b)).or_insert(0) += 1;
    }
    let mut colours: Vec<_> = counts.into_iter().collect();
    colours.sort_by_key(|&(c, n)| (std::cmp::Reverse(n), c));
    let mut palette: Vec<(u8, u8, u8)> = vec![];
    let mut index = HashMap::new();
    for (c, _) in colours {
        let grey = c.0 == c.1 && c.1 == c.2;
        let far = |p: &(u8, u8, u8)| p.0.abs_diff(c.0).max(p.1.abs_diff(c.1)).max(p.2.abs_diff(c.2));
        let near = (0..palette.len()).min_by_key(|&i| far(&palette[i])).filter(|&i| !grey && far(&palette[i]) < SHADE);
        let i = near.unwrap_or_else(|| {
            palette.push(c);
            palette.len() - 1
        });
        index.insert(c, u8::try_from(i).map_err(|_| format!("{path}: more than 256 colours"))?);
    }
    let data: Vec<u8> = picture.pixels.iter().map(|p| index[&(p.r, p.g, p.b)]).collect();
    writable("docs/ui/renders")?;
    fs::create_dir_all("docs/ui/renders").map_err(|e| e.to_string())?;
    writable(path)?;
    let file = fs::File::create(path).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(file, picture.w as u32, picture.h as u32);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_palette(palette.iter().flat_map(|p| [p.0, p.1, p.2]).collect::<Vec<u8>>());
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&data).map_err(|e| e.to_string())
}
