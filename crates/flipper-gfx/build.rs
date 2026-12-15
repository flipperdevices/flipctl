//! Generates `theme.rs` from tokens.toml, which stays beside the components in
//! crates/flipper-ui until they move too.

use std::{env, fs, path::PathBuf};

use flipper_tokens::{parse, rust_theme, write_if_changed};

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let tokens = manifest.join("../flipper-ui/tokens.toml");
    println!("cargo:rerun-if-changed={}", tokens.display());

    let doc = parse(&fs::read_to_string(&tokens).expect("tokens.toml"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    write_if_changed(&out.join("theme.rs"), &rust_theme(&doc));
}
