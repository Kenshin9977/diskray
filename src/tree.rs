//! Arbre compact : nœuds (dossiers et gros fichiers) rangés à plat, enfants
//! contigus, noms dans de grands blocs de texte.
//!
//! Stockage par blocs de taille fixe : rien n'est jamais recopié en grandissant
//! (un Vec qui double garde brièvement l'ancien et le nouveau tableau en RAM).
//!
//! Les petits fichiers d'un dossier ne sont pas des nœuds : ils apparaissent
//! comme un enfant **virtuel** « [fichiers] » (identifiant = dossier | FILES_BIT)
//! dont la taille = taille du dossier − somme des enfants réels.

use crate::i18n::tr;
use std::collections::HashMap;
use std::ops::Range;

mod pack;
pub use pack::Frozen;

pub const NONE: u32 = u32::MAX;
pub const FILES_BIT: u32 = 1 << 31;

const NODE_CHUNK_BITS: u32 = 16; // 65 536 nœuds (2,6 Mo) par bloc
const NODE_CHUNK: usize = 1 << NODE_CHUNK_BITS;
const NAME_CHUNK_BITS: u32 = 22; // 4 Mo de noms par bloc
const NAME_CHUNK: usize = 1 << NAME_CHUNK_BITS;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Dir,
    /// Les petits fichiers posés directement dans un dossier (agrégés, virtuel).
    Files,
    /// Un gros fichier gardé individuellement.
    File,
}

/// Comment le scan s'est fait : lecture de la MFT, ou parcours (et pourquoi).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Mft,
    /// Lecteur entier sans droits admin : la MFT aurait été bien plus rapide.
    WalkNoAdmin,
    /// Dossier, ou volume non NTFS : parcours normal.
    Walk,
    /// Image disque (.vhdx, ext4) lue directement.
    Image,
    /// Image d'une distribution WSL lue pendant qu'elle tourne : les toutes
    /// dernières écritures, encore en mémoire dans WSL, peuvent manquer.
    ImageLive,
    /// Distribution WSL en marche : son disque est verrouillé, parcours par le
    /// partage réseau `\\wsl.localhost` (lent).
    WalkWsl,
}

impl Method {
    /// Lu dans une image disque : lecture seule.
    pub fn is_image(self) -> bool {
        matches!(self, Method::Image | Method::ImageLive)
    }

    /// Mention courte (barre d'état, résumé du CLI). Sans droits admin, le gain
    /// attendu dépend du disque : c'est à l'appelant de l'indiquer.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Method::Mft => Some(tr("lecture directe de la MFT")),
            Method::Image => Some(tr("lecture directe de l'image disque (ext4)")),
            Method::ImageLive => Some(tr("image disque de WSL (en marche)")),
            Method::WalkWsl => Some(tr("mode lent : partage réseau de WSL")),
            Method::Walk | Method::WalkNoAdmin => None,
        }
    }

    /// Ce que la méthode implique pour les résultats.
    pub fn explanation(self) -> Option<&'static str> {
        match self {
            Method::Mft => Some(tr(
                "Lancé en admin : la table du disque a été lue d'un bloc. Les liens physiques ne sont comptés qu'une fois.",
            )),
            Method::Image => Some(tr(
                "Image disque en lecture seule : la suppression est désactivée.",
            )),
            Method::ImageLive => Some(tr(
                "WSL tourne : son disque a été lu directement, mais les toutes dernières écritures, encore en mémoire dans WSL, peuvent manquer.",
            )),
            Method::WalkWsl => Some(tr(
                "Mode lent : WSL verrouille son disque ext4.vhdx, l'analyse passe donc par son partage réseau. Elle est plus lente et ne lit pas les dossiers réservés à root.\nArrêtez WSL (wsl --shutdown) pour que diskray lise directement le disque, en entier.",
            )),
            Method::WalkNoAdmin => Some(tr(
                "Sans droits admin, diskray parcourt les dossiers un par un. En admin, il lit directement la table du disque (MFT), et plus aucun dossier n'est inaccessible.",
            )),
            Method::Walk => None,
        }
    }
}

#[derive(Clone, Copy)]
#[repr(C, packed(4))]
struct Node {
    size: u64,
    alloc: u64,
    parent: u32,
    first: u32,
    count: u32,
    name_off: u32,
    files: u32,
    /// Dernière modification (secondes Unix, 0 si inconnue) : celle du fichier, ou
    /// la plus récente de tout ce que contient le dossier.
    mtime: u32,
    /// Dossier : la plus récente de ses petits fichiers (« [fichiers] »).
    own_mtime: u32,
    name_len: u16,
    /// `FILE`, `GONE`.
    flags: u8,
    /// Dossier : extension qui pèse le plus parmi ses petits fichiers (indice dans
    /// `Tree::ext_names`, 0 si inconnue). Loge dans le remplissage : 48 octets.
    own_ext: u8,
}

const _: () = assert!(size_of::<Node>() == 48);

/// `Node::flags` : un gros fichier (sinon un dossier).
const FILE: u8 = 1;
/// `Node::flags` : retiré de l'arbre (supprimé sur le disque, ou exclu des analyses). Il
/// reste à sa place, à zéro, mais n'est plus parcouru : un dossier retiré n'est pas vide.
const GONE: u8 = 2;

impl Node {
    fn new_dir(parent: u32, Name(name_off, name_len): Name) -> Node {
        Node {
            size: 0,
            alloc: 0,
            parent,
            first: 0,
            count: 0,
            name_off,
            files: 0,
            mtime: 0,
            own_mtime: 0,
            name_len,
            flags: 0,
            own_ext: 0,
        }
    }
    fn new_file(
        parent: u32,
        Name(name_off, name_len): Name,
        size: u64,
        alloc: u64,
        mtime: u32,
    ) -> Node {
        Node {
            size,
            alloc,
            parent,
            first: 0,
            count: 0,
            name_off,
            files: 1,
            mtime,
            own_mtime: 0,
            name_len,
            flags: FILE,
            own_ext: 0,
        }
    }
    fn is_file(&self) -> bool {
        self.flags & FILE != 0
    }
    fn is_gone(&self) -> bool {
        self.flags & GONE != 0
    }
    fn add(&mut self, size: u64, alloc: u64, files: u32) {
        self.size += size;
        self.alloc += alloc;
        self.files += files;
    }
}

