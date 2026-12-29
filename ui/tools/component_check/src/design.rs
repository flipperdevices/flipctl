//! Checks how the UI is built, by the rules of the guide. Reads every .slint file in
//! ui/components/, changes nothing. Each rule names the page it comes from.

use std::{collections::HashMap, fs, path::{Path, PathBuf}};

/// What may be set on a component that does not place itself
const PLACE: [&str; 2] = ["x", "y"];
// Slint's own, on any component: hides it with what is inside. Not opacity: the software
// renderer fades each part on its own, so the stroke darkens over the fill and the fill shows through
// what is inside
const ANY: [&str; 1] = ["visible"];
/// What Slint's Text has and our Text keeps. font-family and font-weight are not here: our Text sets the font
/// Not overflow: clip cuts a letter in half, elide truncates the end. Typography wants the middle
const TEXT: [&str; 7] =
    ["text", "color", "font-size", "horizontal-alignment", "vertical-alignment", "letter-spacing", "wrap"];
/// Words that start a statement which is not a property
const NOT_PROPERTY: [&str; 14] = [
    "if", "for", "in", "out", "in-out", "property", "callback", "states", "transitions", "animate", "changed",
    "function", "pure", "public",
];

struct Component {
    file: PathBuf,
    base: String,
    own: Vec<String>, // its own `in property` names
    sized: bool,      // sets its own width
    placed: bool,     // sets its own x or y
    required: Vec<String>, // "Required." in its Properties block
}

/// Prints what it finds, and whether everything passed.
pub fn run() -> bool {
    let files: Vec<PathBuf> = ["ui/components"].iter().flat_map(|d| slint_files(Path::new(d))).collect();
    // The raw text is kept for the imports, whose paths are strings
    let texts: Vec<(PathBuf, String, String)> = files
        .iter()
        .map(|f| {
            let raw = fs::read_to_string(f).unwrap();
            (f.clone(), clean(&raw), raw)
        })
        .collect();

    let mut components = HashMap::new();
    for (file, text, raw) in &texts {
        if file.starts_with("ui/components") {
            for (name, base, body) in definitions(text) {
                let own = statements(text, body).iter().filter_map(|(s, _)| declared(s)).collect();
                let bindings: Vec<_> = statements(text, body).iter().filter_map(|(s, _)| binding(s)).collect();
                let sized = bindings.iter().any(|b| b == "width");
                let placed = bindings.iter().any(|b| b == "x" || b == "y");
                let required = required(raw, &name);
                components.insert(name, Component { file: file.clone(), base, own, sized, placed, required });
            }
        }
    }

    let mut problems: Vec<(PathBuf, usize, String)> = vec![];
    for (file, text, raw) in &texts {
        let is_text_file = file.ends_with("core/text.slint");
        let mut say = |at: usize, rule: &str| problems.push((file.clone(), line(text, at), rule.to_string()));

        for (name, start, body) in uses(text, &components) {
            if name == "Text" && !is_text_file && !imports_text(raw) {
                say(start, "Slint's own Text: import Text from ui/components/core/text.slint. See docs/ui/design_guide/typography.md");
                continue;
            }
            let set: Vec<_> = statements(text, body).iter().filter_map(|(s, _)| binding(s)).collect();
            let in_layout = parent(text, start).is_some_and(|p| p.ends_with("Layout"));
            for want in &components[&name].required {
                // A layout places what is in it
                if !set.contains(want) && !(in_layout && PLACE.contains(&want.as_str())) {
                    say(start, &format!("{name} needs \"{want}\". See its Properties, {}", components[&name].file.display()));
                }
            }
            let allowed = allowed(&name, &components);
            for (statement, at) in statements(text, body) {
                let Some(property) = binding(&statement) else { continue };
                if let Some(allowed) = &allowed {
                    if !allowed.contains(&property) {
                        say(at, &format!(
                            "{name} does not take \"{property}\", only {}. See its file, {}",
                            allowed.join(", "),
                            components[&name].file.display()
                        ));
                    }
                }
            }
        }
        for at in find_property(text, "font-size") {
            let value = text[at..].split_once(':').unwrap().1.trim_start();
            let number: String = value.chars().take_while(|c| c.is_ascii_digit()).collect();
            if value[number.len()..].starts_with("px") && number.parse::<u32>().is_ok_and(|n| n == 0 || n % 16 != 0) {
                say(at, &format!("font-size {number}px: only 16 px or a multiple of it. See docs/ui/design_guide/typography.md"));
            }
        }
        if !is_text_file {
            for at in find_property(text, "font-family") {
                say(at, "font-family is set by the Text component only. See docs/ui/design_guide/typography.md");
            }
        }
        for (at, number) in fractional_px(text) {
            say(at, &format!("{number}px: sizes and positions are integer px. See docs/ui/design_guide/basics.md"));
        }
        for at in find_property(text, "border-radius") {
            say(at, "border-radius leaves grey pixels: use Frame. See ui/components/core/frame.slint");
        }
    }

    problems.sort();
    for (file, line, rule) in &problems {
        println!("FAIL  {}:{line}: {rule}", file.display());
    }
    println!("{} files, {} problems", files.len(), problems.len());
    problems.is_empty()
}

