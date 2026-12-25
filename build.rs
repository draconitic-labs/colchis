//! Embed every file in connectors/ so the binary needs nothing beside it.
use std::{env, fs, path::Path};
fn main() {
    let dir = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("connectors");
    println!("cargo:rerun-if-changed=connectors");
    let mut names: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
    names.sort();
    let mut out = String::from("pub static FILES: &[(&str, &str)] = &[\n");
    for p in names {
        out += &format!("  ({:?}, include_str!({:?})),\n", p.file_stem().unwrap().to_str().unwrap(), p);
        println!("cargo:rerun-if-changed={}", p.display());
    }
    out += "];\n";
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("connectors.rs"), out).unwrap();
}
