fn main() {
    println!("cargo:rerun-if-changed=lull-settings.rc");
    println!("cargo:rerun-if-changed=../app/assets/lull.ico");
    // GPUI embeds the application manifest itself.
    embed_resource::compile("lull-settings.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
