//! Enough JSON to read the build server's manifests and the update directory, and
//! no more.
//!
//! Both shapes are an array of flat objects: `directories` is `{name, mtime}`,
//! `files` is `{path, size, sha256, mtime}`, `sourcestamps` is `{codebase, branch,
//! revision, ...}`. This finds an array by its key, cuts it into the objects inside
//! it, and reads a string or a number out of one by name. The installer's record in
//! the metadata partition is the same `build` and `sourcestamps` records one object
//! deeper, which is what `object` is for.
//!
//! It is not a JSON parser and must not be asked to be one: no nested objects inside
//! a record, no arrays of arrays, no numbers that are not integers. What it does do
//! is respect strings, because that is where a scan that counts brackets goes wrong
//! -- a `}` inside a value is not the end of anything, and these manifests carry URLs
//! and paths full of punctuation.

/// Walk `text` from `at`, returning the index just past the value that starts
/// there, with `open`/`close` the brackets it is delimited by.
fn span_end(text: &str, at: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (i, b) in bytes.iter().enumerate().skip(at) {
        if in_string {
            if escaped {
                escaped = false;
            } else if *b == b'\\' {
                escaped = true;
            } else if *b == b'"' {
                in_string = false;
            }
            continue;
        }
        match *b {
            b'"' => in_string = true,
            b if b == open => depth += 1,
            b if b == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Where `"key"` is used as a key, rather than appearing inside some value.
///
/// A key is a string followed by a colon, which is what separates
/// `"branch": "dev"` from a revision that happens to contain the word.
fn key_at(text: &str, key: &str) -> Option<usize> {
    let needle = format!("\"{key}\"");
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(&needle) {
        let at = from + rel;
        let after = at + needle.len();
        if text[after..].trim_start().starts_with(':') {
            return Some(after + text[after..].find(':')? + 1);
        }
        from = at + needle.len();
    }
    None
}

/// The object called `key`, as its own `{...}` text.
pub fn object<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let after = key_at(text, key)?;
    let open = after + text[after..].find(|c: char| !c.is_whitespace())?;
    if !text[open..].starts_with('{') {
        return None;
    }
    Some(&text[open..span_end(text, open, b'{', b'}')?])
}

/// The objects inside the array called `key`, each as its own `{...}` text.
pub fn records<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    let Some(after) = key_at(text, key) else { return Vec::new() };
    let Some(open) = text[after..].find('[').map(|i| after + i) else { return Vec::new() };
    let Some(end) = span_end(text, open, b'[', b']') else { return Vec::new() };
    let inner = &text[open + 1..end - 1];

    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(rel) = inner[at..].find('{') {
        let start = at + rel;
        let Some(stop) = span_end(inner, start, b'{', b'}') else { break };
        out.push(&inner[start..stop]);
        at = stop;
    }
    out
}

/// A string value by name, with the escapes JSON allows in these files undone.
pub fn string(record: &str, key: &str) -> Option<String> {
    let after = key_at(record, key)?;
    let rest = record[after..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut escaped = false;
    for c in rest.chars() {
        if escaped {
            out.push(match c {
                'n' => '\n',
                't' => '\t',
                other => other,
            });
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}

/// A whole number by name.
pub fn number(record: &str, key: &str) -> Option<u64> {
    let after = key_at(record, key)?;
    let rest = record[after..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}
