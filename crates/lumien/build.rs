fn main() {
    println!("cargo:rerun-if-changed=assets/lumien.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile_for(
            "assets/lumien.rc",
            ["lumien"],
            embed_resource::NONE,
        )
        .manifest_optional()
        .unwrap();
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bin=lumien=/STACK:8388608");
    }
}
