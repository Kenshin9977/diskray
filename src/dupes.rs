//! Doublons confirmés par empreinte. Les gros fichiers de même taille sont des doublons
//! probables ; on les lit pour en être sûr :
//! 1. empreinte de trois morceaux de 1 Mio (début, milieu, fin) : sépare vite les fichiers
//!    différents ;
//! 2. SHA-256 du fichier entier pour les groupes restants.
//!
//! Les fichiers dans le cloud (OneDrive « en ligne uniquement ») ne sont pas lus : les lire
//! les téléchargerait. Un fichier illisible (verrouillé, refusé) reste « non vérifié ».

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};

const SAMPLE: usize = 1 << 20;
const CHUNK: usize = 4 << 20;
/// FILE_ATTRIBUTE_OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS.
const CLOUD: u32 = 0x1000 | 0x4_0000 | 0x40_0000;

/// Un exemplaire à vérifier.
pub struct Candidate {
    pub node: u32,
    pub path: String,
    pub size: u64,
}

/// Avancement : étape (1 : échantillons, 2 : fichiers entiers), octets lus sur le total
/// de l'étape.
#[derive(Default)]
pub struct Progress {
    pub step: AtomicU8,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

/// Résultat : groupe de chaque exemplaire confirmé identique à au moins un autre, et les
/// exemplaires qu'on n'a pas pu lire.
#[derive(Default, Clone)]
pub struct Verified {
    pub group: HashMap<u32, u32>,
    pub unread: Vec<u32>,
}

struct Sha(windows_sys::Win32::Security::Cryptography::BCRYPT_HASH_HANDLE);

impl Sha {
    fn new() -> Option<Sha> {
        use windows_sys::Win32::Security::Cryptography::{
            BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash,
        };
        let mut h = std::ptr::null_mut();
        // SAFETY : pseudo-handle d'algorithme (Windows 10), objet de hachage alloué par BCrypt.
        let st = unsafe {
            BCryptCreateHash(
                BCRYPT_SHA256_ALG_HANDLE,
                &mut h,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                0,
                0,
            )
        };
        (st == 0).then_some(Sha(h))
    }
    fn update(&mut self, b: &[u8]) {
        use windows_sys::Win32::Security::Cryptography::BCryptHashData;
        // SAFETY : tampon valide le temps de l'appel.
        unsafe { BCryptHashData(self.0, b.as_ptr(), b.len() as u32, 0) };
    }
    fn finish(self) -> [u8; 32] {
        use windows_sys::Win32::Security::Cryptography::BCryptFinishHash;
        let mut out = [0u8; 32];
        // SAFETY : sortie de 32 octets pour SHA-256 ; le handle est détruit par Drop.
        unsafe { BCryptFinishHash(self.0, out.as_mut_ptr(), 32, 0) };
        out
    }
}

impl Drop for Sha {
    fn drop(&mut self) {
        // SAFETY : handle créé par BCryptCreateHash.
        unsafe { windows_sys::Win32::Security::Cryptography::BCryptDestroyHash(self.0) };
    }
}

fn in_cloud(path: &str) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & CLOUD != 0)
}

/// Empreinte des trois morceaux (ou du fichier entier s'il est petit).
fn sample(c: &Candidate, buf: &mut [u8], prog: &Progress) -> Option<[u8; 32]> {
    let mut f = std::fs::File::open(&c.path).ok()?;
    let mut sha = Sha::new()?;
    let len = f.metadata().ok()?.len();
    if len != c.size {
        return None; // modifié depuis l'analyse
    }
    let n = SAMPLE as u64;
    for at in [0, len.saturating_sub(n) / 2, len.saturating_sub(n)] {
        f.seek(SeekFrom::Start(at)).ok()?;
        let want = n.min(len - at) as usize;
        f.read_exact(&mut buf[..want]).ok()?;
        sha.update(&buf[..want]);
        prog.done.fetch_add(want as u64, Relaxed);
    }
    Some(sha.finish())
}