/// The properties a component takes, or None when it is not checked: Slint's own elements.
/// A component that declares no properties takes the ones of the component it is made from,
/// so a component made from SoftKeyButton would take its properties, but SoftKeyButton
/// does not take Frame's.
fn allowed(name: &str, components: &HashMap<String, Component>) -> Option<Vec<String>> {
    let mut c = components.get(name)?;
    let (mut sized, mut placed) = (c.sized, c.placed);
    while c.own.is_empty() {
        match components.get(&c.base) {
            Some(base) => c = base,
            None => break,
        }
        sized |= c.sized;
        placed |= c.placed;
    }
    let mut out: Vec<String> = vec![];
    if !placed {
        out.extend(PLACE.iter().map(|s| s.to_string()));
    }
    if !sized {
        out.extend(["width".into(), "height".into()]);
    }
    out.extend(c.own.iter().cloned());
    out.extend(ANY.iter().map(|s| s.to_string()));
    if c.base == "Text" {
        out.extend(TEXT.iter().map(|s| s.to_string()));
    }
    Some(out)
}

/// The properties marked "Required." in a component's "// Properties:" block:
/// "//   x, y            Required. Whole pixels." A value can start on the next line.
fn required(raw: &str, _name: &str) -> Vec<String> {
    let lines: Vec<&str> = raw.lines().take_while(|l| l.starts_with("//")).map(|l| &l[2..]).collect();
    let Some(at) = lines.iter().position(|l| *l == " Properties:") else { return vec![] };
    let block: Vec<&str> = lines[at + 1..].iter().copied().take_while(|l| !l.trim().is_empty()).collect();
    let mut out = vec![];
    for (i, l) in block.iter().enumerate() {
        if !l.starts_with("   ") || l.starts_with("    ") {
            continue;
        }
        let (key, value) = l.trim().split_once("  ").unwrap_or((l.trim(), ""));
        let value = if value.trim().is_empty() { block.get(i + 1).map_or("", |n| n.trim()) } else { value.trim() };
        if value.starts_with("Required") {
            out.extend(key.split(',').map(|n| n.trim().to_string()));
        }
    }
    out
}

/// The word of the block that holds `at` most closely.
fn parent(text: &str, at: usize) -> Option<String> {
    blocks(text)
        .into_iter()
        .filter(|(_, start, (from, to))| *start != at && *from <= at && at <= *to)
        .min_by_key(|(_, _, (from, to))| to - from)
        .map(|(word, _, _)| word)
}

fn slint_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() && path.file_name().is_some_and(|n| n != "target") {
            out.extend(slint_files(&path));
        } else if path.extension().is_some_and(|e| e == "slint") {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// The text with comments and the inside of strings turned into spaces, lines kept.
fn clean(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                out.push(' ');
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            while i < b.len() && !b[i..].starts_with(b"*/") {
                out.push(if b[i] == b'\n' { '\n' } else { ' ' });
                i += 1;
            }
            out.push_str("  ");
            i += 2;
        } else if b[i] == b'"' {
            out.push('"');
            i += 1;
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' {
                    out.push(' ');
                    i += 1;
                }
                out.push(if b[i] == b'\n' { '\n' } else { ' ' });
                i += 1;
            }
            out.push('"');
            i += 1;
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    out
}

/// Lengths written with a fraction, such as `1.5px`: where each starts and its number
fn fractional_px(text: &str) -> Vec<(usize, String)> {
    let b = text.as_bytes();
    let mut out = vec![];
    for (end, _) in text.match_indices("px") {
        let mut start = end;
        while start > 0 && (b[start - 1].is_ascii_digit() || b[start - 1] == b'.') {
            start -= 1;
        }
        let number = &text[start..end];
        let after = b.get(end + 2).copied().unwrap_or(b' ');
        if number.contains('.') && number.bytes().any(|c| c.is_ascii_digit())
            && (start == 0 || !is_word(b[start - 1])) && !is_word(after) {
            out.push((start, number.to_string()));
        }
    }
    out
}

