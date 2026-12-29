use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let locales_dir = manifest_dir.join("../../assets/locales");
    println!("cargo:rerun-if-changed={}", locales_dir.display());

    let mut files: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(&locales_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_json = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
            if !is_json {
                continue;
            }
            let Some(code) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_ascii_lowercase)
            else {
                continue;
            };
            println!("cargo:rerun-if-changed={}", path.display());
            files.push((code, path));
        }
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));

    let mut generated = String::from("pub const EMBEDDED_LOCALES: &[(&str, &str)] = &[\n");
    for (code, path) in files {
        generated.push_str(&format!(
            "    ({code:?}, include_str!({path:?})),\n",
            path = path.display().to_string()
        ));
    }
    generated.push_str("];\n");

    let out_path = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("embedded_locales.rs");
    fs::write(&out_path, generated).expect("write embedded locales");
    let _ = Path::new(&out_path);
}
