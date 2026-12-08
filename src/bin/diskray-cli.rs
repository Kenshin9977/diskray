//! diskray en ligne de commande, et serveur MCP pour les agents.
//!
//!   diskray-cli <chemin> [--depth N] [--min 1G] [--limit N] [--files N] [--disk] [--json|--csv]
//!   diskray-cli mcp          serveur MCP (JSON-RPC sur stdin/stdout)
//!   diskray-cli update       installe la dernière version (--check : vérifie seulement)
//!
//! Le serveur garde les scans en mémoire : les questions suivantes sur le même
//! lecteur ou dossier sont instantanées (environ 50 Mo pour 730 000 dossiers).

use diskray::i18n::{self, fmt_count, fmt_size, fnum, tr, trf};
use diskray::paths::{drive_letter, normalize};
use diskray::scan::{self, Progress, ScanError};
use diskray::sys::{admin_speedup, error_text};
use diskray::tree::{Kind, Method, Tree};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::path::Path;
use std::time::{Duration, Instant};

const USAGE: &str =
    "diskray-cli <chemin> [--depth N] [--min 1G] [--limit N] [--files N] [--disk] [--json|--csv]
diskray-cli mcp
diskray-cli update [--check]

  --depth N   niveaux de sous-dossiers affichés (défaut 2)
  --min T     taille minimale d'une ligne : 500M, 1G… (défaut 1 % du total)
  --limit N   enfants au plus par dossier (défaut 20)
  --files N   ajoute les N plus gros fichiers (seuls ceux de 256 Mo et plus sont connus)
  --at D      affiche le dossier D (sous <chemin>) : scanner le lecteur, regarder un dossier
  --disk      taille sur le disque au lieu de la taille des fichiers
  --json      sortie JSON
  --csv       export CSV : une ligne par dossier et par fichier de 256 Mo et plus, chemin
              complet, tailles en octets (--min : seuil, défaut 0 ; --at : sous-dossier)";

/// Lignes au plus par dossier (ou fichiers listés) dans les réponses du serveur MCP.
const MCP_LIMIT: u64 = 25;

fn main() {
    i18n::set_lang(i18n::load());
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("mcp") {
        return mcp();
    }
    if args.first().map(String::as_str) == Some("update") {
        return update_cmd(args.iter().any(|a| a == "--check"));
    }
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return;
    }
    let mut q = Query::default();
    let mut path = None;
    let mut json_out = false;
    let mut csv_out = false;
    let mut at = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut val = |name: &str| {
            it.next()
                .unwrap_or_else(|| fail(&format!("{name} attend une valeur")))
        };
        match a.as_str() {
            "--depth" => {
                q.depth = val("--depth")
                    .parse()
                    .unwrap_or_else(|_| fail("--depth : nombre attendu"))
            }
            "--limit" => {
                q.limit = val("--limit")
                    .parse()
                    .unwrap_or_else(|_| fail("--limit : nombre attendu"))
            }
            "--files" => {
                q.files = val("--files")
                    .parse()
                    .unwrap_or_else(|_| fail("--files : nombre attendu"))
            }
            "--min" => {
                q.min = Some(
                    parse_size(&val("--min"))
                        .unwrap_or_else(|| fail("--min : taille attendue (ex. 500M, 1G)")),
                )
            }
            "--disk" => q.on_disk = true,
            "--json" => json_out = true,
            "--csv" => csv_out = true,
            "--at" => at = Some(val("--at")),
            _ if a.starts_with("--") => fail(&format!("option inconnue : {a}\n\n{USAGE}")),
            _ => path = Some(a),
        }
    }
    let root = normalize(&path.unwrap_or_else(|| fail(USAGE)));
    let t0 = Instant::now();
    let mut tree = scan::scan_with_method(Path::new(&root), &Progress::default())
        .unwrap_or_else(|e| fail(&e.to_string()));
    let took = t0.elapsed();
    tree.on_disk = q.on_disk;
    let node = match &at {
        Some(p) => tree
            .find(&normalize(p))
            .unwrap_or_else(|| fail(&trf("{} : absent du scan de {}", &[p, &root]))),
        None => 0,
    };
    if csv_out {
        let out = std::io::stdout();
        let mut w = std::io::BufWriter::new(out.lock());
        diskray::export::write_csv(&tree, node, q.min.unwrap_or(0), &mut w)
            .and_then(|_| w.flush())
            .unwrap_or_else(|e| fail(&e.to_string()));
    } else if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&to_json(&tree, node, &q)).unwrap_or_default()
        );
    } else {
        print!("{}{}", summary(&tree, took, None), report(&tree, node, &q));
    }
}

