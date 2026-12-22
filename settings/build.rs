fn main() {
    println!("cargo:rerun-if-changed=sundown-settings.rc");
    println!("cargo:rerun-if-changed=../app/assets/sundown.ico");
    // GPUI embeds the application manifest itself.
    embed_resource::compile("sundown-settings.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
