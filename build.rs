fn main() {
    println!("cargo:rerun-if-changed=assets/icons/wispgit-ghost.rc");
    println!("cargo:rerun-if-changed=assets/icons/wispgit-ghost.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var_os("CARGO_FEATURE_UI").is_some()
    {
        let version = concat!(
            "GHOSTYGIT_VERSION=",
            env!("CARGO_PKG_VERSION_MAJOR"),
            ",",
            env!("CARGO_PKG_VERSION_MINOR"),
            ",",
            env!("CARGO_PKG_VERSION_PATCH"),
            ",0"
        );
        let display_version = concat!(
            "GHOSTYGIT_VERSION_STRING=\"",
            env!("CARGO_PKG_VERSION"),
            "\""
        );
        embed_resource::compile_for(
            "assets/icons/wispgit-ghost.rc",
            ["ghostygit"],
            [version, display_version],
        )
        .manifest_required()
        .expect("embed the GhostyGit icon");
    }
}
