fn main() {
    println!("cargo:rerun-if-changed=crosshid-nsh.manifest");
    println!("cargo:rerun-if-changed=nsh-manifest.rc");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    if cfg!(windows) {
        embed_resource::compile("nsh-manifest.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