fn line(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

/// Where the block that starts at `open` (a `{`) ends: the index of its `}`.
fn close(text: &str, open: usize) -> usize {
    let mut depth = 0;
    for (i, c) in text.bytes().enumerate().skip(open) {
        match c {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    text.len()
}

/// Every word followed by `{`: (word, where the word starts, the inside of the block).
fn blocks(text: &str) -> Vec<(String, usize, (usize, usize))> {
    let b = text.as_bytes();
    let mut out = vec![];
    for (open, _) in text.match_indices('{') {
        let mut end = open;
        while end > 0 && b[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        let mut start = end;
        while start > 0 && is_word(b[start - 1]) {
            start -= 1;
        }
        if start < end {
            out.push((text[start..end].to_string(), start, (open + 1, close(text, open))));
        }
    }
    out
}

/// The word before `at`, skipping spaces.
fn word_before(text: &str, at: usize) -> &str {
    let b = text.as_bytes();
    let mut end = at;
    while end > 0 && b[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_word(b[start - 1]) {
        start -= 1;
    }
    &text[start..end]
}

/// `export component NAME inherits BASE {`: (NAME, BASE, its inside).
fn definitions(text: &str) -> Vec<(String, String, (usize, usize))> {
    let mut out = vec![];
    for (word, start, body) in blocks(text) {
        let before = word_before(text, start);
        if before == "component" {
            out.push((word, String::new(), body));
        } else if before == "inherits" {
            let name_end = text[..start].rfind("inherits").unwrap();
            out.push((word_before(text, name_end).to_string(), word, body));
        }
    }
    out
}

/// Every element made from one of our components: (name, where, its inside).
fn uses(text: &str, components: &HashMap<String, Component>) -> Vec<(String, usize, (usize, usize))> {
    blocks(text)
        .into_iter()
        .filter(|(word, start, _)| {
            components.contains_key(word) && !matches!(word_before(text, *start), "component" | "inherits")
        })
        .collect()
}

/// The statements right inside a block, not in its children: (statement, where it starts).
fn statements(text: &str, (from, to): (usize, usize)) -> Vec<(String, usize)> {
    let b = text.as_bytes();
    let mut out = vec![];
    let (mut depth, mut start) = (0, from);
    let mut i = from;
    while i < to {
        match b[i] {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => {
                depth -= 1;
                if depth == 0 && b[i] == b'}' {
                    out.push((text[start..=i].trim().to_string(), skip_space(text, start)));
                    start = i + 1;
                }
            }
            b';' if depth == 0 => {
                out.push((text[start..i].trim().to_string(), skip_space(text, start)));
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn skip_space(text: &str, mut at: usize) -> usize {
    while text.as_bytes().get(at).is_some_and(|c| c.is_ascii_whitespace()) {
        at += 1;
    }
    at
}

/// `name: value`: the name. Not `id := Element`, not a declaration or a loop.
fn binding(statement: &str) -> Option<String> {
    let name: String = statement.bytes().take_while(|c| is_word(*c)).map(|c| c as char).collect();
    let rest = statement[name.len()..].trim_start();
    if name.is_empty() || NOT_PROPERTY.contains(&name.as_str()) || !rest.starts_with(':') || rest.starts_with(":=") {
        return None;
    }
    Some(name)
}

/// `in property <type> name`: the name.
fn declared(statement: &str) -> Option<String> {
    let rest = statement.strip_prefix("in property").or_else(|| statement.strip_prefix("in-out property"))?;
    let rest = rest.trim_start();
    let rest = if rest.starts_with('<') { &rest[rest.find('>')? + 1..] } else { rest };
    let name: String = rest.trim_start().bytes().take_while(|c| is_word(*c)).map(|c| c as char).collect();
    (!name.is_empty()).then_some(name)
}

/// Where `name:` is set, anywhere in the file.
fn find_property(text: &str, name: &str) -> Vec<usize> {
    let b = text.as_bytes();
    text.match_indices(name)
        .map(|(i, _)| i)
        .filter(|&i| {
            (i == 0 || !is_word(b[i - 1]))
                && text[i + name.len()..].trim_start().starts_with(':')
                && !text[i + name.len()..].trim_start().starts_with(":=")
        })
        .collect()
}

fn imports_text(text: &str) -> bool {
    text.lines().any(|l| l.starts_with("import") && l.contains(" Text ") && l.contains("text.slint"))
}
