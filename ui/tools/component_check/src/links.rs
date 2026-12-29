//! Checks that every relative link in docs/ui/ and in the component comments leads to a file that exists.

use std::fs;
use std::path::{Path, PathBuf};

/// Prints what it finds, and whether everything passed.
pub fn run() -> bool {
    let mut files = vec![];
    collect(Path::new("docs/ui"), "md", &mut files);
    collect(Path::new("ui/components"), "slint", &mut files);
    files.sort();

    let mut broken = 0;
    for file in &files {
        let text = fs::read_to_string(file).unwrap();
        for (line, target) in links(&text) {
            let path = target.split('#').next().unwrap();
            if path.is_empty() || file.parent().unwrap().join(path).exists() {
                continue;
            }
            println!("FAIL  {}:{line}: no file {target}", file.display());
            broken += 1;
        }
    }
    println!("{} files, {broken} broken links", files.len());
    broken == 0
}

fn collect(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if path.is_dir() {
            collect(&path, ext, out);
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
}

/// The targets of `[text](target)` links that point into the repository, with their line numbers.
fn links(text: &str) -> Vec<(usize, String)> {
    let mut found = vec![];
    let mut in_code = false;
    for (n, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code; // links inside a code block are code, not links
            continue;
        }
        if in_code {
            continue;
        }
        for (at, _) in line.match_indices("](") {
            let rest = &line[at + 2..];
            let Some(end) = rest.find(')') else { continue };
            let target = rest[..end].trim();
            if !target.contains("://") && !target.starts_with("mailto:") {
                found.push((n + 1, target.to_string()));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::links;

    #[test]
    fn finds_only_repository_links() {
        let text = "[a](basics.md) [b](https://x.com) [c](#top)\n```\n[d](nope.md)\n```\n[e](../x.md#y)";
        let got: Vec<_> = links(text).into_iter().map(|(_, t)| t).collect();
        assert_eq!(got, ["basics.md", "#top", "../x.md#y"]);
    }
}