/// `diskray-cli update` : vérifie, et installe la dernière version sauf avec --check.
fn update_cmd(check_only: bool) {
    use diskray::update;
    println!("diskray {}", update::VERSION);
    let rel = match update::check() {
        Ok(Some(r)) => r,
        Ok(None) => return println!("{}", tr("À jour.")),
        Err(e) => fail(&e),
    };
    println!(
        "{}",
        trf("Nouvelle version : {} ({})", &[&rel.version, &rel.page])
    );
    if check_only {
        return;
    }
    let prog = std::sync::Arc::new(update::Progress::default());
    match update::install(&rel, &prog) {
        Ok(names) => println!(
            "{}",
            trf(
                "Installé : {}. Les diskray et serveurs MCP déjà ouverts passeront à {} à leur redémarrage.",
                &[&names.join(", "), &rel.version],
            )
        ),
        Err(e) => fail(&e),
    }
}

fn fail(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(2)
}

/// « 500M », « 1.5G », « 1 Go », « 2048 » → octets.
fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase().replace(',', ".");
    let i = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let n: f64 = s[..i].parse().ok()?;
    let mult = match s[i..].trim().trim_end_matches(['o', 'b']).trim() {
        "" => 1u64,
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        "t" => 1 << 40,
        _ => return None,
    };
    Some((n * mult as f64) as u64)
}

#[derive(Clone)]
struct Query {
    depth: usize,
    min: Option<u64>,
    limit: usize,
    files: usize,
    on_disk: bool,
}

impl Default for Query {
    fn default() -> Self {
        Query {
            depth: 2,
            min: None,
            limit: 20,
            files: 0,
            on_disk: false,
        }
    }
}

fn summary(t: &Tree, took: Duration, age: Option<Duration>) -> String {
    let mut s = trf(
        "{} — {} ({} sur le disque) · {} fichiers · {} dossiers · scan {} s",
        &[
            &t.path(0),
            &fmt_size(t.logical(0)),
            &fmt_size(t.alloc_size(0)),
            &fmt_count(t.files(0)),
            &fmt_count(t.dirs),
            &fnum(took.as_secs_f64(), 1),
        ],
    );
    if let Some(a) = age {
        let _ = write!(s, " · {}", trf("en cache depuis {}", &[&fmt_age(a)]));
    }
    if !t.denied.is_empty() {
        let _ = write!(
            s,
            " · {}",
            trf(
                "{} dossiers inaccessibles (tailles minimales)",
                &[&t.denied.len()]
            )
        );
    }
    if let Some(l) = t.method.label() {
        let _ = write!(s, " · {l}");
    }
    if t.method == Method::WalkNoAdmin {
        let x = admin_speedup(drive_letter(t.name(0)).unwrap_or('C'));
        let _ = write!(s, " · {}", trf("~{}× plus rapide en admin", &[&x]));
    }
    if let Some(e) = t.method.explanation() {
        let _ = write!(s, "\n{e}");
    }
    s + "\n"
}

fn fmt_age(d: Duration) -> String {
    let s = d.as_secs();
    if s < 90 {
        format!("{s} s")
    } else if s < 5400 {
        format!("{} min", s / 60)
    } else {
        format!("{} h", fnum(s as f64 / 3600.0, 1))
    }
}

/// Arbre indenté sous `id` : taille, part du parent, type, nom.
fn report(t: &Tree, id: u32, q: &Query) -> String {
    let total = t.size(id).max(1);
    let min = q.min.unwrap_or(total / 100);
    let mut out = format!("\n{}  {}\n", fmt_size(t.size(id)), t.path(id));
    fn rec(t: &Tree, id: u32, d: usize, q: &Query, min: u64, out: &mut String) {
        let ps = t.size(id).max(1);
        let indent = 2 + d * 2;
        let mut hidden = (0usize, 0u64);
        for (i, k) in t.kids(id).into_iter().enumerate() {
            let s = t.size(k);
            if i >= q.limit || s < min {
                hidden = (hidden.0 + 1, hidden.1 + s);
                continue;
            }
            let (name, tag) = match t.kind(k) {
                Kind::Files => (tr("[fichiers posés directement ici]"), String::new()),
                Kind::File => (t.name(k), format!("  {}", tr("(fichier)"))),
                Kind::Dir => (t.name(k), String::new()),
            };
            let pct = fnum(s as f64 * 100.0 / ps as f64, 1);
            let _ = writeln!(
                out,
                "{:indent$}{:>10}  {pct:>5} %  {name}{tag}",
                "",
                fmt_size(s)
            );
            if d + 1 < q.depth && t.kind(k) == Kind::Dir {
                rec(t, k, d + 1, q, min, out);
            }
        }
        if hidden.0 > 0 {
            let _ = writeln!(
                out,
                "{:indent$}{:>10}  {}",
                "",
                fmt_size(hidden.1),
                trf("… {} autres plus petits", &[&hidden.0])
            );
        }
    }
    rec(t, id, 0, q, min, &mut out);
    if q.files > 0 {
        out += &largest_files(t, id, q.files);
    }
    out
}

