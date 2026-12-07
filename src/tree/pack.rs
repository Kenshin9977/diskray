//! Arbre mis à plat puis compressé, pour garder en mémoire des arbres qu'on n'affiche
//! pas (4 à 5 fois plus petits).
//!
//! Champs rangés en colonnes, chaque colonne par plans d'octets (tous les octets de poids
//! faible, puis les suivants…) et les numéros de nœuds en écarts : les valeurs voisines
//! se ressemblent, ce que le compresseur exploite bien mieux qu'un nœud après l'autre.
//! La relecture vérifie tout (bornes, UTF-8) : un tampon abîmé donne `None`, jamais un
//! arbre incohérent.

use super::{Ext, ExtStat, Method, NAME_CHUNK, NAME_CHUNK_BITS, NONE, Node, Store, Tree};
use crate::squeeze;

const MAGIC: &[u8; 4] = b"DRT1";

/// Arbre compressé.
pub struct Frozen(Vec<u8>);

impl Frozen {
    /// Données compressées telles quelles (pour les enregistrer).
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Données relues ; vérifiées à la décompression (`thaw`).
    pub fn from_bytes(b: Vec<u8>) -> Frozen {
        Frozen(b)
    }

    /// Place occupée en mémoire.
    pub fn bytes(&self) -> usize {
        self.0.capacity()
    }

    /// L'arbre d'origine ; `None` si les données sont abîmées.
    pub fn thaw(&self) -> Option<Tree> {
        let raw = squeeze::decompress(squeeze::FAST, &self.0)?;
        unpack(&raw)
    }
}

impl Tree {
    /// Version compressée de l'arbre (quelques centaines de ms pour un lecteur entier).
    pub fn freeze(&self) -> Option<Frozen> {
        squeeze::compress(squeeze::FAST, &pack(self)).map(Frozen)
    }
}

fn method_code(m: Method) -> u8 {
    match m {
        Method::Mft => 0,
        Method::WalkNoAdmin => 1,
        Method::Walk => 2,
        Method::Image => 3,
        Method::ImageLive => 4,
        Method::WalkWsl => 5,
    }
}

fn method_of(c: u8) -> Option<Method> {
    Some(match c {
        0 => Method::Mft,
        1 => Method::WalkNoAdmin,
        2 => Method::Walk,
        3 => Method::Image,
        4 => Method::ImageLive,
        5 => Method::WalkWsl,
        _ => return None,
    })
}

/// Écrit une colonne par plans d'octets.
fn put_col<const W: usize>(out: &mut Vec<u8>, vals: &[[u8; W]]) {
    for b in 0..W {
        out.extend(vals.iter().map(|v| v[b]));
    }
}