/// Nom déjà rangé dans l'arbre (position dans les blocs de noms, longueur).
#[derive(Clone, Copy, Debug)]
pub struct Name(u32, u16);

/// Ce qui peut servir de nom à un nœud : un texte, ou un nom déjà rangé.
pub trait IntoName {
    fn into_name(self, b: &mut Builder) -> Name;
}
impl IntoName for Name {
    fn into_name(self, _: &mut Builder) -> Name {
        self
    }
}
impl IntoName for &str {
    fn into_name(self, b: &mut Builder) -> Name {
        b.name(self)
    }
}
impl IntoName for String {
    fn into_name(self, b: &mut Builder) -> Name {
        b.name(&self)
    }
}

/// Nœuds et noms en blocs fixes.
#[derive(Default, Clone)]
struct Store {
    nodes: Vec<Vec<Node>>,
    names: Vec<String>,
}

impl Store {
    fn len(&self) -> usize {
        self.nodes.len().saturating_sub(1) * NODE_CHUNK + self.nodes.last().map_or(0, Vec::len)
    }
    fn push(&mut self, n: Node) {
        match self.nodes.last_mut() {
            Some(c) if c.len() < NODE_CHUNK => c.push(n),
            _ => {
                let mut c = Vec::with_capacity(NODE_CHUNK);
                c.push(n);
                self.nodes.push(c);
            }
        }
    }
    #[inline]
    fn get(&self, i: u32) -> &Node {
        &self.nodes[(i >> NODE_CHUNK_BITS) as usize][i as usize & (NODE_CHUNK - 1)]
    }
    #[inline]
    fn get_mut(&mut self, i: u32) -> &mut Node {
        &mut self.nodes[(i >> NODE_CHUNK_BITS) as usize][i as usize & (NODE_CHUNK - 1)]
    }
    fn push_name(&mut self, s: &str) -> Name {
        let mut len = s.len().min(u16::MAX as usize);
        while !s.is_char_boundary(len) {
            len -= 1;
        }
        if self.names.last().is_none_or(|c| c.len() + len > NAME_CHUNK) {
            self.names.push(String::with_capacity(NAME_CHUNK.max(len)));
        }
        let ci = self.names.len() - 1;
        let c = &mut self.names[ci];
        let off = ((ci as u32) << NAME_CHUNK_BITS) | c.len() as u32;
        c.push_str(&s[..len]);
        Name(off, len as u16)
    }
    fn name(&self, off: u32, len: u16) -> &str {
        let c = &self.names[(off >> NAME_CHUNK_BITS) as usize];
        let o = off as usize & (NAME_CHUNK - 1);
        &c[o..o + len as usize]
    }
    fn shrink(&mut self) {
        if let Some(c) = self.nodes.last_mut() {
            c.shrink_to_fit();
        }
        if let Some(c) = self.names.last_mut() {
            c.shrink_to_fit();
        }
    }
    fn bytes(&self) -> usize {
        self.nodes
            .iter()
            .map(|c| c.capacity() * size_of::<Node>())
            .sum::<usize>()
            + self.names.iter().map(String::capacity).sum::<usize>()
    }
}

/// Extension de fichier en ASCII minuscule, complétée par des zéros ; `NO_EXT` : aucune
/// (pas de point, fichier « .caché », extension de plus de 8 caractères ou non ASCII).
pub type Ext = [u8; 8];
pub const NO_EXT: Ext = [0; 8];

/// Extension d'un nom UTF-16. Seuls les 10 derniers caractères comptent : on peut
/// ne passer que la fin du nom.
pub fn ext_key(name: &[u16]) -> Ext {
    let Some(dot) = name.iter().rposition(|&c| c == u16::from(b'.')) else {
        return NO_EXT;
    };
    let e = &name[dot + 1..];
    if dot == 0 || e.is_empty() || e.len() > 8 {
        return NO_EXT;
    }
    let mut out = NO_EXT;
    for (o, &c) in out.iter_mut().zip(e) {
        match u8::try_from(c) {
            Ok(b) if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' => {
                *o = b.to_ascii_lowercase();
            }
            _ => return NO_EXT,
        }
    }
    out
}

/// Extension d'un nom en octets (UTF-8, ext4).
pub fn ext_key_bytes(name: &[u8]) -> Ext {
    let tail = &name[name.len().saturating_sub(10)..];
    // Un octet UTF-8 non ASCII (> 127) est refusé comme non alphanumérique.
    let w: Vec<u16> = tail.iter().map(|&b| u16::from(b)).collect();
    ext_key(&w)
}

pub fn ext_str(e: &Ext) -> &str {
    let n = e.iter().position(|&b| b == 0).unwrap_or(e.len());
    std::str::from_utf8(&e[..n]).unwrap_or("")
}

/// Cumul par extension.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct ExtStat {
    pub size: u64,
    pub alloc: u64,
    pub files: u64,
}

/// Cumul par extension pour un dossier : peu d'extensions, recherche linéaire.
#[derive(Default)]
pub struct Tally(Vec<(Ext, ExtStat)>);

impl Tally {
    pub fn add(&mut self, ext: Ext, size: u64, alloc: u64) {
        let i = match self.0.iter().position(|e| e.0 == ext) {
            Some(i) => i,
            None => {
                self.0.push((ext, ExtStat::default()));
                self.0.len() - 1
            }
        };
        let s = &mut self.0[i].1;
        s.size += size;
        s.alloc += alloc;
        s.files += 1;
    }
}

/// Totaux des petits fichiers posés directement dans un dossier.
#[derive(Clone, Copy, Default, Debug)]
pub struct Own {
    pub size: u64,
    pub alloc: u64,
    pub files: u32,
    /// La plus récente modification (secondes Unix, 0 si inconnue).
    pub mtime: u32,
    /// Extension majoritaire en octets (vote de Boyer-Moore pondéré : exacte si une
    /// extension pèse plus de la moitié, approchée sinon).
    pub ext: Ext,
    weight: u64,
}

impl Own {
    pub fn add(&mut self, size: u64, alloc: u64, mtime: u32, ext: Ext) {
        self.size += size;
        self.alloc += alloc;
        self.files += 1;
        self.mtime = self.mtime.max(mtime);
        if ext == self.ext {
            self.weight += size;
        } else if self.weight >= size {
            self.weight -= size;
        } else {
            self.ext = ext;
            self.weight = size - self.weight;
        }
    }
}