/// Les plus gros fichiers connus sous `id` (ceux de 256 Mo et plus).
fn largest_files(t: &Tree, id: u32, n: usize) -> String {
    let mut v = Vec::new();
    let mut stack = vec![id];
    while let Some(d) = stack.pop() {
        for c in t.children(d) {
            if t.kind(c) == Kind::File {
                v.push(c)
            } else {
                stack.push(c)
            }
        }
    }
    v.sort_unstable_by_key(|&k| std::cmp::Reverse(t.size(k)));
    let mut out = format!(
        "\n{}\n",
        trf(
            "Plus gros fichiers sous {} ({} de 256 Mo et plus) :",
            &[&t.path(id), &v.len()]
        )
    );
    for &k in v.iter().take(n) {
        let _ = writeln!(out, "  {:>10}  {}", fmt_size(t.size(k)), t.path(k));
    }
    out
}

fn inaccessible(t: &Tree, id: u32) -> String {
    let mut v: Vec<(String, u32)> = t
        .denied
        .iter()
        .filter(|(n, _)| t.is_ancestor(id, *n))
        .map(|&(n, c)| (t.path(n), c))
        .collect();
    v.sort();
    let mut out = trf(
        "{} dossiers inaccessibles sous {} (leur contenu n'est pas compté) :",
        &[&v.len(), &t.path(id)],
    ) + "\n";
    for (p, c) in v {
        let _ = writeln!(out, "  {p}  — {}", error_text(c));
    }
    out
}

fn to_json(t: &Tree, id: u32, q: &Query) -> Value {
    let min = q.min.unwrap_or(t.size(0) / 100);
    fn rec(t: &Tree, id: u32, d: usize, q: &Query, min: u64) -> Value {
        let mut o = json!({
            "name": t.name(id),
            "path": t.path(id),
            "kind": match t.kind(id) { Kind::Dir => "dir", Kind::File => "file", Kind::Files => "small_files" },
            "size": t.logical(id),
            "allocated": t.alloc_size(id),
            "files": t.files(id),
        });
        if d < q.depth && t.kind(id) == Kind::Dir {
            let kids: Vec<Value> = t
                .kids(id)
                .into_iter()
                .filter(|&k| t.size(k) >= min)
                .take(q.limit)
                .map(|k| rec(t, k, d + 1, q, min))
                .collect();
            o["children"] = Value::Array(kids);
        }
        o
    }
    let mut v = rec(t, id, 0, q, min);
    v["inaccessible"] = json!(t.denied.len());
    v
}

// ---------------------------------------------------------------- MCP

struct Scanned {
    tree: Tree,
    took: Duration,
    at: Instant,
}

struct Server {
    scans: Vec<Scanned>,
}

impl Server {
    /// Scan qui contient `path` (le plus précis), ou nouveau scan de `path`.
    fn get(&mut self, path: &str, refresh: bool) -> Result<(usize, u32, bool), String> {
        let p = normalize(path);
        if !refresh {
            let best = self
                .scans
                .iter()
                .enumerate()
                .filter_map(|(i, s)| s.tree.find(&p).map(|n| (i, n, s.tree.path(0).len())))
                .max_by_key(|x| x.2);
            if let Some((i, n, _)) = best {
                return Ok((i, n, false));
            }
        }
        // Un nouveau scan remplace ceux qu'il englobe ou qui portent le même chemin.
        let t0 = Instant::now();
        let tree = scan::scan_with_method(Path::new(&p), &Progress::default()).map_err(|e| match e {
            ScanError::NotFound(_) => {
                trf("{} : dossier introuvable (ou fichier : donner son dossier ; les images .vhdx sont acceptées)", &[&p])
            }
            e => e.to_string(),
        })?;
        let took = t0.elapsed();
        self.scans.retain(|s| tree.find(&s.tree.path(0)).is_none());
        self.scans.push(Scanned {
            tree,
            took,
            at: Instant::now(),
        });
        Ok((self.scans.len() - 1, 0, true))
    }