fn pack(t: &Tree) -> Vec<u8> {
    let n = t.store.len();
    let mut out = Vec::with_capacity(n * 48 + 1024);
    out.extend(MAGIC);
    out.extend((n as u32).to_le_bytes());
    out.extend(t.dirs.to_le_bytes());
    out.extend([
        u8::from(t.on_disk),
        method_code(t.method),
        u8::from(t.multi),
    ]);
    out.extend((t.ext_names.len() as u32).to_le_bytes());
    for e in &t.ext_names {
        out.extend(e);
    }
    out.extend((t.exts.len() as u32).to_le_bytes());
    for (e, s) in &t.exts {
        out.extend(e);
        out.extend(s.size.to_le_bytes());
        out.extend(s.alloc.to_le_bytes());
        out.extend(s.files.to_le_bytes());
    }
    out.extend((t.denied.len() as u32).to_le_bytes());
    for &(node, code) in &t.denied {
        out.extend(node.to_le_bytes());
        out.extend(code.to_le_bytes());
    }
    out.extend((t.store.names.len() as u32).to_le_bytes());
    for c in &t.store.names {
        out.extend((c.len() as u32).to_le_bytes());
        out.extend(c.as_bytes());
    }
    let nodes = || (0..n as u32).map(|i| (i, t.store.get(i)));
    let col8 = |f: &dyn Fn(u32, &Node) -> u64| -> Vec<[u8; 8]> {
        nodes().map(|(i, x)| f(i, x).to_le_bytes()).collect()
    };
    let col4 = |f: &dyn Fn(u32, &Node) -> u32| -> Vec<[u8; 4]> {
        nodes().map(|(i, x)| f(i, x).to_le_bytes()).collect()
    };
    put_col(&mut out, &col8(&|_, x| x.size));
    put_col(&mut out, &col8(&|_, x| x.alloc));
    put_col(&mut out, &col4(&|i, x| i.wrapping_sub(x.parent)));
    put_col(&mut out, &col4(&|i, x| x.first.wrapping_sub(i)));
    put_col(&mut out, &col4(&|_, x| x.count));
    let mut prev = 0u32;
    let offs: Vec<[u8; 4]> = nodes()
        .map(|(_, x)| {
            let d = x.name_off.wrapping_sub(prev);
            prev = x.name_off;
            d.to_le_bytes()
        })
        .collect();
    put_col(&mut out, &offs);
    put_col(&mut out, &col4(&|_, x| x.files));
    put_col(&mut out, &col4(&|_, x| x.mtime));
    put_col(&mut out, &col4(&|_, x| x.own_mtime));
    let lens: Vec<[u8; 2]> = nodes().map(|(_, x)| x.name_len.to_le_bytes()).collect();
    put_col(&mut out, &lens);
    out.extend(nodes().map(|(_, x)| u8::from(x.is_file)));
    out.extend(nodes().map(|(_, x)| x.own_ext));
    out
}

/// Lecture bornée d'un tampon.
struct Rd<'a>(&'a [u8]);

impl<'a> Rd<'a> {
    fn take(&mut self, k: usize) -> Option<&'a [u8]> {
        if k > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(k);
        self.0 = b;
        Some(a)
    }
    fn arr<const W: usize>(&mut self) -> Option<[u8; W]> {
        self.take(W)?.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.arr::<1>()?[0])
    }
    fn u32(&mut self) -> Option<u32> {
        self.arr().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.arr().map(u64::from_le_bytes)
    }
    /// Nombre d'éléments de `w` octets annoncé, refusé s'il dépasse le reste du tampon.
    fn count(&mut self, w: usize) -> Option<usize> {
        let k = self.u32()? as usize;
        (k.checked_mul(w)? <= self.0.len()).then_some(k)
    }
    /// Colonne de `n` valeurs écrite par `put_col`.
    fn col<const W: usize>(&mut self, n: usize) -> Option<Vec<[u8; W]>> {
        let b = self.take(n.checked_mul(W)?)?;
        Some(
            (0..n)
                .map(|i| std::array::from_fn(|k| b[k * n + i]))
                .collect(),
        )
    }
}

