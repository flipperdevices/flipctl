//! Writes the JSON Schemas in `contracts/schemas` from the contract types.
//! usage: cargo run -p flipctl-contract --bin flipctl-contracts [-- --check]

use std::path::PathBuf;

use flipctl_contract::{layout::Frame, protocol, AppManifest, Profile, Screen};

fn main() {
    let check = std::env::args().any(|a| a == "--check");
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../contracts/schemas");
    std::fs::create_dir_all(&dir).unwrap();
    let schemas = [
        ("app-manifest.json", schemars::schema_for!(AppManifest)),
        ("screen.json", schemars::schema_for!(Screen)),
        ("profile.json", schemars::schema_for!(Profile)),
        ("frame.json", schemars::schema_for!(Frame)),
        ("plugin-reply.json", schemars::schema_for!(protocol::Reply)),
    ];
    let mut stale = false;
    for (name, schema) in schemas {
        let text = serde_json::to_string_pretty(&schema).unwrap() + "\n";
        let path = dir.join(name);
        if check {
            if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
                eprintln!("{name} is out of date; run: cargo run -p flipctl-contract --bin flipctl-contracts");
                stale = true;
            }
        } else {
            std::fs::write(&path, text).unwrap();
            println!("wrote {}", path.display());
        }
    }
    if stale {
        std::process::exit(1);
    }
}