/// Date Windows (centaines de ns depuis 1601) en secondes Unix ; 0 avant 1970.
pub fn unix_time(filetime: i64) -> u32 {
    const EPOCH: i64 = 11_644_473_600;
    (filetime / 10_000_000 - EPOCH).clamp(0, i64::from(u32::MAX)) as u32
}

/// Construction de l'arbre pendant un scan, commune aux trois moteurs (parcours,
/// MFT, ext4) : la racine d'abord, puis les enfants de chaque dossier réservés
/// d'un bloc. Un enfant a donc toujours un indice plus grand que son parent.
pub struct Builder {
    store: Store,
    denied: Vec<(u32, u32)>,
    exts: HashMap<Ext, ExtStat>,
    ext_ids: HashMap<Ext, u8>,
    ext_names: Vec<Ext>,
}

/// Indice d'une extension dans `names` (créé au besoin) ; 0 si aucune ou plus de place.
fn intern(names: &mut Vec<Ext>, ids: &mut HashMap<Ext, u8>, e: Ext) -> u8 {
    if e == NO_EXT {
        return 0;
    }
    if let Some(&i) = ids.get(&e) {
        return i;
    }
    if names.len() > usize::from(u8::MAX) {
        return 0;
    }
    let i = names.len() as u8;
    names.push(e);
    ids.insert(e, i);
    i
}

impl Builder {
    /// Arbre réduit à sa racine (nœud 0), nommée `root_name`.
    pub fn new(root_name: &str) -> Builder {
        let mut store = Store::default();
        let nm = store.push_name(root_name);
        store.push(Node::new_dir(NONE, nm));
        Builder {
            store,
            denied: Vec::new(),
            exts: HashMap::new(),
            ext_ids: HashMap::new(),
            ext_names: vec![NO_EXT],
        }
    }

    /// Ajoute aux totaux par extension (tous les fichiers, petits et gros).
    pub fn add_exts(&mut self, t: &Tally) {
        for &(e, s) in &t.0 {
            self.add_ext(e, s);
        }
    }

    pub fn add_ext(&mut self, e: Ext, s: ExtStat) {
        let x = self.exts.entry(e).or_default();
        x.size += s.size;
        x.alloc += s.alloc;
        x.files += s.files;
    }

    /// Range un nom à l'avance (quand le nœud sera créé plus tard).
    pub fn name(&mut self, s: &str) -> Name {
        self.store.push_name(s)
    }

    /// Ajoute les enfants de `parent` (une seule fois par dossier) : sous-dossiers,
    /// puis gros fichiers (nom, taille, taille sur disque, date), et ses petits fichiers.
    /// Renvoie les indices des sous-dossiers, dans l'ordre donné.
    pub fn push_children<D: IntoName, B: IntoName>(
        &mut self,
        parent: u32,
        dirs: impl IntoIterator<Item = D>,
        bigs: impl IntoIterator<Item = (B, u64, u64, u32)>,
        own: Own,
    ) -> Range<u32> {
        let first = self.store.len() as u32;
        for d in dirs {
            let nm = d.into_name(self);
            self.store.push(Node::new_dir(parent, nm));
        }
        let dirs_end = self.store.len() as u32;
        for (b, size, alloc, mtime) in bigs {
            let nm = b.into_name(self);
            self.store
                .push(Node::new_file(parent, nm, size, alloc, mtime));
        }
        let count = self.store.len() as u32 - first;
        let ext = intern(&mut self.ext_names, &mut self.ext_ids, own.ext);
        let me = self.store.get_mut(parent);
        me.first = first;
        me.count = count;
        me.add(own.size, own.alloc, own.files);
        me.own_mtime = own.mtime;
        me.mtime = own.mtime;
        me.own_ext = ext;
        first..dirs_end
    }

    /// Dossier `node` illisible (code d'erreur Windows).
    pub fn deny(&mut self, node: u32, code: u32) {
        self.denied.push((node, code));
    }

    /// Cumule tailles et dates de bas en haut : un parcours à l'envers suffit.
    pub fn finish(self, method: Method) -> Tree {
        let Builder {
            mut store,
            denied,
            exts,
            ext_names,
            ..
        } = self;
        let mut exts: Vec<(Ext, ExtStat)> = exts.into_iter().collect();
        exts.sort_unstable_by_key(|e| std::cmp::Reverse(e.1.size));
        let len = store.len() as u32;
        let mut dirs = 0u64;
        for i in (0..len).rev() {
            let n = *store.get(i);
            if !n.is_file() {
                dirs += 1;
            }
            if i > 0 {
                let p = store.get_mut(n.parent);
                p.add(n.size, n.alloc, n.files);
                if n.mtime > { p.mtime } {
                    p.mtime = n.mtime;
                }
            }
        }
        store.shrink();
        Tree {
            store,
            dirs,
            denied,
            on_disk: false,
            method,
            exts,
            ext_names,
            multi: false,
        }
    }
}

#[derive(Clone)]
pub struct Tree {
    store: Store,
    pub dirs: u64,
    /// (nœud, code d'erreur Windows) des dossiers impossibles à lire.
    pub denied: Vec<(u32, u32)>,
    /// Affiche la taille sur disque au lieu de la taille des fichiers.
    pub on_disk: bool,
    pub method: Method,
    /// Totaux par extension sur tout le scan, du plus lourd au plus léger.
    pub exts: Vec<(Ext, ExtStat)>,
    ext_names: Vec<Ext>,
    /// Plusieurs lecteurs : la racine est un nom d'affichage, absent des chemins.
    pub multi: bool,
}

impl Tree {
    /// Réunit les arbres de plusieurs lecteurs sous une racine `name`.
    pub fn combine(name: &str, parts: Vec<Tree>) -> Tree {
        let mut b = Builder::new(name);
        let names: Vec<String> = parts.iter().map(|t| t.name(0).to_string()).collect();
        b.push_children(0, names, None::<(&str, u64, u64, u32)>, Own::default());
        for t in &parts {
            for &(e, st) in &t.exts {
                b.add_ext(e, st);
            }
        }
        let method = if parts.iter().all(|t| t.method == Method::Mft) {
            Method::Mft
        } else if parts.iter().any(|t| t.method == Method::WalkNoAdmin) {
            Method::WalkNoAdmin
        } else {
            Method::Walk
        };
        let mut tree = b.finish(method);
        tree.multi = true;
        for (i, t) in parts.into_iter().enumerate() {
            tree.graft(1 + i as u32, t);
        }
        tree
    }

