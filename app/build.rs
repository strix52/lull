fn main() {
    println!("cargo:rerun-if-changed=assets/lull.rc");
    println!("cargo:rerun-if-changed=assets/lull.ico");
    embed_resource::compile("assets/lull.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
