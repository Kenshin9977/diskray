//! Temps des calculs faits sur le fil de l'interface au changement de lecteur.
//!
//!   uibench <lecteur> [<lecteur>…]

use diskray::scan::{self, Progress};
use diskray::tree::Tree;
use std::time::Instant;

fn time<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let r = f();
    println!("{label:<28} {:>7.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    r
}

fn main() {
    let roots: Vec<String> = std::env::args().skip(1).collect();
    let trees: Vec<Tree> = roots
        .iter()
        .map(|r| scan::scan_with_method(std::path::Path::new(r), &Progress::default()).unwrap())
        .collect();
    time("sys::drives", diskray::sys::drives);
    time("linux::distros", diskray::linux::distros);
    for r in &roots {
        let l = r.chars().next().unwrap();
        time(&format!("can_read_volume {l}"), || {
            diskray::mft::can_read_volume(l)
        });
        time(&format!("usn::mark {l}"), || diskray::usn::mark(r));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as u32;
    for (r, t) in roots.iter().zip(&trees) {
        time(&format!("tips {r}"), || diskray::filter::tips(t, now));
        time(&format!("freeze {r}"), || t.freeze());
    }
    let all = time("combine", || Tree::combine("Tous", trees));
    time("tips tous", || diskray::filter::tips(&all, now));
    let f = time("freeze tous", || all.freeze().unwrap());
    time("thaw tous", || f.thaw().unwrap());
    time("exts_under tous", || all.exts_under(0));
}
