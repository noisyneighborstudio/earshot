// Keep the store's wire records in the same field order as the Contract plan.
fn main() {
    let root = std::path::Path::new("..");
    for entry in root.read_dir().unwrap() {
        let path = entry.unwrap().path();
        if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("contract" | "forma" | "json")
        ) {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    let (plan, records) = contract::compile_path_for_rust(&root.join("app.contract"))
        .unwrap_or_else(|errors| panic!("{}", contract::format_compile_errors(&errors)));
    let shapes = contract::rust(&plan, &records).expect("generate Earshot records");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("shapes.rs"), shapes).unwrap();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/AskEarshot.m");
        println!("cargo:rerun-if-changed=src/CommandControls.inc");
        println!("cargo:rerun-if-changed=src/CommandProvider.inc");
        println!("cargo:rerun-if-changed=src/CommandLanguages.inc");
        println!("cargo:rerun-if-changed=src/CommandLive.inc");
        println!("cargo:rerun-if-changed=src/CommandMic.inc");
        println!("cargo:rustc-link-lib=framework=AVFoundation");
        println!("cargo:rustc-link-lib=framework=Security");
        println!("cargo:rustc-link-lib=framework=Vision");
        println!("cargo:rerun-if-changed=src/CommandCapture.inc");
        println!("cargo:rustc-link-lib=framework=ScreenCaptureKit");
        let object = out.join("AskEarshot.o");
        let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
            "aarch64" => "arm64",
            "x86_64" => "x86_64",
            _ => panic!("Unsupported macOS architecture"),
        };
        // Exact links the archive with swiftc. Clang modules carry framework
        // dependencies through that final link via LC_LINKER_OPTION.
        assert!(std::process::Command::new("xcrun")
            .args([
                "clang",
                "-arch",
                arch,
                "-mmacosx-version-min=14.0",
                "-fobjc-arc",
                "-fmodules",
                "-c",
                "src/AskEarshot.m",
                "-o"
            ])
            .arg(&object)
            .status()
            .unwrap()
            .success());
        assert!(std::process::Command::new("xcrun")
            .args(["ar", "rcs"])
            .arg(out.join("libask.a"))
            .arg(object)
            .status()
            .unwrap()
            .success());
        println!("cargo:rustc-link-search=native={}", out.display());
        println!("cargo:rustc-link-lib=static=ask");
    }
}
