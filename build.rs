fn main() {
    for input in [
        "scripts/build-ui.ts",
        "scripts/ink.js",
        "package.json",
        "bun.lock",
    ] {
        println!("cargo:rerun-if-changed={input}");
    }
    let status = std::process::Command::new("bun")
        .args(["run", "build:ui"])
        .status()
        .expect("Install Bun to build the Splice editor");
    assert!(
        status.success(),
        "Run bun install --frozen-lockfile before building Splice"
    );
    tauri_build::build()
}