    fn call(&mut self, name: &str, a: &Value) -> Result<String, String> {
        let path = a["path"]
            .as_str()
            .ok_or_else(|| tr("paramètre « path » manquant").to_string())?;
        let refresh = a["refresh"].as_bool().unwrap_or(false);
        let limit = a["limit"].as_u64().unwrap_or(MCP_LIMIT) as usize;
        let mut q = Query {
            depth: a["depth"].as_u64().unwrap_or(1).clamp(1, 6) as usize,
            min: match a["min_size"].as_str() {
                Some(s) => Some(parse_size(s).ok_or_else(|| {
                    tr("min_size : taille attendue, ex. « 500M », « 1G »").to_string()
                })?),
                None => a["min_size"].as_u64(),
            },
            limit,
            files: 0,
            on_disk: a["on_disk"].as_bool().unwrap_or(false),
        };
        let (i, n, fresh) = self.get(path, refresh)?;
        self.scans[i].tree.on_disk = q.on_disk;
        let s = &self.scans[i];
        let head = summary(&s.tree, s.took, (!fresh).then(|| s.at.elapsed()));
        Ok(match name {
            "scan" => {
                q.min.get_or_insert(s.tree.size(n) / 200);
                head + &report(&s.tree, n, &q)
            }
            "children" => head + &report(&s.tree, n, &q),
            "largest_files" => head + &largest_files(&s.tree, n, limit),
            "inaccessible" => head + &inaccessible(&s.tree, n),
            _ => return Err(trf("outil inconnu : {}", &[&name])),
        })
    }
}

fn tools() -> Value {
    let path =
        json!({"type": "string", "description": "Lecteur (« C: ») ou dossier (« C:\\tmp »)"});
    let refresh = json!({"type": "boolean", "description": "Rescanner au lieu d'utiliser le scan en mémoire"});
    let on_disk = json!({"type": "boolean", "description": "Taille sur le disque (compression, fichiers creux, OneDrive en ligne) au lieu de la taille des fichiers"});
    let min = json!({"type": "string", "description": "Taille minimale d'une ligne, ex. « 500M », « 1G »"});
    json!([
        {
            "name": "scan",
            "description": "Analyse l'espace occupé par un lecteur ou un dossier et le garde en mémoire (lecteur entier : ~15-40 s sur SSD, plusieurs minutes sur disque dur ; dossier : souvent < 1 s). Renvoie le total et les plus gros sous-dossiers. Les jonctions et liens symboliques ne sont pas suivis. Les appels suivants (children, largest_files, inaccessible) sur ce chemin ou en dessous répondent instantanément depuis ce scan.",
            "inputSchema": {"type": "object", "properties": {"path": path, "depth": {"type": "integer", "description": "Niveaux affichés (défaut 1, max 6)"}, "refresh": refresh, "on_disk": on_disk}, "required": ["path"]}
        },
        {
            "name": "children",
            "description": "Sous-dossiers (et fichiers de 256 Mo et plus) d'un dossier, du plus gros au plus petit, avec leur part du parent. « [fichiers posés directement ici] » regroupe les petits fichiers du dossier lui-même. Utilise le scan en mémoire qui contient ce chemin, sinon scanne le dossier.",
            "inputSchema": {"type": "object", "properties": {"path": path, "depth": {"type": "integer", "description": "Niveaux de sous-dossiers (défaut 1, max 6)"}, "min_size": min, "limit": {"type": "integer", "description": format!("Enfants au plus par dossier (défaut {MCP_LIMIT})")}, "on_disk": on_disk, "refresh": refresh}, "required": ["path"]}
        },
        {
            "name": "largest_files",
            "description": "Plus gros fichiers sous un dossier. Seuls les fichiers de 256 Mo et plus sont connus individuellement.",
            "inputSchema": {"type": "object", "properties": {"path": path, "limit": {"type": "integer", "description": format!("Nombre de fichiers (défaut {MCP_LIMIT})")}, "on_disk": on_disk, "refresh": refresh}, "required": ["path"]}
        },
        {
            "name": "inaccessible",
            "description": "Dossiers qui n'ont pas pu être lus sous ce chemin (droits, etc.), avec la raison donnée par Windows. Leur contenu n'est pas compté dans les tailles.",
            "inputSchema": {"type": "object", "properties": {"path": path, "refresh": refresh}, "required": ["path"]}
        }
    ])
}

fn mcp() {
    let mut server = Server { scans: Vec::new() };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            let r = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "JSON invalide"}});
            let _ = writeln!(stdout, "{r}");
            let _ = stdout.flush();
            continue;
        };
        let Some(id) = msg.get("id").cloned() else {
            continue;
        }; // notification
        let method = msg["method"].as_str().unwrap_or("");
        let p = &msg["params"];
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": p["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "diskray", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Espace disque sous Windows : commencer par scan sur le lecteur ou dossier, puis children / largest_files pour descendre. Les scans restent en mémoire pour la session."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = p["name"].as_str().unwrap_or("");
                let (text, err) = match server.call(name, &p["arguments"]) {
                    Ok(t) => (t, false),
                    Err(e) => (e, true),
                };
                Ok(json!({"content": [{"type": "text", "text": text}], "isError": err}))
            }
            _ => Err(json!({"code": -32601, "message": format!("méthode inconnue : {method}")})),
        };
        let r = match result {
            Ok(v) => json!({"jsonrpc": "2.0", "id": id, "result": v}),
            Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
        };
        let _ = writeln!(stdout, "{r}");
        let _ = stdout.flush();
    }
}
