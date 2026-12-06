//! Icône de l'exe (Explorateur, barre des tâches, raccourcis) : assets/diskray.ico.
fn main() {
    println!("cargo:rerun-if-changed=assets/diskray.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/diskray.ico");
        res.compile().expect("ressource Windows (icône)");
    }
}
