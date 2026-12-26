//! Windows only: links the app icon (packaging/windows/beekumi.rc) into beekumi.exe.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let dir = std::path::Path::new("../../packaging/windows");
    println!(
        "cargo:rerun-if-changed={}",
        dir.join("beekumi.rc").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        dir.join("beekumi.ico").display()
    );
    embed_resource::compile(
        dir.join("beekumi.rc"),
        embed_resource::ParamsIncludeDirs([dir]),
    )
    .manifest_optional()
    .expect("compile the Windows icon resource");
}