/// SHA-256 du fichier entier.
fn full(c: &Candidate, buf: &mut [u8], prog: &Progress) -> Option<[u8; 32]> {
    let mut f = std::fs::File::open(&c.path).ok()?;
    let mut sha = Sha::new()?;
    let mut read = 0u64;
    loop {
        if prog.cancel.load(Relaxed) {
            return None;
        }
        let k = f.read(buf).ok()?;
        if k == 0 {
            break;
        }
        sha.update(&buf[..k]);
        read += k as u64;
        prog.done.fetch_add(k as u64, Relaxed);
    }
    (read == c.size).then(|| sha.finish())
}

/// Sépare chaque groupe selon `key` ; garde les sous-groupes d'au moins deux exemplaires.
fn split(
    groups: Vec<Vec<Candidate>>,
    unread: &mut Vec<u32>,
    mut key: impl FnMut(&Candidate) -> Option<[u8; 32]>,
    prog: &Progress,
) -> Vec<Vec<Candidate>> {
    let mut out = Vec::new();
    for g in groups {
        let mut by: HashMap<[u8; 32], Vec<Candidate>> = HashMap::new();
        for c in g {
            if prog.cancel.load(Relaxed) {
                return Vec::new();
            }
            match key(&c) {
                Some(k) => by.entry(k).or_default().push(c),
                None => unread.push(c.node),
            }
        }
        out.extend(by.into_values().filter(|v| v.len() > 1));
    }
    out
}

/// Vérifie les groupes de doublons probables (même taille). `None` si annulé.
pub fn verify(groups: Vec<Vec<Candidate>>, prog: &Progress) -> Option<Verified> {
    let mut v = Verified::default();
    let mut buf = vec![0u8; CHUNK];
    let groups: Vec<Vec<Candidate>> = groups
        .into_iter()
        .map(|g| {
            g.into_iter()
                .filter(|c| {
                    let cloud = in_cloud(&c.path);
                    if cloud {
                        v.unread.push(c.node);
                    }
                    !cloud
                })
                .collect::<Vec<_>>()
        })
        .filter(|g| g.len() > 1)
        .collect();
    let count: usize = groups.iter().map(Vec::len).sum();
    prog.step.store(1, Relaxed);
    prog.done.store(0, Relaxed);
    prog.total.store(count as u64 * 3 * SAMPLE as u64, Relaxed);
    let groups = split(groups, &mut v.unread, |c| sample(c, &mut buf, prog), prog);
    if prog.cancel.load(Relaxed) {
        return None;
    }
    prog.step.store(2, Relaxed);
    prog.done.store(0, Relaxed);
    prog.total.store(
        groups.iter().flatten().map(|c| c.size).sum::<u64>(),
        Relaxed,
    );
    let mut buf = vec![0u8; CHUNK];
    let groups = split(groups, &mut v.unread, |c| full(c, &mut buf, prog), prog);
    if prog.cancel.load(Relaxed) {
        return None;
    }
    for (gid, g) in groups.iter().enumerate() {
        for c in g {
            v.group.insert(c.node, gid as u32);
        }
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirms_only_identical() {
        let d = std::env::temp_dir().join(format!("diskray-dupes-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let size = 3 * SAMPLE + 17;
        let a: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let mut b = a.clone();
        // Même taille, même début, milieu et fin : seul le fichier entier les distingue.
        b[SAMPLE + 5] ^= 1;
        let files = [("a", &a), ("a2", &a), ("b", &b)];
        let mut g = Vec::new();
        for (i, (n, data)) in files.iter().enumerate() {
            let p = d.join(n);
            std::fs::write(&p, data).unwrap();
            g.push(Candidate {
                node: i as u32,
                path: p.to_string_lossy().into_owned(),
                size: size as u64,
            });
        }
        let v = verify(vec![g], &Progress::default()).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(v.group.get(&0), v.group.get(&1));
        assert!(v.group.contains_key(&0));
        assert!(!v.group.contains_key(&2));
    }
}
