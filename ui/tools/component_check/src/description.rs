//! Checks that every file in ui/components/CATEGORY/ has all the blocks of a description,
//! in order and not empty, and that no component lies outside a category folder. The format is in docs/ui/design_guide/components.md.

use std::fs;

const BLOCKS: [&str; 11] = [
    "Description", "Anatomy", "Properties", "Variants", "States", "Size", "Position", "Behaviour", "Use for", "Do", "Don't",
];

/// Prints what it finds, and whether everything passed.
pub fn run() -> bool {
    let mut files = vec![];
    let mut failed = 0;
    for entry in fs::read_dir("ui/components").expect("ui/components/").map(|e| e.unwrap().path()) {
        if entry.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
            continue; // a hidden file, such as the .DS_Store of macOS
        }
        if entry.is_dir() {
            files.extend(fs::read_dir(&entry).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "slint")));
        } else {
            println!("FAIL  {}: not in a category folder, move it to ui/components/CATEGORY/", entry.display());
            failed += 1;
        }
    }
    files.sort();

    for file in &files {
        let text = fs::read_to_string(file).unwrap();
        let errors: Vec<String> = [check_blocks(&text), check_values(&text), check_properties(&text)].concat();
        if errors.is_empty() {
            println!("OK    {}", file.display());
        } else {
            println!("FAIL  {}", file.display());
            for e in &errors {
                println!("      {e}");
            }
            failed += 1;
        }
    }
    println!("\n{} components, {failed} failed", files.len());
    failed == 0
}

/// A value after a key starts with a capital letter: "fill      Solid color, white by default."
/// A key is a short lower case name, the value follows it after two spaces or more.
fn check_values(text: &str) -> Vec<String> {
    let mut errors = vec![];
    for (n, line) in text.lines().take_while(|l| l.starts_with("//")).enumerate() {
        let body = &line[2..];
        let indent = body.len() - body.trim_start().len();
        let Some((key, value)) = body.trim_start().split_once("  ") else { continue };
        let (key, value) = (key, value.trim_start());
        let is_key = indent >= 3 && key.len() <= 12 && key.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit());
        if is_key && value.starts_with(|c: char| c.is_lowercase()) {
            errors.push(format!("line {}: the value after \"{key}\" starts with a small letter, write \"{}\"", n + 1,
                value.chars().next().unwrap().to_uppercase()));
        }
    }
    errors
}

/// Every property the component takes says what it does, in a comment at the end of its line:
/// "in property <bool> pressed; // Black, while the key is held." The example and the demo do not count.
/// A component with a Properties block lists them there instead, each one and nothing else.
fn check_properties(text: &str) -> Vec<String> {
    let mut errors = vec![];
    if let Some(listed) = listed(text) {
        let own = declared(text);
        for name in &own {
            if !listed.contains(name) && !BASICS.contains(&name.as_str()) {
                errors.push(format!("\"{name}\" is not in \"// Properties:\""));
            }
        }
        for name in &listed {
            let kept = text.contains(" inherits Text ") && SLINT_TEXT.contains(&name.as_str());
            if !own.contains(name) && !SLINT_OWN.contains(&name.as_str()) && !kept {
                errors.push(format!("\"// Properties:\" has \"{name}\", the component does not"));
            }
        }
        return errors;
    }
    let mut depth = 0;
    let mut checked = false; // inside the component itself, not its example or demo
    for (n, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap();
        if let Some(rest) = line.strip_prefix("export component ") {
            let name = rest.split([' ', '{']).next().unwrap();
            checked = !name.ends_with("Example") && !name.ends_with("Demo");
            depth = 0;
        }
        let decl = code.trim_start().starts_with("in property ") || code.trim_start().starts_with("in-out property ");
        if checked && depth == 1 && decl {
            let comment = line.split_once("//").map(|(_, c)| c.trim()).unwrap_or("");
            if comment.is_empty() {
                errors.push(format!("line {}: say what the property does in a comment at the end of the line", n + 1));
            } else if comment.starts_with(|c: char| c.is_lowercase()) {
                errors.push(format!("line {}: the comment of the property starts with a small letter", n + 1));
            }
        }
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
    }
    errors
}

/// Slint's own properties that a Properties block may list
const SLINT_OWN: [&str; 5] = ["x", "y", "width", "height", "visible"];

/// Slint's own properties of Text that our Text keeps, as the design part lets them through
const SLINT_TEXT: [&str; 7] =
    ["text", "color", "font-size", "wrap", "horizontal-alignment", "vertical-alignment", "letter-spacing"];

/// Properties docs/ui/design_guide/basics.md describes: a component need not list them again
const BASICS: [&str; 1] = ["anchor"];

/// The names in "// Properties:": the start of each line indented by 3, "x, y   Required."
fn listed(text: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = text.lines().take_while(|l| l.starts_with("//")).collect();
    let at = lines.iter().position(|l| *l == "// Properties:")?;
    let mut out = vec![];
    for l in lines[at + 1..].iter().map(|l| &l[2..]).take_while(|l| !l.trim().is_empty()) {
        if l.starts_with("   ") && !l.starts_with("    ") {
            let key = l.trim().split("  ").next().unwrap();
            out.extend(key.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()));
        }
    }
    Some(out)
}

/// The `in property` names of the component itself, not of its example or demo.
fn declared(text: &str) -> Vec<String> {
    let mut out = vec![];
    let (mut depth, mut checked) = (0, false);
    for line in text.lines() {
        let code = line.split("//").next().unwrap();
        if let Some(rest) = line.strip_prefix("export component ") {
            let name = rest.split([' ', '{']).next().unwrap();
            checked = !name.ends_with("Example") && !name.ends_with("Demo");
            depth = 0;
        }
        let decl = code.trim_start().strip_prefix("in property ").or_else(|| code.trim_start().strip_prefix("in-out property "));
        if let (true, 1, Some(decl)) = (checked, depth, decl) {
            let rest = decl.split_once('>').map_or(decl, |(_, r)| r);
            out.push(rest.trim().split([':', ';', ' ']).next().unwrap().to_string());
        }
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
    }
    out
}

/// Every block is there, in order, and has something after it.
fn check_blocks(text: &str) -> Vec<String> {
    let mut errors = vec![];
    let top: Vec<_> = text.lines().take_while(|l| l.starts_with("//")).map(|l| &l[2..]).collect();
    let is_block = |l: &str| l.starts_with(' ') && !l[1..].starts_with(' ') && l.contains(':');
    let starts: Vec<_> = (0..top.len()).filter(|&i| is_block(top[i])).collect();
    let mut found = vec![];
    for (n, &at) in starts.iter().enumerate() {
        let (name, rest) = top[at][1..].split_once(':').unwrap();
        if !BLOCKS.contains(&name) {
            errors.push(format!("unknown block \"//{}\"", top[at]));
            continue;
        }
        found.push(name);
        let end = starts.get(n + 1).copied().unwrap_or(top.len());
        if rest.trim().is_empty() && top[at + 1..end].iter().all(|l| l.trim().is_empty()) {
            errors.push(format!("\"// {name}:\" is empty, write \"None.\" if it does not apply"));
        }
    }
    for want in BLOCKS.iter().filter(|b| !found.contains(b)) {
        errors.push(format!("no \"// {want}:\""));
    }
    let order: Vec<_> = BLOCKS.iter().filter(|b| found.contains(b)).copied().collect();
    if found != order {
        errors.push(format!("the blocks are out of order, they go: {}", BLOCKS.join(", ")));
    }
    errors
}