    /// Nombre de nœuds réels (dossiers et gros fichiers), y compris ceux détachés
    /// par un rafraîchissement.
    pub fn len(&self) -> usize {
        self.store.len()
    }

    pub fn is_empty(&self) -> bool {
        self.store.len() == 0
    }

    /// Extension d'un gros fichier, ou extension majoritaire de « [fichiers] ».
    pub fn ext(&self, id: u32) -> Option<Ext> {
        let e = match self.kind(id) {
            Kind::Dir => NO_EXT,
            Kind::Files => self
                .ext_names
                .get(usize::from(self.n(id).own_ext))
                .copied()
                .unwrap_or(NO_EXT),
            Kind::File => {
                let w: Vec<u16> = self.name(id).encode_utf16().collect();
                ext_key(&w)
            }
        };
        (e != NO_EXT).then_some(e)
    }

    /// Remet un élément retiré par `remove` (restauré depuis la Corbeille).
    pub fn restore(&mut self, id: u32, (size, alloc, files): (u64, u64, u32)) {
        self.store.get_mut(id).flags &= !GONE;
        let mut p = id;
        while p != NONE {
            let m = self.store.get_mut(p);
            m.size = { m.size } + size;
            m.alloc = { m.alloc } + alloc;
            m.files += files;
            p = m.parent;
        }
    }

    /// (taille, sur disque, fichiers) d'un nœud réel, à garder pour `restore`.
    pub fn totals(&self, id: u32) -> (u64, u64, u32) {
        let n = self.n(id);
        ({ n.size }, { n.alloc }, n.files)
    }

