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
}
