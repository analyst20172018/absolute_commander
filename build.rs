fn main() {
    println!("cargo:rerun-if-changed=assets/absolute-commander.rc");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/absolute-commander.ico");
    embed_resource::compile("assets/absolute-commander.rc", embed_resource::NONE)
        .manifest_required()
        .expect("could not compile Windows application resources");
    // The executable supplies its own common-controls and DPI manifest.
    println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
}