    /// Remplace le contenu du dossier `at` par `sub` (le même dossier, rescanné) :
    /// nouveaux nœuds ajoutés à la fin, anciens détachés, totaux et dates des
    /// ancêtres corrigés. Les totaux par extension ne sont pas mis à jour.
    pub fn graft(&mut self, at: u32, sub: Tree) {
        if self.kind(at) != Kind::Dir {
            return;
        }
        let mut old_dirs = 0u64;
        let mut stack = vec![at];
        while let Some(d) = stack.pop() {
            old_dirs += 1;
            for c in self.children(d) {
                if !self.n(c).is_file() {
                    stack.push(c);
                }
            }
        }
        let denied = std::mem::take(&mut self.denied);
        self.denied = denied
            .into_iter()
            .filter(|&(n, _)| !self.is_ancestor(at, n))
            .collect();

        let mut ids: HashMap<Ext, u8> = self
            .ext_names
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, e)| (*e, i as u8))
            .collect();
        let mut ext_of = |names: &mut Vec<Ext>, i: u8| {
            let e = sub.ext_names.get(usize::from(i)).copied().unwrap_or(NO_EXT);
            intern(names, &mut ids, e)
        };
        let base = self.store.len() as u32;
        let map = |i: u32| if i == 0 { at } else { base + i - 1 };
        for i in 1..sub.store.len() as u32 {
            let s = *sub.store.get(i);
            let nm = self.store.push_name(sub.name(i));
            let mut n = s;
            n.parent = map(s.parent);
            if s.count > 0 {
                n.first = map(s.first);
            }
            n.name_off = nm.0;
            n.name_len = nm.1;
            n.own_ext = ext_of(&mut self.ext_names, s.own_ext);
            self.store.push(n);
        }
        let r = *sub.store.get(0);
        let old = *self.store.get(at);
        let own_ext = ext_of(&mut self.ext_names, r.own_ext);
        {
            let m = self.store.get_mut(at);
            m.first = if r.count > 0 { map(r.first) } else { 0 };
            m.count = r.count;
            m.own_mtime = r.own_mtime;
            m.own_ext = own_ext;
        }
        let mut p = at;
        while p != NONE {
            let m = self.store.get_mut(p);
            m.size = { m.size } - { old.size } + { r.size };
            m.alloc = { m.alloc } - { old.alloc } + { r.alloc };
            m.files = m.files - old.files + r.files;
            p = m.parent;
        }
        // Dates : recalculées depuis les enfants, du dossier jusqu'à la racine.
        let mut p = at;
        while p != NONE {
            let n = *self.store.get(p);
            let mut t = n.own_mtime;
            for c in n.first..n.first + n.count {
                t = t.max(self.store.get(c).mtime);
            }
            self.store.get_mut(p).mtime = t;
            p = n.parent;
        }
        self.denied
            .extend(sub.denied.iter().map(|&(n, code)| (map(n), code)));
        self.dirs = (self.dirs + sub.dirs).saturating_sub(old_dirs);
    }

    /// Met à jour le contenu direct du dossier `at` d'après `sub` (`scan::scan_shallow`) :
    /// fichiers relus, sous-dossiers disparus retirés, sous-dossiers déjà connus gardés avec
    /// tout leur contenu. Renvoie les sous-dossiers gardés (ancien numéro, nouveau numéro)
    /// et les nouveaux sous-dossiers, encore vides, à analyser en entier.
    pub fn graft_shallow(&mut self, at: u32, sub: &Tree) -> (Vec<(u32, u32)>, Vec<u32>) {
        if self.kind(at) != Kind::Dir || sub.store.len() == 0 {
            return (Vec::new(), Vec::new());
        }
        let mut olds: HashMap<String, u32> = self
            .children(at)
            .filter(|&c| !self.store.get(c).is_file() && !self.store.get(c).is_gone())
            .map(|c| (self.name(c).to_lowercase(), c))
            .collect();
        let r = *sub.store.get(0);
        let first = self.store.len() as u32;
        let (mut moved, mut fresh) = (Vec::new(), Vec::new());
        let (mut size, mut alloc, mut files) = ({ r.size }, { r.alloc }, r.files);
        for i in r.first..r.first + r.count {
            let s = *sub.store.get(i);
            let name = sub.name(i);
            let id = self.store.len() as u32;
            let old = (!s.is_file())
                .then(|| olds.remove(&name.to_lowercase()))
                .flatten();
            if let Some(o) = old {
                let mut n = *self.store.get(o);
                n.parent = at;
                size += n.size;
                alloc += n.alloc;
                files += n.files;
                self.store.push(n);
                moved.push((o, id));
            } else {
                let nm = self.store.push_name(name);
                let mut n = s;
                n.parent = at;
                n.first = 0;
                n.count = 0;
                n.name_off = nm.0;
                n.name_len = nm.1;
                n.own_ext = 0;
                self.store.push(n);
                if !s.is_file() {
                    fresh.push(id);
                }
            }
        }
        // Les enfants des sous-dossiers gardés pointent vers leur nouveau numéro.
        for &(_, id) in &moved {
            for c in self.children(id) {
                self.store.get_mut(c).parent = id;
            }
        }
        // Sous-dossiers disparus : leurs dossiers ne comptent plus.
        let mut gone_dirs = 0u64;
        let mut stack: Vec<u32> = olds.into_values().collect();
        while let Some(d) = stack.pop() {
            gone_dirs += 1;
            stack.extend(self.children(d).filter(|&c| !self.store.get(c).is_file()));
        }
        let mut ids: HashMap<Ext, u8> = self
            .ext_names
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, e)| (*e, i as u8))
            .collect();
        let e = sub
            .ext_names
            .get(usize::from(r.own_ext))
            .copied()
            .unwrap_or(NO_EXT);
        let own_ext = intern(&mut self.ext_names, &mut ids, e);
        let old = *self.store.get(at);
        {
            let m = self.store.get_mut(at);
            m.first = first;
            m.count = r.count;
            m.own_mtime = r.own_mtime;
            m.own_ext = own_ext;
            m.size = size;
            m.alloc = alloc;
            m.files = files;
        }
        let mut p = self.store.get(at).parent;
        while p != NONE {
            let m = self.store.get_mut(p);
            m.size = { m.size } - { old.size } + size;
            m.alloc = { m.alloc } - { old.alloc } + alloc;
            m.files = m.files - old.files + files;
            p = m.parent;
        }
        let mut p = at;
        while p != NONE {
            let n = *self.store.get(p);
            let mut t = n.own_mtime;
            for c in n.first..n.first + n.count {
                t = t.max(self.store.get(c).mtime);
            }
            self.store.get_mut(p).mtime = t;
            p = n.parent;
        }
        let denied = std::mem::take(&mut self.denied);
        self.denied = denied
            .into_iter()
            .filter(|&(n, _)| n != at)
            .map(|(n, c)| (moved.iter().find(|m| m.0 == n).map_or(n, |m| m.1), c))
            .filter(|&(n, _)| self.is_alive(n))
            .collect();
        self.denied.extend(
            sub.denied
                .iter()
                .filter(|d| d.0 == 0)
                .map(|&(_, c)| (at, c)),
        );
        self.dirs = (self.dirs + fresh.len() as u64).saturating_sub(gone_dirs);
        (moved, fresh)
    }

    /// Le nœud fait-il encore partie de l'arbre ? Un rafraîchissement laisse l'ancien
    /// contenu en place, détaché : ses numéros ne désignent plus rien.
    pub fn is_alive(&self, id: u32) -> bool {
        let mut x = id & !FILES_BIT;
        if id == NONE || x as usize >= self.store.len() {
            return false;
        }
        while x != 0 {
            let p = self.store.get(x).parent;
            if p == NONE || self.store.get(x).is_gone() || !self.children(p).contains(&x) {
                return false;
            }
            x = p;
        }
        true
    }
    #[inline]
    fn n(&self, id: u32) -> &Node {
        self.store.get(id & !FILES_BIT)
    }

    pub fn is_virtual(id: u32) -> bool {
        id != NONE && id & FILES_BIT != 0
    }

    /// (taille, sur disque, fichiers) des petits fichiers posés dans le dossier `d`.
    fn own(&self, d: u32) -> (u64, u64, u64) {
        let n = self.n(d);
        let (mut s, mut a, mut f) = ({ n.size }, { n.alloc }, u64::from(n.files));
        for c in n.first..n.first + n.count {
            let k = self.store.get(c);
            s = s.saturating_sub(k.size);
            a = a.saturating_sub(k.alloc);
            f = f.saturating_sub(u64::from(k.files));
        }
        (s, a, f)
    }

    /// Taille affichée (selon le mode).
    pub fn size(&self, id: u32) -> u64 {
        if self.on_disk {
            self.alloc_size(id)
        } else {
            self.logical(id)
        }
    }
    pub fn logical(&self, id: u32) -> u64 {
        if Self::is_virtual(id) {
            self.own(id).0
        } else {
            self.n(id).size
        }
    }
    pub fn alloc_size(&self, id: u32) -> u64 {
        if Self::is_virtual(id) {
            self.own(id).1
        } else {
            self.n(id).alloc
        }
    }
    pub fn files(&self, id: u32) -> u64 {
        if Self::is_virtual(id) {
            self.own(id).2
        } else {
            u64::from(self.n(id).files)
        }
    }

    /// Dernière modification (secondes Unix, 0 si inconnue) : pour un dossier, la plus
    /// récente de son contenu.
    pub fn mtime(&self, id: u32) -> u32 {
        let n = self.n(id);
        if Self::is_virtual(id) {
            n.own_mtime
        } else {
            n.mtime
        }
    }

    pub fn kind(&self, id: u32) -> Kind {
        if Self::is_virtual(id) {
            Kind::Files
        } else if self.n(id).is_file() {
            Kind::File
        } else {
            Kind::Dir
        }
    }

    /// Supprimable sur le disque : ni la racine, ni « [fichiers] », ni le contenu d'une image.
    pub fn can_delete(&self, id: u32) -> bool {
        id != 0 && self.kind(id) != Kind::Files && !self.method.is_image()
    }

    pub fn name(&self, id: u32) -> &str {
        if Self::is_virtual(id) {
            return tr("[fichiers]");
        }
        let n = self.n(id);
        self.store.name(n.name_off, n.name_len)
    }

    pub fn parent(&self, id: u32) -> u32 {
        if Self::is_virtual(id) {
            id & !FILES_BIT
        } else {
            self.n(id).parent
        }
    }

    /// A des enfants à afficher (sinon c'est une feuille de la treemap).
    pub fn has_kids(&self, id: u32) -> bool {
        !Self::is_virtual(id) && self.n(id).count > 0
    }

    /// Enfants non vides, du plus gros au plus petit, « [fichiers] » compris.
    pub fn kids(&self, id: u32) -> Vec<u32> {
        if !self.has_kids(id) {
            return Vec::new();
        }
        let mut v: Vec<u32> = self.children(id).filter(|&k| self.size(k) > 0).collect();
        if self.size(id | FILES_BIT) > 0 {
            v.push(id | FILES_BIT);
        }
        v.sort_unstable_by_key(|&k| std::cmp::Reverse(self.size(k)));
        v
    }

    /// Ce qu'affiche le dossier `id` quand on est dedans : ses enfants, ou, s'il n'a que
    /// des fichiers, son seul bloc « [fichiers] » (sinon la vue serait vide).
    pub fn view_kids(&self, id: u32) -> Vec<u32> {
        let v = self.kids(id);
        if v.is_empty() && !Self::is_virtual(id) && self.size(id | FILES_BIT) > 0 {
            return vec![id | FILES_BIT];
        }
        v
    }

    /// Chemin complet sur le disque (pour « [fichiers] », c'est le dossier).
    pub fn path(&self, id: u32) -> String {
        let mut i = id & !FILES_BIT;
        let mut parts = Vec::new();
        while i != NONE && !(i == 0 && self.multi) {
            parts.push(self.name(i));
            i = self.n(i).parent;
        }
        let mut s = String::new();
        for p in parts.into_iter().rev() {
            if !s.is_empty() && !s.ends_with('\\') {
                s.push('\\');
            }
            s.push_str(p);
        }
        s
    }

    /// Chaîne des ancêtres, de la racine à `id` inclus.
    pub fn ancestors(&self, mut id: u32) -> Vec<u32> {
        let mut v = Vec::new();
        while id != NONE {
            v.push(id);
            id = self.parent(id);
        }
        v.reverse();
        v
    }

    pub fn is_ancestor(&self, anc: u32, mut id: u32) -> bool {
        while id != NONE {
            if id == anc {
                return true;
            }
            id = self.parent(id);
        }
        false
    }

    /// Retire un dossier ou un gros fichier (supprimé sur le disque, ou exclu).
    pub fn remove(&mut self, id: u32) {
        if Self::is_virtual(id) || self.store.get(id).is_gone() {
            return;
        }
        let n = *self.store.get(id);
        self.store.get_mut(id).flags |= GONE;
        let mut p = id;
        while p != NONE {
            let m = self.store.get_mut(p);
            m.size = { m.size }.saturating_sub(n.size);
            m.alloc = { m.alloc }.saturating_sub(n.alloc);
            m.files = m.files.saturating_sub(n.files);
            p = m.parent;
        }
    }

    /// Types de fichiers sous `id`, du plus lourd au plus léger. Les gros fichiers sont
    /// comptés exactement ; les petits fichiers d'un dossier comptent tous pour son
    /// extension majoritaire (l'arbre ne garde pas le détail) : c'est une estimation.
    pub fn exts_under(&self, id: u32) -> Vec<(Ext, ExtStat)> {
        let mut acc: HashMap<Ext, ExtStat> = HashMap::new();
        let mut add = |e: Option<Ext>, size: u64, alloc: u64, files: u64| {
            if files == 0 {
                return;
            }
            let x = acc.entry(e.unwrap_or(NO_EXT)).or_default();
            x.size += size;
            x.alloc += alloc;
            x.files += files;
        };
        match self.kind(id) {
            Kind::File => add(self.ext(id), self.logical(id), self.alloc_size(id), 1),
            Kind::Files => {
                let (s, a, f) = self.own(id & !FILES_BIT);
                add(self.ext(id), s, a, f);
            }
            Kind::Dir => {
                let mut stack = vec![id];
                while let Some(d) = stack.pop() {
                    let (s, a, f) = self.own(d);
                    add(self.ext(d | FILES_BIT), s, a, f);
                    for c in self.children(d) {
                        if self.n(c).is_file() {
                            add(self.ext(c), self.logical(c), self.alloc_size(c), 1);
                        } else {
                            stack.push(c);
                        }
                    }
                }
            }
        }
        let mut v: Vec<(Ext, ExtStat)> = acc.into_iter().collect();
        v.sort_unstable_by_key(|e| std::cmp::Reverse(e.1.size));
        v
    }

    /// Nouveau nom d'un dossier ou d'un gros fichier (renommé sur le disque).
    pub fn rename(&mut self, id: u32, name: &str) {
        if Self::is_virtual(id) || id == 0 {
            return;
        }
        let nm = self.store.push_name(name);
        let n = self.store.get_mut(id);
        n.name_off = nm.0;
        n.name_len = nm.1;
    }

    /// Nœuds rattachés à la racine, chaque parent avant ses enfants (parcours en largeur).
    /// L'ordre des numéros ne suffit pas : une mise à jour partielle (`graft_shallow`)
    /// déplace des dossiers après leurs propres enfants.
    pub fn order(&self) -> Vec<u32> {
        let mut v = Vec::with_capacity(self.len());
        v.push(0);
        let mut k = 0;
        while let Some(&i) = v.get(k) {
            k += 1;
            v.extend(self.children(i).filter(|&c| !self.store.get(c).is_gone()));
        }
        v
    }

    /// Retiré par `remove` (supprimé, exclu).
    pub fn is_gone(&self, id: u32) -> bool {
        !Self::is_virtual(id) && self.n(id).is_gone()
    }

    /// Tous les enfants réels (dossiers et gros fichiers), même vides, sans « [fichiers] ».
    pub fn children(&self, id: u32) -> Range<u32> {
        if Self::is_virtual(id) {
            return 0..0;
        }
        let n = self.n(id);
        n.first..n.first + n.count
    }

    /// Nœud d'un chemin, sans tenir compte de la casse. `None` s'il n'est pas sous la racine.
    pub fn find(&self, path: &str) -> Option<u32> {
        if self.multi {
            return self.children(0).find_map(|c| self.find_under(c, path));
        }
        self.find_under(0, path)
    }

    fn find_under(&self, top: u32, path: &str) -> Option<u32> {
        let key = |s: &str| crate::paths::normalize(s).to_lowercase();
        let (root, p) = (key(self.name(top)), key(path));
        let rest = p.strip_prefix(root.trim_end_matches('\\'))?;
        if !rest.is_empty() && !rest.starts_with('\\') {
            return None; // « C:\abc » n'est pas sous « C:\ab »
        }
        let mut cur = top;
        for part in rest.split('\\').filter(|s| !s.is_empty()) {
            cur = self
                .children(cur)
                .find(|&c| self.name(c).to_lowercase() == part)?;
        }
        Some(cur)
    }

    pub fn bytes(&self) -> usize {
        self.store.bytes() + self.denied.capacity() * size_of::<(u32, u32)>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(size: u64, files: u32) -> Own {
        Own {
            size,
            alloc: size,
            files,
            ..Own::default()
        }
    }

    #[test]
    fn shallow_update_keeps_known_subfolders() {
        // R (petits : 10) ─ a ─ x (100, 1 fichier)
        //                  └ b (5)
        let mut b = Builder::new(r"C:\R");
        b.push_children(0, ["a", "b"], None::<(&str, u64, u64, u32)>, own(10, 1));
        let x = b.push_children(1, ["x"], None::<(&str, u64, u64, u32)>, own(0, 0));
        b.push_children(
            x.start,
            None::<&str>,
            None::<(&str, u64, u64, u32)>,
            own(100, 1),
        );
        b.push_children(2, None::<&str>, None::<(&str, u64, u64, u32)>, own(5, 1));
        let mut t = b.finish(Method::Walk);
        assert_eq!(t.size(0), 115);
        let a_x = t.find(r"C:\R\a\x").unwrap();

        // Nouveau contenu direct de R : « b » supprimé, « c » créé, petits fichiers : 20.
        let mut s = Builder::new(r"C:\R");
        s.push_children(0, ["A", "c"], None::<(&str, u64, u64, u32)>, own(20, 2));
        let sub = s.finish(Method::Walk);
        let (moved, fresh) = t.graft_shallow(0, &sub);

        assert_eq!(t.size(0), 120); // 20 + a (100)
        assert_eq!(t.files(0), 3);
        assert_eq!(moved.len(), 1);
        assert_eq!(fresh.len(), 1);
        assert_eq!(t.name(fresh[0]), "c");
        assert!(t.find(r"C:\R\b").is_none());
        let a = t.find(r"C:\R\a").unwrap();
        assert_eq!(a, moved[0].1);
        assert!(!t.is_alive(moved[0].0));
        // Le contenu de « a » est gardé tel quel, et rattaché au nouveau numéro.
        assert_eq!(t.find(r"C:\R\a\x"), Some(a_x));
        assert_eq!(t.parent(a_x), a);
        assert!(t.is_alive(a_x));
        assert_eq!(t.dirs, 4); // R, a, x, c
        // « x » a maintenant un numéro plus petit que son parent : l'ordre le remet après.
        let order = t.order();
        assert_eq!(order.len(), 4);
        let pos = |n| order.iter().position(|&o| o == n).unwrap();
        assert!(pos(a) < pos(a_x));
        let f = crate::filter::Filter::parse(r#""x""#).unwrap();
        let m = crate::filter::apply(&t, &f, 0);
        assert_eq!((m.count, m.total), (1, 100));
    }

    #[test]
    fn totals_virtual_files_and_remove() {
        // racine (2 petits fichiers = 30) ─ a (10, 3 fichiers) ─ gros fichier f (100)
        //                                └ b (5, 1 fichier)
        let mut b = Builder::new("R");
        let ab = b.push_children(
            0,
            ["a", "b"],
            None::<(&str, u64, u64, u32)>,
            Own {
                size: 30,
                alloc: 32,
                files: 2,
                mtime: 40,
                ..Own::default()
            },
        );
        assert_eq!(ab, 1..3);
        let none = b.push_children(
            1,
            None::<&str>,
            [("f", 100, 104, 70)],
            Own {
                size: 10,
                alloc: 12,
                files: 3,
                mtime: 20,
                ..Own::default()
            },
        );
        assert!(none.is_empty());
        b.push_children(
            2,
            None::<&str>,
            None::<(&str, u64, u64, u32)>,
            Own {
                size: 5,
                alloc: 8,
                files: 1,
                mtime: 0,
                ..Own::default()
            },
        );
        let mut t = b.finish(Method::Walk);
        assert_eq!(
            (
                t.mtime(0),
                t.mtime(FILES_BIT),
                t.mtime(1),
                t.mtime(1 | FILES_BIT),
                t.mtime(2),
                t.mtime(3)
            ),
            (70, 40, 70, 20, 0, 70)
        );
        assert_eq!(unix_time(133_000_000_000_000_000), 1_655_526_400);
        assert_eq!(unix_time(0), 0);
        assert_eq!(t.name(2), "b");
        assert_eq!(t.path(3), "R\\a\\f");
        assert_eq!(t.kind(3), Kind::File);
        assert_eq!(t.logical(0), 145);
        assert_eq!(t.alloc_size(0), 156);
        assert_eq!(t.files(0), 7);
        assert_eq!(t.dirs, 3);
        assert_eq!(t.logical(FILES_BIT), 30);
        assert_eq!(t.kids(0), vec![1, FILES_BIT, 2]);
        assert_eq!(t.kids(1), vec![3, 1 | FILES_BIT]);
        // b n'a que des fichiers : feuille dans la carte, mais pas vide quand on y entre.
        assert!(t.kids(2).is_empty());
        assert_eq!(t.view_kids(2), vec![2 | FILES_BIT]);
        assert_eq!(t.view_kids(1), t.kids(1));
        assert!(t.can_delete(3) && !t.can_delete(0) && !t.can_delete(FILES_BIT));
        t.remove(3);
        assert_eq!(t.logical(0), 45);
        assert_eq!(t.logical(1), 10);
        assert_eq!(t.kids(1), vec![1 | FILES_BIT]);
        t.on_disk = true;
        assert_eq!(t.size(0), 52);
    }

    #[test]
    fn builder_with_stored_names_and_image() {
        let mut b = Builder::new("C:\\");
        let (x, big) = (b.name("X"), b.name("big.bin"));
        let dirs = b.push_children(0, [x], [(big, 7, 8, 0)], Own::default());
        assert_eq!(dirs, 1..2);
        let t = b.finish(Method::Image);
        assert_eq!(t.path(2), "C:\\big.bin");
        assert_eq!(t.find("c:"), Some(0));
        assert_eq!(t.find("C:/x/"), Some(1));
        assert_eq!(t.find("C:\\Xy"), None);
        assert!(!t.can_delete(1));
    }

    #[test]
    fn find_is_bounded_by_path_components() {
        let mut b = Builder::new("C:\\ab");
        b.push_children(0, ["c"], None::<(&str, u64, u64, u32)>, Own::default());
        let t = b.finish(Method::Walk);
        assert_eq!(t.find("c:\\AB\\c"), Some(1));
        assert_eq!(t.find("C:\\abc"), None);
        assert_eq!(t.find("C:\\ab\\"), Some(0));
    }

    #[test]
    fn chunk_boundaries() {
        let mut s = Store::default();
        let nm = s.push_name("x");
        for i in 0..(NODE_CHUNK as u32 * 2 + 5) {
            s.push(Node::new_dir(if i == 0 { NONE } else { 0 }, nm));
        }
        assert_eq!(s.len(), NODE_CHUNK * 2 + 5);
        // 80 noms de 60 000 octets : franchit la limite d'un bloc de noms de 4 Mo.
        let long = "é".repeat(30_000);
        let ids: Vec<_> = (0..80).map(|_| s.push_name(&long)).collect();
        assert!(s.names.len() >= 2);
        for Name(o, l) in ids {
            assert_eq!(s.name(o, l), long);
        }
    }

    #[test]
    fn extensions() {
        let k = |s: &str| ext_str(&ext_key(&s.encode_utf16().collect::<Vec<_>>())).to_string();
        assert_eq!(k("Film.MKV"), "mkv");
        assert_eq!(k(".gitignore"), "");
        assert_eq!(k("archive.tar.gz"), "gz");
        assert_eq!(k("sans"), "");
        assert_eq!(k("x.trèslong"), "");
        assert_eq!(k("x.123456789"), "");
        assert_eq!(ext_str(&ext_key_bytes("vidéo.mp4".as_bytes())), "mp4");
        let mp4 = ext_key_bytes(b"a.mp4");
        let txt = ext_key_bytes(b"a.txt");
        let mut o = Own::default();
        o.add(10, 10, 0, txt);
        o.add(100, 100, 0, mp4);
        o.add(20, 20, 0, txt);
        assert_eq!(o.ext, mp4);
    }

    #[test]
    fn graft_replaces_a_folder() {
        // R ─ a (10) ─ x (5)
        //   └ b (7)
        let mut b = Builder::new("R");
        b.push_children(0, ["a", "b"], None::<(&str, u64, u64, u32)>, Own::default());
        let own = |size, mtime| Own {
            size,
            alloc: size,
            files: 1,
            mtime,
            ..Own::default()
        };
        b.push_children(1, ["x"], None::<(&str, u64, u64, u32)>, own(10, 10));
        b.push_children(2, None::<&str>, None::<(&str, u64, u64, u32)>, own(7, 70));
        b.push_children(3, None::<&str>, None::<(&str, u64, u64, u32)>, own(5, 5));
        let mut t = b.finish(Method::Walk);
        t.denied.push((3, 5));
        assert_eq!((t.logical(0), t.dirs, t.mtime(0)), (22, 4, 70));
        // a rescanné : un gros fichier f (100, date 90) et 1 octet de petits fichiers.
        let mut s = Builder::new("R\\a");
        s.push_children(0, None::<&str>, [("f", 100, 100, 90)], own(1, 1));
        t.graft(1, s.finish(Method::Walk));
        assert_eq!(t.logical(1), 101);
        assert_eq!(t.logical(0), 108);
        assert_eq!(t.files(0), 3);
        assert_eq!(t.dirs, 3);
        assert_eq!(t.mtime(0), 90);
        assert!(t.denied.is_empty());
        let kids = t.kids(1);
        assert_eq!(kids.len(), 2);
        assert_eq!(t.name(kids[0]), "f");
        assert_eq!(t.path(kids[0]), "R\\a\\f");
        // Corbeille puis restauration.
        let keep = t.totals(kids[0]);
        t.remove(kids[0]);
        assert_eq!(t.logical(0), 8);
        t.restore(kids[0], keep);
        assert_eq!(t.logical(0), 108);
    }

    #[test]
    fn several_drives_and_folder_types() {
        let none = None::<(&str, u64, u64, u32)>;
        let own = |size: u64, ext: &[u8]| {
            let mut o = Own::default();
            o.add(size, size, 10, ext_key_bytes(ext));
            o
        };
        // C:\ ─ jeux ─ film.mkv (gros, 500) + 20 de petits .png ; 3 de petits .txt à la racine
        let mut c = Builder::new("C:\\");
        c.push_children(0, ["jeux"], none, own(3, b"a.txt"));
        c.push_children(
            1,
            None::<&str>,
            [("film.mkv", 500, 500, 10)],
            own(20, b"b.png"),
        );
        let st = ExtStat {
            size: 500,
            alloc: 500,
            files: 1,
        };
        c.add_ext(ext_key_bytes(b"x.mkv"), st);
        let c = c.finish(Method::Walk);
        let mut d = Builder::new("D:\\");
        d.push_children(0, ["photos"], none, Own::default());
        d.push_children(1, None::<&str>, none, own(40, b"c.jpg"));
        let d = d.finish(Method::Walk);

        let t = Tree::combine("Tous les lecteurs", vec![c, d]);
        assert!(t.multi);
        assert_eq!(t.logical(0), 563);
        assert_eq!(t.files(0), 4);
        let film = t.find("C:\\jeux\\film.mkv").unwrap();
        assert_eq!(t.path(film), "C:\\jeux\\film.mkv");
        assert_eq!(
            t.find("d:\\photos").map(|n| t.path(n)),
            Some("D:\\photos".into())
        );
        assert_eq!(t.path(0), "");
        assert_eq!(ext_str(&t.exts[0].0), "mkv");

        // Types sous C:\jeux : le gros fichier exact, les petits par extension majoritaire.
        let jeux = t.find("C:\\jeux").unwrap();
        let x = t.exts_under(jeux);
        let got: Vec<(&str, u64, u64)> = x
            .iter()
            .map(|(e, s)| (ext_str(e), s.size, s.files))
            .collect();
        assert_eq!(got, vec![("mkv", 500, 1), ("png", 20, 1)]);
    }
}
