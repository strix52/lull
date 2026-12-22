fn main() {
    println!("cargo:rerun-if-changed=assets/sundown.rc");
    println!("cargo:rerun-if-changed=assets/sundown.ico");
    embed_resource::compile("assets/sundown.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
