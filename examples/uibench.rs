//! Temps des calculs liés à l'interface sur de vrais lecteurs : pistes de ménage (filtre par
//! filtre), compression, assemblage de « tous les lecteurs ». Pour repérer une régression.
//!
//!   uibench <lecteur> [<lecteur>…]      ex. uibench C:\ K:\

use diskray::filter::{self, Filter};
use diskray::scan::{self, Progress};
use diskray::tree::Tree;
use std::time::Instant;

fn time<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let r = f();
    println!("{label:<36} {:>8.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    r
}

fn main() {
    let roots: Vec<String> = std::env::args().skip(1).collect();
    assert!(!roots.is_empty(), "uibench <lecteur> [<lecteur>…]");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32);
    let trees: Vec<Tree> = roots
        .iter()
        .map(|r| {
            time(&format!("analyse {r}"), || {
                scan::scan_with_method(std::path::Path::new(r), &Progress::default()).unwrap()
            })
        })
        .collect();
    for (r, t) in roots.iter().zip(&trees) {
        println!("--- {r} : {} nœuds", t.len());
        time("  pistes de ménage", || filter::tips(t, now));
        for text in [
            ">1Go",
            ">2ans",
            ":doublons",
            "*.iso|*.zip|*.7z|*.rar",
            "\"node_modules\"",
        ] {
            let f = Filter::parse(text).unwrap();
            time(&format!("  filtre {text}"), || filter::apply(t, &f, now));
        }
        let f = time("  compression", || t.freeze().unwrap());
        time("  décompression", || f.thaw().unwrap());
    }
    if trees.len() > 1 {
        println!("--- tous");
        let all = time("  assemblage", || Tree::combine("Tous", trees));
        time("  pistes de ménage", || filter::tips(&all, now));
    }
}
