// Copied from ui/tools/catalog/template/ by ui/tools/catalog. Edit it there.
fn main() {
    let page = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("ui/catalog.slint");
    println!("cargo:rerun-if-changed=ui");
    flipctl_app::build::compile(page.to_str().unwrap());
}