fn unpack(b: &[u8]) -> Option<Tree> {
    let mut r = Rd(b);
    if r.take(4)? != MAGIC {
        return None;
    }
    let n = r.u32()? as usize;
    if n == 0 || n >= super::FILES_BIT as usize {
        return None;
    }
    let dirs = r.u64()?;
    let on_disk = r.u8()? != 0;
    let method = method_of(r.u8()?)?;
    let multi = r.u8()? != 0;
    let k = r.count(8)?;
    if k == 0 || k > 256 {
        return None;
    }
    let ext_names: Vec<Ext> = (0..k).map(|_| r.arr()).collect::<Option<_>>()?;
    let k = r.count(32)?;
    let exts: Vec<(Ext, ExtStat)> = (0..k)
        .map(|_| {
            Some((
                r.arr()?,
                ExtStat {
                    size: r.u64()?,
                    alloc: r.u64()?,
                    files: r.u64()?,
                },
            ))
        })
        .collect::<Option<_>>()?;
    let k = r.count(8)?;
    let denied: Vec<(u32, u32)> = (0..k)
        .map(|_| Some((r.u32()?, r.u32()?)))
        .collect::<Option<_>>()?;
    if denied.iter().any(|&(d, _)| d as usize >= n) {
        return None;
    }
    let k = r.count(4)?;
    let mut names = Vec::with_capacity(k);
    for _ in 0..k {
        let len = r.u32()? as usize;
        if len > NAME_CHUNK {
            return None;
        }
        names.push(String::from_utf8(r.take(len)?.to_vec()).ok()?);
    }
    let size = r.col::<8>(n)?;
    let alloc = r.col::<8>(n)?;
    let parent = r.col::<4>(n)?;
    let first = r.col::<4>(n)?;
    let count = r.col::<4>(n)?;
    let off = r.col::<4>(n)?;
    let files = r.col::<4>(n)?;
    let mtime = r.col::<4>(n)?;
    let own_mtime = r.col::<4>(n)?;
    let name_len = r.col::<2>(n)?;
    let is_file = r.take(n)?;
    let own_ext = r.take(n)?;
    if !r.0.is_empty() {
        return None;
    }
    let mut store = Store {
        nodes: Vec::new(),
        names,
    };
    let mut prev = 0u32;
    for i in 0..n {
        let id = i as u32;
        let p = id.wrapping_sub(u32::from_le_bytes(parent[i]));
        let f = u32::from_le_bytes(first[i]).wrapping_add(id);
        let c = u32::from_le_bytes(count[i]);
        let o = u32::from_le_bytes(off[i]).wrapping_add(prev);
        prev = o;
        let len = u16::from_le_bytes(name_len[i]);
        // Racine sans parent, les autres avec ; enfants et nom dans les bornes.
        let p_ok = if i == 0 { p == NONE } else { (p as usize) < n };
        let kids_ok = (f as usize).checked_add(c as usize).is_some_and(|e| e <= n);
        let chunk = store.names.get((o >> NAME_CHUNK_BITS) as usize)?;
        let start = o as usize & (NAME_CHUNK - 1);
        let name_ok = chunk.get(start..start + usize::from(len)).is_some();
        if !p_ok || !kids_ok || !name_ok || is_file[i] > 1 {
            return None;
        }
        if usize::from(own_ext[i]) >= ext_names.len() {
            return None;
        }
        store.push(Node {
            size: u64::from_le_bytes(size[i]),
            alloc: u64::from_le_bytes(alloc[i]),
            parent: p,
            first: f,
            count: c,
            name_off: o,
            files: u32::from_le_bytes(files[i]),
            mtime: u32::from_le_bytes(mtime[i]),
            own_mtime: u32::from_le_bytes(own_mtime[i]),
            name_len: len,
            is_file: is_file[i] == 1,
            own_ext: own_ext[i],
        });
    }
    store.shrink();
    Some(Tree {
        store,
        dirs,
        denied,
        on_disk,
        method,
        exts,
        ext_names,
        multi,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{Builder, Own};
    use super::*;

    #[test]
    fn freeze_and_thaw() {
        let mut b = Builder::new(r"C:\racine");
        let own = |s| Own {
            size: s,
            alloc: s,
            files: 1,
            mtime: 7,
            ..Own::default()
        };
        let d = b.push_children(0, ["été", "b"], [("gros.iso", 1 << 30, 1 << 30, 9)], own(5));
        b.push_children(d.start, ["x"], None::<(&str, u64, u64, u32)>, own(3));
        b.deny(d.start + 1, 5);
        let mut t = b.finish(Method::WalkNoAdmin);
        t.rename(2, "renommé");
        let u = t.freeze().unwrap().thaw().unwrap();
        assert_eq!(u.len(), t.len());
        assert_eq!(u.denied, t.denied);
        assert_eq!(u.method, t.method);
        for id in 0..t.len() as u32 {
            assert_eq!(u.path(id), t.path(id));
            assert_eq!(u.totals(id), t.totals(id));
            assert_eq!(u.mtime(id), t.mtime(id));
            assert_eq!(u.kind(id), t.kind(id));
            assert_eq!(u.children(id), t.children(id));
        }
        // Un tampon tronqué ou abîmé est refusé.
        let raw = pack(&t);
        assert!(unpack(&raw[..raw.len() - 1]).is_none());
        let mut bad = raw.clone();
        bad[4] = 0xff;
        assert!(unpack(&bad).is_none());
    }
}
