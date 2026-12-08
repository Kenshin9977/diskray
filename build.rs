//! Icône de l'exe (Explorateur, barre des tâches, raccourcis) : assets/diskray.ico.
//! Langues : chaque fichier `.po` de `locales` est intégré à l'exe (`i18n::FILES`).
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=assets/diskray.ico");
    println!("cargo:rerun-if-changed=locales");
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("locales");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("dossier locales")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "po"))
        .collect();
    files.sort();
    let mut out = String::from("pub const FILES: &[(&str, &str)] = &[\n");
    for p in files {
        let code = p.file_stem().unwrap().to_string_lossy();
        out.push_str(&format!(
            "    ({code:?}, include_str!({:?})),\n",
            p.to_string_lossy()
        ));
    }
    out.push_str("];\n");
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join("locales.rs");
    std::fs::write(dest, out).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/diskray.ico");
        res.compile().expect("ressource Windows (icône)");
    }
}
