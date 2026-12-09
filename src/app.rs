//! L'application : état du scan, barres du haut et du bas, et répartition des actions
//! entre la treemap, l'arborescence, la barre latérale et le filtre (`ui`).

use crate::ui::dialogs;
use crate::ui::extras;
use crate::ui::finder::Finder;
use crate::ui::history::History;
use crate::ui::map_view::{Decor, MapView};
use crate::ui::menu::Action;
use crate::ui::palette::{ColorBy, now};
use crate::ui::panels;
use crate::ui::partition::{Mode, PartView};
use crate::ui::sidebar::Sidebar;
use crate::ui::style::{self, ACCENT, BG, CARD, DANGER, LINE, MUTED, OK, PANEL, TEXT, WARN};
use crate::ui::tree_panel::TreePanel;
use crate::ui::{sizes_text, widgets};
use diskray::compare::{Before, Delta};
use diskray::dupes;
use diskray::exclude;
use diskray::filter::{self, Filter, Mask, Tip};
use diskray::i18n::{self, fmt_count, fmt_size, fnum, n_, tr, trf};
use diskray::linux::{self, Distro};
use diskray::paths::{drive_letter, normalize};
use diskray::saved;
use diskray::scan::{self, Progress, ScanError};
use diskray::sys::{self, Drive};
use diskray::tree::{Builder, Ext, ExtStat, FILES_BIT, Frozen, Kind, Method, NONE, Tree};
use diskray::update::{self, Release};
use diskray::usn::{self, Changes, Mark};
use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Stroke, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

enum State {
    Idle,
    Scanning {
        root: PathBuf,
        prog: Arc<Progress>,
        rx: Receiver<Result<Opened, ScanError>>,
        started: Instant,
        /// Lecteur NTFS entier analysé sans droits admin : gain attendu en admin (×N).
        admin_hint: Option<u32>,
        /// Le scan passe par le partage réseau de WSL (disque verrouillé).
        wsl_slow: bool,
        /// Position du journal NTFS de chaque lecteur juste avant l'analyse.
        marks: Vec<Mark>,
        /// Ouverture d'un arbre déjà analysé (décompression, lecture sur le disque).
        opening: bool,
        /// Vue à remettre une fois l'arbre ouvert.
        restore: Option<Box<View>>,
    },
    Ready {
        /// Partagé avec les calculs en arrière-plan (pistes, compression, « tous les
        /// lecteurs ») ; une modification le recopie s'il est en cours de lecture.
        tree: Arc<Tree>,
        /// Le même arbre compressé, tant qu'il n'a pas changé : le garder ne coûte rien.
        frozen: Fz,
        root: PathBuf,
        took: Duration,
        admin_hint: Option<u32>,
        /// Position du journal NTFS (un par lecteur) à laquelle l'arbre correspond.
        marks: Vec<Mark>,
        /// Fin de l'analyse ou de la dernière vérification.
        at: Instant,
    },
}

impl State {
    fn root(&self) -> Option<&Path> {
        match self {
            State::Scanning { root, .. } | State::Ready { root, .. } => Some(root),
            State::Idle => None,
        }
    }

    fn cancel(&self) {
        if let State::Scanning { prog, .. } = self {
            prog.cancel.store(true, Relaxed);
        }
    }
}

/// Vue d'un arbre gardé, remise à son retour.
struct View {
    took: Duration,
    admin_hint: Option<u32>,
    marks: Vec<Mark>,
    at: Instant,
    nav: History,
    selected: Option<u32>,
    expanded: std::collections::HashSet<u32>,
    basket: Vec<u32>,
}

/// Arbre déjà analysé d'un autre lecteur ou dossier, gardé avec sa vue pour y revenir
/// sans attendre : tel quel le temps de le compresser, puis compressé seulement.
struct Kept {
    root: PathBuf,
    tree: Option<Arc<Tree>>,
    frozen: Fz,
    view: View,
}

/// Arbres gardés en plus de celui affiché (compressés : une douzaine de Mo pour C:).
const KEEP: usize = 6;

/// Délai avant de vérifier un arbre rouvert (on passe peut-être juste dessus), et écart
/// minimal entre deux vérifications du même arbre.
const CHECK_DEBOUNCE: Duration = Duration::from_millis(400);
const CHECK_COOLDOWN: Duration = Duration::from_secs(5);

/// Version compressée d'un arbre.
enum Fz {
    None,
    Pending(std::thread::JoinHandle<Option<Arc<Frozen>>>),
    Done(Arc<Frozen>),
}

impl Fz {
    /// Compresse en arrière-plan, puis enregistre sur le disque si `save`.
    fn start(tree: Arc<Tree>, save: Option<ToSave>) -> Fz {
        std::thread::Builder::new()
            .name("freeze".into())
            .spawn(move || {
                let f = tree.freeze().map(Arc::new);
                if let (Some(f), Some(s)) = (&f, &save) {
                    s.write(f);
                }
                f
            })
            .map_or(Fz::None, Fz::Pending)
    }

    /// Passe à `Done` si la compression est finie.
    fn settle(&mut self) {
        if let Fz::Pending(h) = self
            && h.is_finished()
            && let Fz::Pending(h) = std::mem::replace(self, Fz::None)
        {
            *self = h.join().ok().flatten().map_or(Fz::None, Fz::Done);
        }
    }

    /// Attend la fin de la compression (et de l'enregistrement).
    fn wait(&mut self) {
        if let Fz::Pending(h) = std::mem::replace(self, Fz::None) {
            *self = h.join().ok().flatten().map_or(Fz::None, Fz::Done);
        }
    }

    fn done(&self) -> Option<&Arc<Frozen>> {
        match self {
            Fz::Done(f) => Some(f),
            _ => None,
        }
    }
}

/// De quoi enregistrer un arbre sur le disque.
struct ToSave {
    root: String,
    mark: Mark,
    took: Duration,
    admin_hint: Option<u32>,
    at: Instant,
}

impl ToSave {
    fn write(&self, f: &Frozen) {
        let _ = saved::save(
            &self.root,
            f,
            self.mark,
            self.took,
            self.admin_hint,
            self.at.elapsed(),
        );
    }
}

/// Résultat d'une analyse ou de l'ouverture d'un arbre déjà analysé.
struct Opened {
    tree: Tree,
    /// Arbre décompressé : sa version compressée (et la vue peut être remise).
    frozen: Option<Arc<Frozen>>,
    /// Positions du journal connues seulement à la fin (lecture sur le disque, « tous les
    /// lecteurs »).
    marks: Option<Vec<Mark>>,
    /// Enregistré lors d'un lancement précédent : durée de l'analyse, gain en admin, âge.
    saved: Option<(Duration, Option<u32>, Duration)>,
    /// Fait (en partie) d'arbres déjà analysés : à vérifier par le journal.
    verify: bool,
}

impl Opened {
    fn scanned(tree: Tree) -> Opened {
        Opened {
            tree,
            frozen: None,
            marks: None,
            saved: None,
            verify: false,
        }
    }
}

/// Pistes de ménage en cours de calcul : (époque, taille sur disque), résultat.
type TipsJob = ((u64, bool), Receiver<Vec<Tip>>);

type Job = Box<dyn FnOnce(&Progress) -> Result<Opened, ScanError> + Send>;

/// Analyse de `root`, avec la position du journal prise juste avant.
fn scan_job(root: PathBuf) -> Job {
    Box::new(move |p| {
        let m = usn::mark(&root.to_string_lossy());
        scan::scan_with_method(&root, p).map(|t| Opened {
            marks: Some(m.into_iter().collect()),
            ..Opened::scanned(t)
        })
    })
}

/// Résultat de la vérification de l'arbre affiché.
enum Checked {
    /// Rien n'a changé.
    Same,
    /// Contenu direct des dossiers modifiés (`scan::scan_shallow`), dossiers illisibles
    /// exclus ; et lecteurs de « tous les lecteurs » analysés de nouveau (journal dépassé).
    Dirs(Vec<(String, Tree)>, Vec<(String, Tree)>),
    /// Dossiers créés depuis l'analyse, analysés en entier.
    Deep(Vec<(String, Tree)>),
    /// Nouvelle analyse complète (pas de journal, ou journal dépassé).
    Full(Tree),
    Failed(String),
}

struct Check {
    rx: Receiver<(Checked, Vec<Mark>)>,
    prog: Arc<Progress>,
    /// `epoch` au départ : si l'arbre a changé entre-temps, la vérification est à refaire.
    epoch: u64,
    /// Âge de l'arbre vérifié.
    since: Instant,
}

fn same_root(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches('\\'))
}

fn fmt_age(d: Duration) -> String {
    let s = d.as_secs();
    if s < 90 {
        format!("{s} s")
    } else if s < 90 * 60 {
        format!("{} min", s / 60)
    } else {
        format!("{} h", s / 3600)
    }
}

/// Élément supprimé : nœud, chemin, taille affichée, totaux pour le remettre.
type Gone = (u32, String, u64, (u64, u64, u32));

struct Deleting {
    items: Vec<Gone>,
    recycle: bool,
    /// Résultat de chaque élément ; l'explication d'un échec est préparée dans le fil de
    /// la suppression (elle interroge Windows et peut prendre du temps).
    rx: Receiver<Vec<Result<(), Box<diskray::blocked::Why>>>>,
    /// Suppression forcée : fichiers supprimés et total attendu (d'après le scan).
    progress: Option<(Arc<AtomicU64>, u64)>,
}

/// Dernier envoi à la Corbeille, annulable quelques secondes.
struct Undo {
    items: Vec<Gone>,
    at: Instant,
    rx: Option<Receiver<Vec<Result<(), String>>>>,
}

const UNDO_SECS: f32 = 10.0;
const FLASH_SECS: f32 = 1.4;

/// Rafraîchissement d'un seul dossier.
struct Refresh {
    node: u32,
    path: String,
    prog: Arc<Progress>,
    rx: Receiver<Result<Tree, ScanError>>,
}

/// Mise à jour de diskray.
enum Upd {
    None,
    /// `manual` : demandée par l'utilisateur, qui veut aussi savoir s'il est à jour.
    Checking {
        rx: Receiver<Result<Option<Release>, String>>,
        manual: bool,
    },
    Available(Release),
    Installing {
        rel: Release,
        prog: Arc<update::Progress>,
        rx: Receiver<Result<Vec<String>, String>>,
    },
    Installed(String),
    Failed {
        msg: String,
        page: Option<String>,
    },
}

enum UpdAct {
    Install,
    Later,
    Page(String),
    Restart,
}

enum Confirm {
    One(u32, bool),
    /// `true` : vers la Corbeille.
    Basket(bool),
    /// Dossiers vides (les plus hauts) à supprimer.
    Empty(Vec<u32>),
}

/// Vérification des doublons par empreinte en cours.
struct Verifying {
    prog: Arc<dupes::Progress>,
    rx: Receiver<Option<dupes::Verified>>,
}

/// Comparaison avec une analyse précédente (couleur « Évolution »).
struct Compare {
    /// Date de l'analyse précédente.
    at: u64,
    /// (epoch, taille sur disque) pour lesquels `delta` a été calculé.
    key: (u64, bool),
    delta: Option<Arc<Delta>>,
    rx: Option<Receiver<Option<Delta>>>,
}

/// Résultat d'un export CSV : lignes écrites et fichier, ou erreur.
type ExportJob = Receiver<Result<(u64, String), String>>;

/// Suppression des dossiers vides : (nœud, dossiers supprimés, supprimé en entier).
type EmptyJob = Receiver<Vec<(u32, u64, bool)>>;

pub struct App {
    state: State,
    drives: Vec<Drive>,
    /// Distributions WSL (nom, disque .vhdx).
    distros: Vec<Distro>,
    path_input: String,
    nav: History,
    selected: Option<u32>,
    tree_panel: TreePanel,
    map: MapView,
    /// Anneaux et bandes.
    part: PartView,
    mode: Mode,
    color_by: ColorBy,
    actions: Vec<Action>,
    confirm: Option<Confirm>,
    deleting: Option<Deleting>,
    notice: Option<(String, bool, Instant)>,
    /// Liste des dossiers inaccessibles (chemin, raison), calculée à l'ouverture.
    denied_list: Option<Vec<(String, String)>>,
    /// Suppressions qui ont échoué, avec l'explication (fenêtre ouverte si non vide).
    blocked: Vec<diskray::blocked::Why>,
    /// Ces suppressions passaient par la Corbeille (pour « Réessayer »).
    blocked_recycle: bool,
    /// « Supprimer en forçant » cliqué une fois : en attente de confirmation (n° dans la liste).
    blocked_armed: Option<usize>,
    mem: sys::Memory,
    mem_at: Instant,
    error: Option<String>,
    /// Change à chaque modification de l'arbre (suppression, restauration, rafraîchissement).
    epoch: u64,
    finder: Finder,
    /// (texte, taille sur disque, epoch) du filtre calculé.
    filter_key: Option<(String, bool, u64)>,
    mask: Option<Mask>,
    mask_gen: u64,
    filter_err: Option<String>,
    tips: Vec<Tip>,
    tips_key: Option<(u64, bool)>,
    basket: Vec<u32>,
    preview: bool,
    /// Dernier élément montré par l'aperçu (garde le contenu quand la souris le quitte).
    preview_last: Option<u32>,
    help: bool,
    types_win: bool,
    flash: Option<(u32, Instant)>,
    undo: Option<Undo>,
    refreshing: Option<Refresh>,
    /// Arbres des autres lecteurs et dossiers déjà analysés, le plus récent d'abord.
    kept: Vec<Kept>,
    /// Vérification de l'arbre affiché à lancer à cette heure (voir `CHECK_DEBOUNCE`).
    check_due: Option<Instant>,
    /// Pistes de ménage en cours de calcul (en arrière-plan) pour cette clé.
    tips_job: Option<TipsJob>,
    /// Vérification de l'arbre affiché (au retour sur un lecteur déjà analysé).
    checking: Option<Check>,
    /// Animations permises par Windows.
    motion: bool,
    center_rect: egui::Rect,
    upd: Upd,
    /// Vérification des mises à jour au démarrage.
    upd_auto: bool,
    /// Panneaux latéraux affichés (gauche : lecteurs et pistes ; droite : arborescence).
    /// Masqués, la carte prend toute la largeur. Gardé entre deux lancements.
    panels: [bool; 2],
    /// « Garder les analyses entre deux lancements ».
    keep_scans: bool,
    /// Lancé en admin : rien n'est enregistré sur le disque.
    elevated: bool,
    /// Progression sur l'icône de la barre des tâches (créée à la première image).
    taskbar: Option<crate::taskbar::Taskbar>,
    taskbar_at: Option<Instant>,
    /// Renommage en cours : (nœud, nom saisi, erreur).
    renaming: Option<(u32, String, Option<String>)>,
    /// Taille du texte (Ctrl+molette), enregistrée.
    zoom: f32,
    /// Types de fichiers du dossier affiché, pour (dossier, epoch).
    folder_exts: FolderExts,
    settings_open: bool,
    /// Largeur des boutons à droite de la barre du haut.
    top_right_w: f32,
    /// Saisie d'une nouvelle exclusion (fenêtre Réglages).
    new_rule: String,
    /// Dossiers exclus des analyses.
    exclusions: Vec<String>,
    /// Dates des analyses précédentes de la racine affichée.
    history: Vec<u64>,
    compare: Option<Compare>,
    verifying: Option<Verifying>,
    /// Doublons confirmés par empreinte pour l'arbre affiché.
    verified: Option<Arc<dupes::Verified>>,
    emptying: Option<EmptyJob>,
    exporting: Option<ExportJob>,
    /// Langue pour laquelle les polices ont été choisies (le japonais passe Yu Gothic devant).
    fonts_lang: i18n::Lang,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Option<String>) -> Self {
        i18n::set_lang(i18n::load());
        style::setup(&cc.egui_ctx);
        let mut app = App {
            state: State::Idle,
            drives: sys::drives(),
            distros: linux::distros(),
            path_input: String::new(),
            nav: History::default(),
            selected: None,
            tree_panel: TreePanel::default(),
            map: MapView::default(),
            part: PartView::default(),
            mode: Mode::default(),
            color_by: ColorBy::default(),
            actions: Vec::new(),
            confirm: None,
            deleting: None,
            notice: None,
            denied_list: None,
            blocked: Vec::new(),
            blocked_recycle: true,
            blocked_armed: None,
            mem: sys::memory(),
            mem_at: Instant::now(),
            error: None,
            epoch: 0,
            finder: Finder::default(),
            filter_key: None,
            mask: None,
            mask_gen: 0,
            filter_err: None,
            tips: Vec::new(),
            tips_key: None,
            basket: Vec::new(),
            preview: false,
            preview_last: None,
            help: false,
            types_win: false,
            flash: None,
            undo: None,
            refreshing: None,
            kept: Vec::new(),
            check_due: None,
            tips_job: None,
            checking: None,
            motion: sys::animations_enabled(),
            center_rect: egui::Rect::NOTHING,
            upd: Upd::None,
            upd_auto: update::check_at_startup(),
            panels: load_panels(),
            keep_scans: saved::enabled(),
            elevated: sys::is_elevated(),
            taskbar: None,
            taskbar_at: None,
            renaming: None,
            zoom: load_zoom(),
            folder_exts: None,
            settings_open: false,
            top_right_w: 420.0,
            new_rule: String::new(),
            exclusions: exclude::rules().lines,
            history: Vec::new(),
            compare: None,
            verifying: None,
            verified: None,
            emptying: None,
            exporting: None,
            fonts_lang: i18n::lang(),
        };
        cc.egui_ctx.set_zoom_factor(app.zoom);
        update::cleanup();
        if app.upd_auto && std::env::var_os("DISKRAY_BENCH").is_none() {
            app.check_updates(false);
        }
        if let Some(p) = start {
            app.open(Path::new(&p));
        }
        app
    }

    fn start_scan(&mut self, root: &Path) {
        let root = PathBuf::from(normalize(&root.to_string_lossy()));
        if scan::is_all(&root) {
            self.start_all(&root, false);
            return;
        }
        self.start_job(&root, scan_job(root.clone()), false, None);
    }

    /// Lance `job` en arrière-plan pour `root` : analyse, ou ouverture d'un arbre déjà
    /// analysé (`opening`, vue `restore` remise à l'arrivée). L'arbre affiché est gardé.
    fn start_job(&mut self, root: &Path, job: Job, opening: bool, restore: Option<Box<View>>) {
        // Tolère les guillemets et « C: » sans barre finale.
        let root = PathBuf::from(normalize(&root.to_string_lossy()));
        if let Err(e) = scan::check_target(&root) {
            self.error = Some(e.to_string());
            return;
        }
        self.state.cancel();
        if let Some(r) = self.refreshing.take() {
            r.prog.cancel.store(true, Relaxed);
        }
        let on_disk = self.tree().is_some_and(|t| t.on_disk);
        // Autre racine : l'arbre affiché est gardé pour y revenir sans attendre.
        if self.state.root().is_some_and(|r| !same_root(r, &root)) {
            self.stash();
        }
        self.cancel_check();
        self.kept.retain(|k| !same_root(&k.root, &root));
        // Libère l'arbre précédent avant de rescanner.
        self.state = State::Idle;
        self.reset_view();
        let prog = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let p2 = prog.clone();
        std::thread::spawn(move || {
            let r = job(&p2).map(|mut o| {
                if o.frozen.is_none() {
                    o.tree.on_disk = on_disk;
                }
                o
            });
            let _ = tx.send(r);
        });
        let root_str = root.to_string_lossy().into_owned();
        let all = scan::is_all(&root);
        // Lecteur NTFS entier sans droits admin : la lecture de la MFT irait bien plus vite.
        let letters: Vec<char> = if all {
            self.all_roots()
                .iter()
                .filter_map(|r| drive_letter(r))
                .collect()
        } else {
            drive_letter(&root_str).into_iter().collect()
        };
        let admin_hint = letters
            .into_iter()
            .filter(|&l| {
                self.drives
                    .iter()
                    .any(|d| drive_letter(&d.root) == Some(l) && d.fs == "NTFS")
            })
            .filter(|&l| !diskray::mft::can_read_volume(l))
            .map(sys::admin_speedup)
            .max();
        let wsl_slow =
            (linux::is_vhdx(&root) && linux::is_locked(&root)) || linux::is_wsl_path(&root_str);
        self.path_input = if all { String::new() } else { root_str };
        self.state = State::Scanning {
            root,
            prog,
            rx,
            started: Instant::now(),
            admin_hint,
            wsl_slow,
            marks: Vec::new(),
            opening,
            restore,
        };
    }

    /// Tout ce qui dépend de l'arbre affiché, remis à zéro avant d'en afficher un autre.
    fn reset_view(&mut self) {
        self.error = None;
        self.map.clear();
        self.part.clear();
        self.denied_list = None;
        self.basket.clear();
        self.undo = None;
        self.mask = None;
        self.filter_key = None;
        self.tips.clear();
        self.tips_key = None;
        self.tips_job = None;
        self.flash = None;
        self.preview_last = None;
        self.confirm = None;
        self.check_due = None;
        self.compare = None;
        self.history.clear();
        if self.color_by == ColorBy::Change {
            self.color_by = ColorBy::Folder;
        }
        if let Some(v) = self.verifying.take() {
            v.prog.cancel.store(true, Relaxed);
        }
        self.verified = None;
        self.epoch += 1;
        self.nav.reset();
        self.selected = None;
        self.tree_panel.reset();
    }

    /// Lecteurs de « tous les lecteurs » : ni amovibles, ni réseau.
    fn all_roots(&self) -> Vec<String> {
        self.drives
            .iter()
            .filter(|d| !d.removable && !d.network)
            .map(|d| d.root.clone())
            .collect()
    }

    /// Enregistrer et relire les analyses sur le disque : réglage, et jamais en admin
    /// (en admin, on veut une analyse complète, pas celle faite sans admin).
    fn use_saved(&self) -> bool {
        self.keep_scans && !self.elevated
    }

    /// « Tous les lecteurs » : les lecteurs déjà analysés (gardés en mémoire, ou enregistrés)
    /// sont repris tels quels, puis vérifiés par le journal ; seuls les autres sont analysés.
    /// `reuse` faux : nouvelle analyse de tous les lecteurs (bouton Rescanner).
    fn start_all(&mut self, root: &Path, reuse: bool) {
        if !matches!(&self.state, State::Ready { root: r, .. } if scan::is_all(r)) {
            self.stash();
        }
        let use_saved = reuse && self.use_saved();
        let (mut reused, mut all_known) = (false, true);
        let parts: Vec<(String, Option<scan::Known>)> = self
            .all_roots()
            .into_iter()
            .map(|r| {
                let k = self.kept.iter().find(|k| same_root(&k.root, Path::new(&r)));
                let mark = k.and_then(|k| (k.view.marks.len() == 1).then(|| k.view.marks[0]));
                let known: Option<scan::Known> = match k.filter(|_| reuse) {
                    Some(Kept { tree: Some(t), .. }) => {
                        let t = Arc::clone(t);
                        Some(Box::new(move || Some((Arc::unwrap_or_clone(t), mark))))
                    }
                    Some(Kept {
                        frozen: Fz::Done(f),
                        ..
                    }) => {
                        let f = Arc::clone(f);
                        Some(Box::new(move || f.thaw().map(|t| (t, mark))))
                    }
                    _ if use_saved => {
                        let r2 = r.clone();
                        Some(Box::new(move || {
                            saved::load(&r2).map(|s| (s.tree, Some(s.mark)))
                        }))
                    }
                    _ => None,
                };
                reused |= known.is_some();
                all_known &= known.is_some();
                (r, known)
            })
            .collect();
        let job: Job = Box::new(move |p| {
            scan::scan_parts(parts, tr("Tous les lecteurs"), p).map(|(tree, marks)| Opened {
                marks: Some(marks),
                verify: reused,
                ..Opened::scanned(tree)
            })
        });
        // « Ouverture » seulement si aucun lecteur n'est à analyser.
        self.start_job(root, job, all_known, None);
    }

    /// Vérification de l'arbre affiché, après un court délai (on ne fait peut-être que
    /// passer) et pas plus d'une fois par `CHECK_COOLDOWN`.
    fn schedule_check(&mut self) {
        let State::Ready { at, .. } = &self.state else {
            return;
        };
        self.check_due = Some((Instant::now() + CHECK_DEBOUNCE).max(*at + CHECK_COOLDOWN));
    }

    /// Ouvre un lecteur ou un dossier : l'arbre gardé s'il y en a un (vérifié ensuite par
    /// le journal NTFS, ou par une analyse en arrière-plan), sinon celui enregistré sur le
    /// disque, sinon une analyse. Ce qui prend du temps se fait en arrière-plan.
    fn open(&mut self, root: &Path) {
        let root = PathBuf::from(normalize(&root.to_string_lossy()));
        if matches!(&self.state, State::Ready { root: r, .. } if same_root(r, &root)) {
            if self.checking.is_none() && self.check_due.is_none() {
                self.schedule_check();
            }
            return;
        }
        if matches!(&self.state, State::Scanning { root: r, .. } if same_root(r, &root)) {
            return; // déjà en cours
        }
        let Some(i) = self.kept.iter().position(|k| same_root(&k.root, &root)) else {
            if scan::is_all(&root) {
                self.start_all(&root, true);
            } else if self.use_saved() {
                let r = root.clone();
                let job: Job = Box::new(move |p| match saved::load(&r.to_string_lossy()) {
                    Some(s) => Ok(Opened {
                        tree: s.tree,
                        frozen: Some(Arc::new(s.frozen)),
                        marks: Some(vec![s.mark]),
                        saved: Some((s.took, s.admin_hint, s.age)),
                        verify: true,
                    }),
                    None => scan_job(r)(p),
                });
                self.start_job(&root, job, true, None);
            } else {
                self.start_scan(&root);
            }
            return;
        };
        let k = self.kept.remove(i);
        match (k.tree, k.frozen) {
            (Some(tree), frozen) => {
                self.state.cancel();
                if let Some(r) = self.refreshing.take() {
                    r.prog.cancel.store(true, Relaxed);
                }
                self.stash();
                self.reset_view();
                self.path_input = if scan::is_all(&k.root) {
                    String::new()
                } else {
                    k.root.to_string_lossy().into_owned()
                };
                let v = k.view;
                self.nav = v.nav;
                self.selected = v.selected;
                self.tree_panel.set_expanded(v.expanded);
                self.basket = v.basket;
                self.state = State::Ready {
                    tree,
                    frozen,
                    root: k.root,
                    took: v.took,
                    admin_hint: v.admin_hint,
                    marks: v.marks,
                    at: v.at,
                };
                self.schedule_check();
            }
            (None, Fz::Done(f)) => {
                // Décompression en arrière-plan ; si elle échoue, nouvelle analyse.
                let r = k.root.clone();
                let job: Job = Box::new(move |p| match f.thaw() {
                    Some(tree) => Ok(Opened {
                        tree,
                        frozen: Some(f),
                        marks: None,
                        saved: None,
                        verify: true,
                    }),
                    None => scan_job(r)(p),
                });
                self.start_job(&root, job, true, Some(Box::new(k.view)));
            }
            _ => self.start_scan(&root),
        }
    }

    /// De quoi enregistrer cet arbre, si le réglage le permet : analyse sans admin d'un
    /// seul lecteur ou dossier, à journal NTFS (sinon rien ne dirait au lancement suivant
    /// s'il est à jour).
    fn to_save(
        &self,
        root: &Path,
        marks: &[Mark],
        took: Duration,
        admin_hint: Option<u32>,
        at: Instant,
    ) -> Option<ToSave> {
        let &[mark] = marks else { return None };
        (self.use_saved() && !scan::is_all(root)).then(|| ToSave {
            root: root.to_string_lossy().into_owned(),
            mark,
            took,
            admin_hint,
            at,
        })
    }

    /// Garde l'arbre affiché, avec sa vue, pour y revenir plus tard. Il est compressé en
    /// arrière-plan, sauf s'il l'est déjà (arbre rouvert et inchangé).
    fn stash(&mut self) {
        self.cancel_check();
        self.check_due = None;
        if !matches!(self.state, State::Ready { .. }) {
            return;
        }
        let State::Ready {
            tree,
            frozen,
            root,
            took,
            admin_hint,
            marks,
            at,
        } = std::mem::replace(&mut self.state, State::Idle)
        else {
            return;
        };
        self.kept.retain(|k| !same_root(&k.root, &root));
        let save = self.to_save(&root, &marks, took, admin_hint, at);
        let frozen = match frozen {
            Fz::Done(f) => {
                // Déjà compressé : seulement réenregistré (position du journal à jour).
                if let Some(s) = save {
                    let f2 = Arc::clone(&f);
                    std::thread::spawn(move || s.write(&f2));
                }
                Fz::Done(f)
            }
            Fz::Pending(h) => Fz::Pending(h),
            Fz::None => Fz::start(Arc::clone(&tree), save),
        };
        let tree = frozen.done().is_none().then_some(tree);
        self.kept.insert(
            0,
            Kept {
                root,
                tree,
                frozen,
                view: View {
                    took,
                    admin_hint,
                    marks,
                    at,
                    nav: std::mem::take(&mut self.nav),
                    selected: self.selected.take(),
                    expanded: self.tree_panel.take_expanded(),
                    basket: std::mem::take(&mut self.basket),
                },
            },
        );
        self.kept.truncate(KEEP);
    }

    fn cancel_check(&mut self) {
        if let Some(c) = self.checking.take() {
            c.prog.cancel.store(true, Relaxed);
        }
    }

    /// Vérifie l'arbre affiché : par le journal NTFS s'il y en a un (seuls les dossiers
    /// modifiés sont relus), sinon par une nouvelle analyse en arrière-plan. L'arbre
    /// actuel reste affiché en attendant.
    fn start_check(&mut self) {
        let State::Ready {
            tree,
            root,
            marks,
            at,
            ..
        } = &self.state
        else {
            return;
        };
        let (marks, root, method, on_disk, since) =
            (marks.clone(), root.clone(), tree.method, tree.on_disk, *at);
        // « Tous les lecteurs » : chaque lecteur est vérifié à part.
        let drives: Vec<String> = if tree.multi {
            tree.children(0).map(|c| tree.name(c).to_string()).collect()
        } else {
            Vec::new()
        };
        let prog = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let p2 = prog.clone();
        std::thread::spawn(move || {
            let cancelled = || p2.cancel.load(Relaxed);
            let shallow = |dirs: Vec<String>, top: Option<String>| -> Vec<(String, Tree)> {
                let under = |d: &str| {
                    let Some(top) = &top else { return true };
                    let d = d.to_lowercase();
                    d.trim_end_matches('\\') == top || d.starts_with(&format!("{top}\\"))
                };
                dirs.into_iter()
                    .filter(|d| under(d))
                    .take_while(|_| !cancelled())
                    .filter_map(|d| scan::scan_shallow(&d, method).ok().map(|t| (d, t)))
                    .collect()
            };
            let res = if drives.is_empty() {
                let full = |now: Vec<Mark>| match scan::scan_with_method(&root, &p2) {
                    Ok(mut t) => {
                        t.on_disk = on_disk;
                        (Checked::Full(t), now)
                    }
                    Err(e) => (Checked::Failed(e.to_string()), now),
                };
                match marks.first().map(usn::changes) {
                    Some((Changes::None, now)) => (Checked::Same, now.into_iter().collect()),
                    Some((Changes::Dirs(dirs), now)) => {
                        let top = root.to_string_lossy().trim_end_matches('\\').to_lowercase();
                        (
                            Checked::Dirs(shallow(dirs, Some(top)), Vec::new()),
                            now.into_iter().collect(),
                        )
                    }
                    // Journal recréé ou dépassé : la nouvelle position est prise avant l'analyse.
                    Some((Changes::Unknown, now)) => full(now.into_iter().collect()),
                    None => full(Vec::new()),
                }
            } else {
                let (mut now, mut dirs, mut redo) = (Vec::new(), Vec::new(), Vec::new());
                for d in drives {
                    let m = marks.iter().find(|m| drive_letter(&d) == Some(m.letter));
                    match m.map(usn::changes) {
                        Some((Changes::None, Some(n))) => now.push(n),
                        Some((Changes::Dirs(v), Some(n))) => {
                            dirs.extend(v);
                            now.push(n);
                        }
                        // Journal dépassé, ou lecteur sans journal : analysé de nouveau.
                        _ => redo.push(d),
                    }
                }
                let list = shallow(dirs, None);
                let mut drives = Vec::new();
                for d in redo {
                    if cancelled() {
                        break;
                    }
                    let m = usn::mark(&d);
                    if let Ok(mut t) = scan::scan_with_method(Path::new(&d), &p2) {
                        t.on_disk = on_disk;
                        now.extend(m);
                        drives.push((d, t));
                    }
                }
                (Checked::Dirs(list, drives), now)
            };
            let _ = tx.send(res);
        });
        self.checking = Some(Check {
            rx,
            prog,
            epoch: self.epoch,
            since,
        });
    }

    /// Analyse en entier les dossiers créés depuis l'analyse.
    fn start_deep(&mut self, dirs: Vec<String>, now: Vec<Mark>, since: Instant) {
        let on_disk = self.tree().is_some_and(|t| t.on_disk);
        let prog = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let p2 = prog.clone();
        std::thread::spawn(move || {
            let list = dirs
                .into_iter()
                .filter_map(|d| {
                    let mut t = scan::scan_with_method(Path::new(&d), &p2).ok()?;
                    t.on_disk = on_disk;
                    Some((d, t))
                })
                .collect();
            let _ = tx.send((Checked::Deep(list), now));
        });
        self.checking = Some(Check {
            rx,
            prog,
            epoch: self.epoch,
            since,
        });
    }

    /// Résultat de la vérification, appliqué quand aucune suppression, aucun rafraîchissement
    /// ni aucun renommage n'est en cours (ils désignent des nœuds par leur numéro).
    fn poll_check(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.checking else { return };
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.deleting.is_some() || self.refreshing.is_some() || self.renaming.is_some() {
            return;
        }
        let Ok((res, now)) = c.rx.try_recv() else {
            return;
        };
        let Some(c) = self.checking.take() else {
            return;
        };
        if c.epoch != self.epoch {
            // L'arbre a changé pendant la vérification (suppression, renommage…) : on recommence.
            self.start_check();
            return;
        }
        let mut deep = Vec::new();
        let res = match res {
            Checked::Dirs(l, d) if l.is_empty() && d.is_empty() => Checked::Same,
            r => r,
        };
        match res {
            Checked::Same => {
                self.notify(
                    trf(
                        "À jour : rien n'a changé depuis l'analyse (il y a {})",
                        &[&fmt_age(c.since.elapsed())],
                    ),
                    false,
                );
            }
            Checked::Dirs(list, drives) => {
                let n = list.len();
                let redone = !drives.is_empty();
                self.regraft(drives);
                deep = self.apply_shallow(list);
                let msg = if n == 0 && redone {
                    tr("Mis à jour : nouvelle analyse terminée").to_string()
                } else if n == 1 {
                    tr("Mis à jour : 1 dossier modifié depuis l'analyse").to_string()
                } else {
                    trf(
                        "Mis à jour : {} dossiers modifiés depuis l'analyse",
                        &[&fmt_count(n as u64)],
                    )
                };
                self.notify(msg, false);
            }
            Checked::Deep(list) => {
                if let State::Ready { tree, frozen, .. } = &mut self.state {
                    *frozen = Fz::None;
                    let tree = Arc::make_mut(tree);
                    for (p, sub) in list {
                        if let Some(at) = tree.find(&p) {
                            tree.graft(at, sub);
                        }
                    }
                }
                self.tree_changed();
            }
            Checked::Full(t) => {
                self.replace_tree(t);
                self.notify(tr("Mis à jour : nouvelle analyse terminée").into(), false);
            }
            Checked::Failed(e) => {
                self.notify(e, true);
                return;
            }
        }
        if let State::Ready { marks, at, .. } = &mut self.state {
            marks.clone_from(&now);
            *at = Instant::now();
        }
        if !deep.is_empty() {
            self.start_deep(deep, now, Instant::now());
        }
    }

    /// Arbre sorti de l'état le temps d'une mise à jour (pour remettre les numéros à jour
    /// dans la vue pendant qu'on le lit).
    fn take_tree(&mut self) -> Option<Tree> {
        let State::Ready { tree, frozen, .. } = &mut self.state else {
            return None;
        };
        *frozen = Fz::None;
        let t = std::mem::replace(tree, Arc::new(Builder::new("").finish(Method::Walk)));
        Some(Arc::unwrap_or_clone(t))
    }

    fn put_tree(&mut self, t: Tree) {
        if let State::Ready { tree: slot, .. } = &mut self.state {
            *slot = Arc::new(t);
        }
    }

    /// Remplace des lecteurs entiers de « tous les lecteurs » par leur nouvelle analyse,
    /// en gardant la vue (par les chemins).
    fn regraft(&mut self, drives: Vec<(String, Tree)>) {
        if drives.is_empty() {
            return;
        }
        let Some(mut t) = self.take_tree() else {
            return;
        };
        for (p, sub) in drives {
            if let Some(at) = t.find(&p) {
                t.graft(at, sub);
            }
        }
        // Les anciens nœuds restent rattachés à leurs anciens parents : leur chemin se lit
        // encore, et désigne le nouveau nœud.
        self.remap(&|x| {
            let b = x & !FILES_BIT;
            if t.is_alive(b) {
                return Some(x);
            }
            t.find(&t.path(b)).map(|n| n | (x & FILES_BIT))
        });
        self.put_tree(t);
        self.tree_changed();
    }

    /// Nouveaux numéros des nœuds référencés par la vue (`None` : disparu).
    fn remap(&mut self, f: &dyn Fn(u32) -> Option<u32>) {
        self.nav.remap(f);
        self.selected = self.selected.and_then(f);
        self.tree_panel.remap(f);
        self.basket = self.basket.iter().filter_map(|&b| f(b)).collect();
        self.undo = None;
        self.flash = None;
        self.preview_last = None;
        self.confirm = None;
        self.denied_list = None;
    }

    /// Applique le nouveau contenu direct des dossiers modifiés. Renvoie les dossiers créés
    /// depuis l'analyse, à analyser en entier.
    fn apply_shallow(&mut self, list: Vec<(String, Tree)>) -> Vec<String> {
        let Some(mut t) = self.take_tree() else {
            return Vec::new();
        };
        let mut moved: HashMap<u32, u32> = HashMap::new();
        let mut fresh = Vec::new();
        for (path, sub) in &list {
            let Some(at) = t.find(path) else { continue };
            let (m, f) = t.graft_shallow(at, sub);
            moved.extend(m);
            fresh.extend(f.into_iter().map(|id| t.path(id)));
        }
        self.remap(&|x| {
            let mut y = x & !FILES_BIT;
            while let Some(&z) = moved.get(&y) {
                y = z;
            }
            t.is_alive(y).then_some(y | (x & FILES_BIT))
        });
        self.put_tree(t);
        self.tree_changed();
        // Un dossier créé dans un autre dossier créé est déjà compris dans celui-ci.
        fresh.sort_unstable_by_key(|p| p.to_lowercase());
        let mut out: Vec<String> = Vec::new();
        for p in fresh {
            let under = out.last().is_some_and(|q| {
                p.to_lowercase()
                    .starts_with(&format!("{}\\", q.trim_end_matches('\\').to_lowercase()))
            });
            if !under {
                out.push(p);
            }
        }
        out
    }

    /// Remplace l'arbre par une nouvelle analyse en gardant la vue (par les chemins).
    fn replace_tree(&mut self, new: Tree) {
        let Some(old) = self.take_tree() else { return };
        self.remap(&|x| {
            let b = x & !FILES_BIT;
            if !old.is_alive(b) {
                return None;
            }
            new.find(&old.path(b)).map(|n| n | (x & FILES_BIT))
        });
        self.put_tree(new);
        self.tree_changed();
    }

    /// Résultat du scan en cours, s'il est arrivé.
    fn poll_scan(&mut self, ctx: &egui::Context) {
        let State::Scanning {
            rx,
            root,
            started,
            admin_hint,
            marks,
            restore,
            ..
        } = &mut self.state
        else {
            return;
        };
        let Ok(res) = rx.try_recv() else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        let (took, root, admin_hint, marks, restore) = (
            started.elapsed(),
            root.clone(),
            *admin_hint,
            std::mem::take(marks),
            restore.take(),
        );
        let o = match res {
            Ok(o) => o,
            Err(e) => {
                self.error = (!matches!(e, ScanError::Cancelled)).then(|| e.to_string());
                self.state = State::Idle;
                return;
            }
        };
        if let Some(out) = std::env::var_os("DISKRAY_BENCH") {
            write_bench(&out, &o.tree, took);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // La vue n'est remise que sur l'arbre décompressé (pas sur une nouvelle analyse).
        let restore = restore.filter(|_| o.frozen.is_some());
        let now = Instant::now();
        let (took, admin_hint, at, marks) = match (&restore, o.saved) {
            (Some(v), _) => (v.took, v.admin_hint, v.at, v.marks.clone()),
            (None, Some((t, h, age))) => (t, h, now.checked_sub(age).unwrap_or(now), Vec::new()),
            (None, None) => (took, admin_hint, now, marks),
        };
        // Arbre enregistré ou gardé : les exclusions ajoutées depuis s'appliquent aussi.
        let mut o = o;
        if exclude::apply(&mut o.tree, &exclude::rules()) > 0 {
            o.frozen = None;
        }
        let marks = o.marks.unwrap_or(marks);
        self.history = saved::history(&root.to_string_lossy());
        self.state = State::Ready {
            tree: Arc::new(o.tree),
            frozen: o.frozen.map_or(Fz::None, Fz::Done),
            root,
            took,
            admin_hint,
            marks,
            at,
        };
        if let Some(v) = restore {
            self.nav = v.nav;
            self.selected = v.selected;
            self.tree_panel.set_expanded(v.expanded);
            self.basket = v.basket;
        }
        if o.verify {
            self.schedule_check();
        }
        self.drives = sys::drives();
        self.distros = linux::distros();
    }

    fn tree(&self) -> Option<&Tree> {
        match &self.state {
            State::Ready { tree, .. } => Some(&**tree),
            _ => None,
        }
    }

    /// L'arbre a changé : images, filtre et pistes à recalculer.
    fn tree_changed(&mut self) {
        if let State::Ready { frozen, .. } = &mut self.state {
            *frozen = Fz::None;
        }
        self.epoch += 1;
        self.map.invalidate();
        self.part.invalidate();
    }

    /// Relance diskray en admin sur `root` (fenêtre UAC), puis ferme celui-ci.
    fn relaunch_admin(&mut self, root: &Path, ctx: &egui::Context) {
        // « "C:\" » serait lu comme « C:" » : la barre finale échapperait le guillemet.
        let arg = root.to_string_lossy().trim_end_matches('\\').to_string();
        if sys::relaunch_admin(&format!("\"{arg}\"")) {
            self.state.cancel();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            self.notify(tr("Relance en admin refusée ou annulée").into(), true);
        }
    }

    fn reveal_in_tree(&mut self, n: u32) {
        if let State::Ready { tree, .. } = &self.state {
            self.tree_panel.reveal(tree, n);
        }
    }

    fn go(&mut self, n: u32) {
        self.nav.go(n);
        self.tree_panel.expand(n);
        self.reveal_in_tree(n);
    }

    /// Navigation à la souris : zoom animé sur la carte.
    fn go_animated(&mut self, n: u32) {
        let view = self.nav.view;
        if self.mode == Mode::Map
            && self.motion
            && let State::Ready { tree: t, .. } = &self.state
        {
            if t.is_ancestor(view, n) && n != view {
                self.map.zoom_in_from(t, n);
            } else if t.is_ancestor(n, view) && n != view {
                self.map.zoom_out_from(view);
            }
        }
        self.go(n);
    }

    fn nav_up(&mut self, animated: bool) {
        if let Some(p) = self.tree().map(|t| t.parent(self.nav.view))
            && p != NONE
        {
            if animated {
                self.go_animated(p);
            } else {
                self.go(p);
            }
        }
    }

    fn nav_step(&mut self, forward: bool) {
        let n = if forward {
            self.nav.forward()
        } else {
            self.nav.back()
        };
        if let Some(n) = n {
            self.reveal_in_tree(n);
        }
    }

    /// Montre `n` : son dossier affiché, sélectionné, contour clignotant.
    fn jump(&mut self, n: u32) {
        let Some(t) = self.tree() else { return };
        let dir = if n == 0 { 0 } else { t.parent(n) };
        if dir != self.nav.view {
            self.go(dir);
        }
        self.selected = Some(n);
        self.reveal_in_tree(n);
        self.flash = Some((n, Instant::now()));
    }

    fn check_updates(&mut self, manual: bool) {
        if matches!(self.upd, Upd::Checking { .. } | Upd::Installing { .. }) {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(update::check());
        });
        self.upd = Upd::Checking { rx, manual };
    }

    fn install_update(&mut self) {
        let Upd::Available(rel) = &self.upd else {
            return;
        };
        let rel = rel.clone();
        let prog = Arc::new(update::Progress::default());
        let (tx, rx) = channel();
        let (r2, p2) = (rel.clone(), prog.clone());
        std::thread::spawn(move || {
            let _ = tx.send(update::install(&r2, &p2));
        });
        self.upd = Upd::Installing { rel, prog, rx };
    }

    fn poll_update(&mut self, ctx: &egui::Context) {
        let mut note = None;
        let next = match &self.upd {
            Upd::Checking { rx, manual } => match rx.try_recv() {
                Ok(Ok(Some(rel))) => Some(Upd::Available(rel)),
                Ok(Ok(None)) => {
                    if *manual {
                        note = Some((trf("diskray {} est à jour", &[&update::VERSION]), false));
                    }
                    Some(Upd::None)
                }
                Ok(Err(e)) => {
                    if *manual {
                        note = Some((
                            trf("Vérification des mises à jour impossible : {}", &[&e]),
                            true,
                        ));
                    }
                    Some(Upd::None)
                }
                Err(_) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    None
                }
            },
            Upd::Installing { rel, rx, .. } => match rx.try_recv() {
                Ok(Ok(_)) => Some(Upd::Installed(rel.version.clone())),
                Ok(Err(msg)) => Some(Upd::Failed {
                    msg,
                    page: Some(rel.page.clone()),
                }),
                Err(_) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    None
                }
            },
            _ => None,
        };
        if let Some(u) = next {
            self.upd = u;
        }
        if let Some((m, err)) = note {
            self.notify(m, err);
        }
    }

    /// Bandeau sous la barre du haut : nouvelle version, téléchargement, redémarrage.
    fn update_bar(&mut self, ui: &mut egui::Ui) {
        if matches!(self.upd, Upd::None | Upd::Checking { .. }) {
            return;
        }
        let mut act = None;
        egui::Panel::top("maj")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(12, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let txt = |s: String| RichText::new(s).size(13.0).color(TEXT);
                    match &self.upd {
                        Upd::Available(r) => {
                            ui.label(txt(trf(
                                "diskray {} est disponible (version actuelle : {})",
                                &[&r.version, &update::VERSION],
                            )));
                            if ui
                                .button(RichText::new(tr("Installer")).color(ACCENT))
                                .clicked()
                            {
                                act = Some(UpdAct::Install);
                            }
                            if ui.button(tr("Nouveautés")).clicked() {
                                act = Some(UpdAct::Page(r.page.clone()));
                            }
                            if ui.button(tr("Plus tard")).clicked() {
                                act = Some(UpdAct::Later);
                            }
                        }
                        Upd::Installing { rel, prog, .. } => {
                            ui.spinner();
                            let (d, t) = (prog.done.load(Relaxed), prog.total.load(Relaxed));
                            let mut s = trf("Téléchargement de diskray {}…", &[&rel.version]);
                            if let Some(pct) = (d.min(t) * 100).checked_div(t) {
                                s += &format!(" {pct} %");
                            }
                            ui.label(txt(s));
                        }
                        Upd::Installed(v) => {
                            ui.label(txt(trf(
                                "diskray {} est installé et démarrera au prochain lancement",
                                &[v],
                            )));
                            if ui
                                .button(RichText::new(tr("Redémarrer maintenant")).color(ACCENT))
                                .clicked()
                            {
                                act = Some(UpdAct::Restart);
                            }
                            if ui.button(tr("Plus tard")).clicked() {
                                act = Some(UpdAct::Later);
                            }
                        }
                        Upd::Failed { msg, page } => {
                            ui.label(
                                RichText::new(trf("Mise à jour impossible : {}", &[msg]))
                                    .size(13.0)
                                    .color(DANGER),
                            );
                            if let Some(p) = page
                                && ui.button(tr("Page de la release")).clicked()
                            {
                                act = Some(UpdAct::Page(p.clone()));
                            }
                            if ui.button(tr("Fermer")).clicked() {
                                act = Some(UpdAct::Later);
                            }
                        }
                        _ => {}
                    }
                });
            });
        match act {
            Some(UpdAct::Install) => self.install_update(),
            Some(UpdAct::Later) => self.upd = Upd::None,
            Some(UpdAct::Page(p)) => sys::open_folder(&p),
            Some(UpdAct::Restart) => {
                let args: Vec<String> = self
                    .state
                    .root()
                    .map(|r| r.to_string_lossy().into_owned())
                    .into_iter()
                    .collect();
                if update::relaunch(&args) {
                    self.state.cancel();
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    self.notify(
                        tr("Relance impossible : ferme et rouvre diskray").into(),
                        true,
                    );
                }
            }
            None => {}
        }
    }

    fn notify(&mut self, msg: String, err: bool) {
        self.notice = Some((msg, err, Instant::now()));
    }

    /// Ajoute `n` à la sélection, ou l'en retire. Pas de doublon imbriqué.
    fn toggle_mark(&mut self, n: u32) {
        let State::Ready { tree: t, .. } = &self.state else {
            return;
        };
        if let Some(i) = self.basket.iter().position(|&x| x == n) {
            self.basket.remove(i);
            return;
        }
        if !t.can_delete(n) {
            return;
        }
        if let Some(&a) = self.basket.iter().find(|&&x| t.is_ancestor(x, n)) {
            self.notice = Some((
                trf("Déjà dans la sélection avec {}", &[&t.name(a)]),
                false,
                Instant::now(),
            ));
            return;
        }
        let basket = std::mem::take(&mut self.basket);
        self.basket = basket
            .into_iter()
            .filter(|&x| !t.is_ancestor(n, x))
            .collect();
        self.basket.push(n);
    }

    /// Met dans la sélection tout ce qui n'y est pas déjà (directement ou par un dossier parent).
    fn mark_all(&mut self, nodes: &[u32]) {
        let State::Ready { tree: t, .. } = &self.state else {
            return;
        };
        let mut added = 0;
        for &n in nodes {
            if !t.can_delete(n) || self.basket.iter().any(|&x| t.is_ancestor(x, n)) {
                continue;
            }
            self.basket.retain(|&x| !t.is_ancestor(n, x));
            self.basket.push(n);
            added += 1;
        }
        let msg = if added == 1 {
            tr("1 élément ajouté à la sélection").to_string()
        } else {
            trf("{} éléments ajoutés à la sélection", &[&added])
        };
        self.notify(msg, false);
    }

    fn apply_actions(&mut self, ctx: &egui::Context) {
        for a in std::mem::take(&mut self.actions) {
            let Some(t) = self.tree() else { return };
            match a {
                Action::Select(n, from_map) => {
                    self.selected = Some(n);
                    if from_map {
                        self.reveal_in_tree(n);
                    }
                }
                Action::Go(n) => self.go_animated(n),
                Action::Toggle(n) => self.tree_panel.toggle(n),
                Action::Open(n) => {
                    let dir = if t.kind(n) == Kind::File {
                        t.path(t.parent(n))
                    } else {
                        t.path(n)
                    };
                    sys::open_folder(&dir);
                }
                Action::Reveal(n) => {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(format!("/select,{}", t.path(n)))
                        .spawn();
                }
                Action::Copy(n) => ctx.copy_text(t.path(n)),
                Action::ScanInside(n) => {
                    let p = PathBuf::from(t.path(n));
                    self.open(&p);
                    return; // l'arbre a changé : les actions restantes n'ont plus de sens
                }
                Action::AskDelete(n, recycle) => {
                    if t.can_delete(n) && self.deleting.is_none() {
                        self.selected = Some(n);
                        self.confirm = Some(Confirm::One(n, recycle));
                    }
                }
                Action::Mark(n) => self.toggle_mark(n),
                Action::MarkRange(n) => match self.selected {
                    Some(a) if a != n => {
                        let nodes = self.tree_panel.range(t, a, n);
                        self.mark_all(&nodes);
                    }
                    _ => self.toggle_mark(n),
                },
                Action::Refresh(n) => self.start_refresh(n),
                Action::Preview(n) => {
                    self.selected = Some(n);
                    self.preview_last = Some(n);
                    self.preview = true;
                }
                Action::Exclude(n) => {
                    let mut v = self.exclusions.clone();
                    v.push(t.path(n));
                    self.set_exclusions(v);
                    return; // l'arbre a changé
                }
                Action::Export(n) => self.export(n, 0),
                Action::Rename(n) => {
                    if t.can_delete(n) {
                        let name = t.name(n).to_string();
                        self.selected = Some(n);
                        self.renaming = Some((n, name, None));
                    }
                }
            }
        }
    }

    fn start_delete(&mut self, nodes: &[u32], recycle: bool) {
        let Some(t) = self.tree() else { return };
        let items: Vec<Gone> = nodes
            .iter()
            .map(|&n| (n, t.path(n), t.size(n), t.totals(n)))
            .collect();
        let paths: Vec<String> = items.iter().map(|i| i.1.clone()).collect();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = paths
                .iter()
                .map(|p| {
                    sys::delete(p, recycle).map_err(|e| Box::new(diskray::blocked::explain(p, &e)))
                })
                .collect();
            let _ = tx.send(r);
        });
        self.deleting = Some(Deleting {
            items,
            recycle,
            rx,
            progress: None,
        });
    }

    /// Suppression définitive forcée (admin) de `n`, avec sa progression.
    fn start_force(&mut self, n: u32) {
        let Some(t) = self.tree() else { return };
        let item: Gone = (n, t.path(n), t.size(n), t.totals(n));
        let total = t.files(n).max(1);
        let path = item.1.clone();
        let done = Arc::new(AtomicU64::new(0));
        let d2 = done.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = diskray::force::force_delete(&path, &d2)
                .map_err(|e| Box::new(diskray::blocked::explain(&path, &e)));
            let _ = tx.send(vec![r]);
        });
        self.deleting = Some(Deleting {
            items: vec![item],
            recycle: false,
            rx,
            progress: Some((done, total)),
        });
    }

    fn poll_delete(&mut self) {
        let Some(d) = &self.deleting else { return };
        let Ok(res) = d.rx.try_recv() else { return };
        let Some(d) = self.deleting.take() else {
            return;
        };
        let mut done: Vec<Gone> = Vec::new();
        let mut errors = Vec::new();
        // Suppression définitive d'un dossier arrêtée en route : une partie est déjà effacée.
        let mut partial = None;
        for (item, r) in d.items.into_iter().zip(res) {
            match r {
                Ok(()) => done.push(item),
                Err(e) => {
                    if !d.recycle && self.tree().is_some_and(|t| t.kind(item.0) == Kind::Dir) {
                        partial.get_or_insert(item.0);
                    }
                    errors.push(*e);
                }
            }
        }
        if let State::Ready { tree, frozen, .. } = &mut self.state {
            *frozen = Fz::None;
            let tree = Arc::make_mut(tree);
            for g in &done {
                tree.remove(g.0);
                if tree.is_ancestor(g.0, self.nav.view) {
                    self.nav.view = tree.parent(g.0);
                }
            }
            self.nav.retain(|x| x == 0 || tree.logical(x) > 0);
            let t = &*tree;
            self.basket
                .retain(|&b| !done.iter().any(|g| t.is_ancestor(g.0, b)));
        }
        if !done.is_empty() {
            self.selected = None;
            self.tree_changed();
            self.drives = sys::drives();
            let freed: u64 = done.iter().map(|g| g.2).sum();
            let msg = if done.len() == 1 {
                trf(
                    "Supprimé : {} ({} libérés)",
                    &[&done[0].1, &fmt_size(freed)],
                )
            } else {
                trf(
                    "{} éléments supprimés ({} libérés)",
                    &[&done.len(), &fmt_size(freed)],
                )
            };
            self.notify(msg, false);
            let undoable: Vec<Gone> = done
                .into_iter()
                .filter(|g| diskray::paths::drive_of(&g.1).is_some())
                .collect();
            if d.recycle && !undoable.is_empty() {
                self.undo = Some(Undo {
                    items: undoable,
                    at: Instant::now(),
                    rx: None,
                });
            }
        }
        if !errors.is_empty() {
            let msg = if errors.len() == 1 {
                trf("Suppression impossible : {}", &[&errors[0].path])
            } else {
                trf("{} suppressions impossibles", &[&errors.len()])
            };
            self.notify(msg, true);
            self.blocked.extend(errors);
            self.blocked_recycle = d.recycle;
            if let Some(n) = partial {
                self.start_refresh(n);
            }
        }
    }

    /// Ctrl+Z ou « Annuler » : remet en place depuis la Corbeille.
    fn start_undo(&mut self) {
        let Some(u) = &mut self.undo else { return };
        if u.rx.is_some() || u.at.elapsed().as_secs_f32() > UNDO_SECS {
            return;
        }
        let paths: Vec<String> = u.items.iter().map(|g| g.1.clone()).collect();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = paths.iter().map(|p| sys::restore_recycled(p)).collect();
            let _ = tx.send(r);
        });
        u.rx = Some(rx);
    }

    fn poll_undo(&mut self) {
        let Some(u) = &self.undo else { return };
        let Some(rx) = &u.rx else {
            if u.at.elapsed().as_secs_f32() > UNDO_SECS {
                self.undo = None;
            }
            return;
        };
        let Ok(res) = rx.try_recv() else { return };
        let Some(u) = self.undo.take() else { return };
        let mut back = 0;
        let mut errors = Vec::new();
        if let State::Ready { tree, frozen, .. } = &mut self.state {
            *frozen = Fz::None;
            let tree = Arc::make_mut(tree);
            for (g, r) in u.items.iter().zip(res) {
                match r {
                    Ok(()) => {
                        tree.restore(g.0, g.3);
                        back += 1;
                    }
                    Err(e) => errors.push(trf("Échec pour {} : {}", &[&g.1, &e])),
                }
            }
        }
        if back > 0 {
            self.tree_changed();
            self.drives = sys::drives();
            let msg = if back == 1 {
                trf("Remis en place : {}", &[&u.items[0].1])
            } else {
                trf("{} éléments remis en place", &[&back])
            };
            self.notify(msg, false);
        }
        if !errors.is_empty() {
            self.notify(errors.join(" · "), true);
        }
    }

    /// Rescanne le dossier `n` seulement (F5, menu) ; la racine relance un scan complet.
    fn start_refresh(&mut self, n: u32) {
        let Some(t) = self.tree() else { return };
        if t.method.is_image() || self.refreshing.is_some() {
            return;
        }
        let n = if t.kind(n) == Kind::Dir {
            n
        } else {
            t.parent(n)
        };
        if n == 0 {
            if let Some(r) = self.state.root().map(Path::to_path_buf) {
                self.start_scan(&r);
            }
            return;
        }
        let path = t.path(n);
        let on_disk = t.on_disk;
        let prog = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let (p2, r2) = (prog.clone(), PathBuf::from(&path));
        std::thread::spawn(move || {
            let r = scan::scan_with_method(&r2, &p2).map(|mut t| {
                t.on_disk = on_disk;
                t
            });
            let _ = tx.send(r);
        });
        self.refreshing = Some(Refresh {
            node: n,
            path,
            prog,
            rx,
        });
    }

    fn poll_refresh(&mut self) {
        let Some(r) = &self.refreshing else { return };
        let Ok(res) = r.rx.try_recv() else { return };
        let Some(r) = self.refreshing.take() else {
            return;
        };
        let sub = match res {
            Ok(s) => s,
            Err(ScanError::Cancelled) => return,
            Err(e) => {
                self.notify(e.to_string(), true);
                return;
            }
        };
        let State::Ready { tree, frozen, .. } = &mut self.state else {
            return;
        };
        *frozen = Fz::None;
        let tree = Arc::make_mut(tree);
        let at = r.node;
        tree.graft(at, sub);
        let t = &*tree;
        // L'ancien contenu est détaché : on oublie tout ce qui y pointait.
        let gone = |x: u32| x != at && t.is_ancestor(at, x);
        if gone(self.nav.view) {
            self.nav.view = at;
        }
        self.nav.retain(|x| !gone(x));
        if self.selected.is_some_and(gone) {
            self.selected = None;
        }
        self.basket.retain(|&b| !gone(b));
        self.undo = None;
        self.flash = None;
        self.tree_changed();
        self.notify(trf("Rafraîchi : {}", &[&r.path]), false);
    }

    /// Filtre et pistes à jour avec le texte et l'arbre.
    fn update_filter(&mut self) {
        let State::Ready { tree, .. } = &self.state else {
            return;
        };
        let key = (
            self.finder.text.trim().to_string(),
            tree.on_disk,
            self.epoch,
        );
        if self.filter_key.as_ref() != Some(&key) {
            match Filter::parse(&key.0) {
                Ok(f) if !f.is_empty() => {
                    self.mask = Some(filter::apply_with(
                        tree,
                        &f,
                        now(),
                        self.verified.as_deref(),
                    ));
                    self.filter_err = None;
                }
                Ok(_) => {
                    self.mask = None;
                    self.filter_err = None;
                }
                Err(e) => {
                    self.mask = None;
                    self.filter_err = Some(e);
                }
            }
            self.mask_gen += 1;
            self.filter_key = Some(key);
        }
        let fk = (self.nav.view, self.epoch);
        if self.nav.view != 0 && self.folder_exts.as_ref().is_none_or(|f| f.0 != fk) {
            self.folder_exts = Some((fk, tree.exts_under(self.nav.view)));
        }
        // Pistes de ménage : un parcours complet de l'arbre (centaines de ms sur un grand
        // lecteur), en arrière-plan.
        let tk = (self.epoch, tree.on_disk);
        if self.tips_key != Some(tk) && self.tips_job.as_ref().is_none_or(|j| j.0 != tk) {
            let (t, (tx, rx), at) = (Arc::clone(tree), channel(), now());
            std::thread::spawn(move || {
                let _ = tx.send(filter::tips(&t, at));
            });
            self.tips_job = Some((tk, rx));
        }
        if let Some((k, rx)) = &self.tips_job
            && let Ok(v) = rx.try_recv()
        {
            self.tips = v;
            self.tips_key = Some(*k);
            self.tips_job = None;
        }
    }

    /// Élément montré par l'aperçu : survolé, sinon le dernier montré, sinon la sélection.
    fn preview_target(&self) -> Option<u32> {
        let hovered = match self.mode {
            Mode::Map => self.map.hovered,
            _ => self.part.hovered,
        };
        hovered.or(self.preview_last).or(self.selected)
    }

    /// Flèches : case voisine sur la carte ; frère, parent ou enfant ailleurs.
    fn arrow(&mut self, dir: Vec2) {
        let Some(t) = self.tree() else { return };
        let next = if self.mode == Mode::Map {
            self.map.neighbor(self.selected, dir)
        } else {
            let view = self.nav.view;
            match self
                .selected
                .filter(|&s| s != view && t.is_ancestor(view, s))
            {
                None => t.kids(view).first().copied(),
                Some(s) if dir.y < 0.0 => Some(t.parent(s)).filter(|&p| p != view),
                Some(s) if dir.y > 0.0 => t.kids(s).first().copied(),
                Some(s) => {
                    let sib = t.kids(t.parent(s));
                    let i = sib.iter().position(|&x| x == s).unwrap_or(0);
                    if dir.x > 0.0 {
                        sib.get(i + 1).copied()
                    } else {
                        i.checked_sub(1).and_then(|j| sib.get(j).copied())
                    }
                }
            }
        };
        if let Some(n) = next {
            self.selected = Some(n);
            self.reveal_in_tree(n);
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        self.zoom_keys(ctx);
        if self.confirm.is_some() || self.renaming.is_some() {
            return;
        }
        // Ctrl+F marche même quand un champ a le focus.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
            self.finder.focus();
        }
        // Ctrl+B et Ctrl+Alt+B, comme dans VS Code ; marchent aussi depuis un champ.
        let alt_cmd = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
        if ctx.input_mut(|i| i.consume_key(alt_cmd, egui::Key::B)) {
            self.toggle_panel(1);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::B)) {
            self.toggle_panel(0);
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        struct Keys {
            up: bool,
            back: bool,
            fwd: bool,
            del: bool,
            shift: bool,
            space: bool,
            help: bool,
            mark: bool,
            enter: bool,
            undo: bool,
            refresh: bool,
            rename: bool,
            escape: bool,
            arrow: Option<Vec2>,
        }
        let k = ctx.input(|i| {
            // Sous Windows, egui convertit Maj+Suppr en « Couper » : on le traite
            // comme une suppression définitive.
            let cut = i.events.iter().any(|e| matches!(e, egui::Event::Cut));
            let plain = !i.modifiers.alt && !i.modifiers.command;
            let arrow = [
                (egui::Key::ArrowLeft, Vec2::new(-1.0, 0.0)),
                (egui::Key::ArrowRight, Vec2::new(1.0, 0.0)),
                (egui::Key::ArrowUp, Vec2::new(0.0, -1.0)),
                (egui::Key::ArrowDown, Vec2::new(0.0, 1.0)),
            ]
            .into_iter()
            .find(|(key, _)| plain && i.key_pressed(*key))
            .map(|x| x.1);
            Keys {
                up: i.key_pressed(egui::Key::Backspace),
                back: i.pointer.button_pressed(egui::PointerButton::Extra1)
                    || (i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft)),
                fwd: i.pointer.button_pressed(egui::PointerButton::Extra2)
                    || (i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight)),
                del: i.key_pressed(egui::Key::Delete) || cut,
                shift: i.modifiers.shift || cut,
                space: i.key_pressed(egui::Key::Space),
                help: i
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Text(t) if t == "?")),
                mark: plain && i.key_pressed(egui::Key::M),
                enter: i.key_pressed(egui::Key::Enter),
                undo: i.modifiers.command && i.key_pressed(egui::Key::Z),
                refresh: i.key_pressed(egui::Key::F5),
                rename: i.key_pressed(egui::Key::F2),
                escape: i.key_pressed(egui::Key::Escape),
                arrow,
            }
        });
        if k.up {
            self.nav_up(false);
        }
        if k.back {
            self.nav_step(false);
        }
        if k.fwd {
            self.nav_step(true);
        }
        if k.del
            && let Some(n) = self.selected
        {
            // Élément de la sélection : Suppr agit sur toute la sélection, comme l'Explorateur.
            if self.basket.contains(&n) && self.deleting.is_none() {
                self.confirm = Some(Confirm::Basket(!k.shift));
            } else {
                self.actions.push(Action::AskDelete(n, !k.shift));
            }
        }
        if k.space && self.tree().is_some() {
            self.preview = !self.preview;
            self.preview_last = None;
        }
        if k.help {
            self.help = !self.help;
        }
        if k.mark
            && let Some(n) = self.selected
        {
            self.toggle_mark(n);
        }
        if k.enter
            && let Some(n) = self.selected
            && self.tree().is_some_and(|t| t.has_kids(n))
            && n != self.nav.view
        {
            self.go(n);
        }
        if k.undo {
            self.start_undo();
        }
        if k.refresh {
            self.start_refresh(self.nav.view);
        }
        if k.rename
            && let Some(n) = self.selected
        {
            self.actions.push(Action::Rename(n));
        }
        if k.escape {
            if self.preview || self.help {
                self.preview = false;
                self.help = false;
            } else if !self.finder.text.is_empty() {
                self.finder.text.clear();
            } else {
                self.selected = None;
            }
        }
        if let Some(d) = k.arrow {
            self.arrow(d);
        }
    }
}

type FolderExts = Option<((u32, u64), Vec<(Ext, ExtStat)>)>;

/// Voir `App::shown_exts`.
fn folder_types<'a>(
    cache: &'a FolderExts,
    view: u32,
    epoch: u64,
    t: &'a Tree,
) -> (&'a [(Ext, ExtStat)], Option<&'a str>) {
    match cache {
        Some(((v, e), list)) if view != 0 && *v == view && *e == epoch => {
            (list, Some(t.name(view)))
        }
        _ => (&t.exts, None),
    }
}

fn zoom_file() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("diskray")
            .join("zoom.txt"),
    )
}

fn load_zoom() -> f32 {
    zoom_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|z| (0.6..=2.0).contains(z))
        .unwrap_or(1.0)
}

fn save_zoom(z: f32) {
    if let Some(f) = zoom_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, format!("{z:.2}"));
    }
}

/// Banc d'essai : DISKRAY_BENCH=fichier → ajoute une ligne de mesures (l'appli se ferme ensuite).
fn write_bench(out: &std::ffi::OsStr, tree: &Tree, took: Duration) {
    use std::io::Write;
    let m = sys::memory();
    let line = format!(
        "mft={} threads={} secs={:.2} dirs={} files={} denied={} tree={} ws={} private={} peak_private={}\n",
        tree.method == Method::Mft,
        scan::threads(Path::new(tree.name(0))),
        took.as_secs_f64(),
        tree.dirs,
        tree.files(0),
        tree.denied.len(),
        fmt_size(tree.bytes() as u64),
        fmt_size(m.working_set),
        fmt_size(m.private),
        fmt_size(m.peak_private)
    );
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

impl eframe::App for App {
    /// Enregistre l'arbre affiché et attend ceux en cours d'enregistrement.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.cancel_check();
        let save = match &self.state {
            State::Ready {
                root,
                took,
                admin_hint,
                marks,
                at,
                ..
            } => self.to_save(root, marks, *took, *admin_hint, *at),
            _ => None,
        };
        if let State::Ready { tree, frozen, .. } = &mut self.state
            && let Some(s) = save
        {
            frozen.wait();
            if let Some(f) = frozen
                .done()
                .cloned()
                .or_else(|| tree.freeze().map(Arc::new))
            {
                s.write(&f);
            }
        }
        for k in &mut self.kept {
            k.frozen.wait();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let t0 = Instant::now();
        if self.fonts_lang != i18n::lang() {
            self.fonts_lang = i18n::lang();
            style::fonts(ui.ctx());
        }
        self.draw(ui);
        slow_frame(t0);
    }
}

/// DISKRAY_SLOW_FRAMES=fichier : note les images de plus de 30 ms (interface figée).
fn slow_frame(t0: Instant) {
    use std::io::Write;
    static FILE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let took = t0.elapsed();
    if took < Duration::from_millis(30) {
        return;
    }
    if let Some(p) = FILE.get_or_init(|| std::env::var_os("DISKRAY_SLOW_FRAMES").map(PathBuf::from))
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
    {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let _ = writeln!(f, "{at} {} ms", took.as_millis());
    }
}

impl App {
    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.poll_scan(&ctx);
        self.poll_check(&ctx);
        for k in &mut self.kept {
            k.frozen.settle();
            if k.frozen.done().is_some() {
                k.tree = None; // la version compressée suffit
            }
        }
        if let State::Ready { frozen, .. } = &mut self.state {
            frozen.settle();
        }
        if self.kept.iter().any(|k| matches!(k.frozen, Fz::Pending(_))) || self.tips_job.is_some() {
            // Pour libérer l'arbre non compressé et afficher les pistes même si rien ne bouge.
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(due) = self.check_due {
            let now = Instant::now();
            if now < due {
                ctx.request_repaint_after(due - now);
            } else if self.checking.is_none() && matches!(self.state, State::Ready { .. }) {
                self.check_due = None;
                self.start_check();
            }
        }
        self.poll_update(&ctx);
        self.poll_extras();
        if self.verifying.is_some()
            || self.emptying.is_some()
            || self.exporting.is_some()
            || self.compare.as_ref().is_some_and(|c| c.rx.is_some())
        {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        if self.deleting.is_some() || self.refreshing.is_some() || self.undo.is_some() {
            self.poll_delete();
            self.poll_refresh();
            self.poll_undo();
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.mem_at.elapsed() > Duration::from_secs(1) {
            self.mem = sys::memory();
            self.mem_at = Instant::now();
        }
        ctx.request_repaint_after(Duration::from_secs(1));
        self.handle_shortcuts(&ctx);
        self.update_filter();
        if let Some((_, at)) = self.flash {
            if at.elapsed().as_secs_f32() > FLASH_SECS {
                self.flash = None;
            } else {
                ctx.request_repaint();
            }
        }

        self.dropped_files(&ctx);
        self.taskbar_progress();

        self.top_bar(ui);
        self.update_bar(ui);
        self.status_bar(ui);
        self.sidebar(ui);
        if let State::Ready { tree, .. } = &self.state {
            let mut open = self.panels[1];
            let acts = self.tree_panel.show(
                ui,
                tree,
                self.nav.view,
                self.selected,
                &self.basket,
                &mut open,
            );
            self.actions.extend(acts);
            if open != self.panels[1] {
                self.toggle_panel(1);
            }
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            Frame::new()
                .fill(CARD)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(6))
                .show(ui, |ui| self.center(ui));
        });
        self.overlays(ui);
        if self.settings_open {
            let mut open = true;
            let req = extras::Settings {
                on_disk: self.tree().map(|t| t.on_disk),
                keep_scans: self.keep_scans,
                elevated: self.elevated,
                update_check: self.upd_auto,
                exclusions: &self.exclusions.clone(),
                new_rule: &mut self.new_rule,
            }
            .show(&ctx, &mut open);
            self.settings_open = open;
            self.apply_requests(req);
        }
        self.confirm_dialog(&ctx);
        self.rename_dialog(&ctx);
        if !self.blocked.is_empty() {
            let (open, action) =
                dialogs::blocked_window(&ctx, &self.blocked, &mut self.blocked_armed);
            match action {
                Some(dialogs::BlockedAction::Force(i)) => {
                    self.blocked_armed = None;
                    if self.deleting.is_none() && i < self.blocked.len() {
                        let w = self.blocked.remove(i);
                        match self.tree().and_then(|t| t.find(&w.path)) {
                            Some(n) => self.start_force(n),
                            None => self.notify(trf("Introuvable : {}", &[&w.path]), true),
                        }
                    }
                }
                Some(dialogs::BlockedAction::Retry(i)) => {
                    if self.deleting.is_none() && i < self.blocked.len() {
                        let w = self.blocked.remove(i);
                        match self.tree().and_then(|t| t.find(&w.path)) {
                            Some(n) => self.start_delete(&[n], self.blocked_recycle),
                            None => self.notify(trf("Introuvable : {}", &[&w.path]), true),
                        }
                    }
                }
                Some(dialogs::BlockedAction::Admin) => {
                    if let Some(r) = self.state.root().map(Path::to_path_buf) {
                        self.relaunch_admin(&r, &ctx);
                    }
                }
                Some(dialogs::BlockedAction::VirtualMemory) => {
                    sys::open_folder("SystemPropertiesPerformance.exe")
                }
                Some(dialogs::BlockedAction::Copy(c)) => {
                    ctx.copy_text(c);
                    self.notify(tr("Commande copiée").into(), false);
                }
                None => {}
            }
            if !open {
                self.blocked.clear();
            }
        }
        if let Some(list) = &self.denied_list
            && !dialogs::denied_window(&ctx, list)
        {
            self.denied_list = None;
        }
        self.apply_actions(&ctx);
    }
}

impl App {
    /// Dossier (ou lecteur) glissé sur la fenêtre : on l'analyse. Un fichier : son dossier.
    fn dropped_files(&mut self, ctx: &egui::Context) {
        let (dropped, hovering) = ctx.input(|i| {
            (
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .find(|p| !p.as_os_str().is_empty()),
                !i.raw.hovered_files.is_empty(),
            )
        });
        if hovering {
            let area = ctx.content_rect();
            let p = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("depot"),
            ));
            p.rect_filled(area, 0, egui::Color32::from_black_alpha(170));
            p.rect_stroke(
                area.shrink(14.0),
                CornerRadius::same(12),
                Stroke::new(2.0, ACCENT),
                egui::StrokeKind::Inside,
            );
            p.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                tr("Déposer pour analyser"),
                egui::FontId::proportional(22.0),
                TEXT,
            );
        }
        if let Some(p) = dropped {
            let p = if p.is_file() {
                p.parent().map(Path::to_path_buf).unwrap_or(p)
            } else {
                p
            };
            self.open(&p);
        }
    }

    /// Scan en cours sur l'icône de la barre des tâches : fraction de l'espace occupé
    /// pour un lecteur entier, barre qui défile sinon.
    fn taskbar_progress(&mut self) {
        use crate::taskbar::{State as Tb, Taskbar};
        let state = match &self.state {
            State::Scanning { root, prog, .. } => {
                let roots: Vec<String> = if scan::is_all(root) {
                    self.drives
                        .iter()
                        .filter(|d| !d.removable && !d.network)
                        .map(|d| d.root.clone())
                        .collect()
                } else {
                    vec![root.to_string_lossy().into_owned()]
                };
                let used = roots
                    .iter()
                    .map(|r| {
                        let l = drive_letter(r)?;
                        self.drives
                            .iter()
                            .find(|d| drive_letter(&d.root) == Some(l))
                            .map(|d| d.total.saturating_sub(d.free))
                    })
                    .sum::<Option<u64>>();
                match used {
                    Some(u) if u > 0 => {
                        let f = prog.bytes.load(Relaxed) as f64 / u as f64;
                        Tb::Part(((f.min(0.99) * 200.0).round() / 200.0) as f32)
                    }
                    _ => Tb::Busy,
                }
            }
            _ if let Some((done, total)) =
                self.deleting.as_ref().and_then(|d| d.progress.as_ref()) =>
            {
                let f = done.load(Relaxed) as f64 / *total as f64;
                Tb::Part(((f.min(0.99) * 200.0).round() / 200.0) as f32)
            }
            _ if self.refreshing.is_some() => Tb::Busy,
            _ => Tb::None,
        };
        // La fenêtre n'est visible (et son bouton créé) qu'après les premières images :
        // nouvel essai chaque seconde tant qu'il y a quelque chose à montrer.
        if self.taskbar.is_none()
            && state != Tb::None
            && self
                .taskbar_at
                .is_none_or(|t| t.elapsed() > Duration::from_secs(1))
        {
            self.taskbar_at = Some(Instant::now());
            self.taskbar = Taskbar::new();
        }
        if let Some(t) = &mut self.taskbar {
            t.set(state);
        }
    }

    /// Types de fichiers à montrer : ceux de toute l'analyse à la racine, sinon ceux du
    /// dossier affiché (estimation) et son nom.
    fn shown_exts<'a>(&'a self, t: &'a Tree) -> (&'a [(Ext, ExtStat)], Option<&'a str>) {
        folder_types(&self.folder_exts, self.nav.view, self.epoch, t)
    }

    /// Aperçu, aide, types de fichiers, annulation.
    fn overlays(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let area = self.center_rect;
        if self.preview {
            let target = self.preview_target();
            self.preview_last = target;
            if let (Some(n), Some(t)) = (target, self.tree()) {
                self.preview = panels::preview(&ctx, area, t, n);
            }
        }
        if self.help {
            self.help = panels::help(&ctx);
        }
        if self.types_win
            && let Some(t) = self.tree()
        {
            let (exts, folder) = self.shown_exts(t);
            let (open, pick) = panels::all_types(&ctx, exts, folder, self.finder.text.trim());
            self.types_win = open;
            if let Some(f) = pick {
                self.finder.text = f;
            }
        }
        if let Some(u) = &self.undo
            && u.rx.is_none()
        {
            let left = UNDO_SECS - u.at.elapsed().as_secs_f32();
            let freed: u64 = u.items.iter().map(|g| g.2).sum();
            let text = if u.items.len() == 1 {
                trf(
                    "Envoyé à la Corbeille : {} ({})",
                    &[&u.items[0].1, &fmt_size(freed)],
                )
            } else {
                trf(
                    "{} éléments envoyés à la Corbeille ({})",
                    &[&u.items.len(), &fmt_size(freed)],
                )
            };
            if panels::undo_toast(ui, area, &text, left) {
                self.start_undo();
            }
        }
    }

    /// Ctrl+molette (et Ctrl+plus, Ctrl+moins, Ctrl+0 d'egui) : taille du texte, enregistrée.
    fn zoom_keys(&mut self, ctx: &egui::Context) {
        let d = ctx.input(|i| i.zoom_delta());
        if d != 1.0 {
            ctx.set_zoom_factor((ctx.zoom_factor() * d).clamp(0.6, 2.0));
        }
        let z = ctx.zoom_factor();
        if (z - self.zoom).abs() > 0.001 {
            self.zoom = z;
            save_zoom(z);
        }
    }

    fn rename_dialog(&mut self, ctx: &egui::Context) {
        let Some(n) = self.renaming.as_ref().map(|r| r.0) else {
            return;
        };
        let Some(old) = self.tree().map(|t| t.path(n)) else {
            self.renaming = None;
            return;
        };
        let Some((_, name, err)) = &mut self.renaming else {
            return;
        };
        match dialogs::rename(ctx, &old, name, err.as_deref()) {
            Some(false) => self.renaming = None,
            Some(true) => {
                let new = name.trim().to_string();
                let bad = new.is_empty()
                    || new == "."
                    || new == ".."
                    || new.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
                if bad {
                    *err = Some(tr("Nom invalide : il ne peut contenir aucun de ces caractères \\ / : * ? \" < > |").to_string());
                    return;
                }
                let parent = Path::new(&old)
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_default();
                let target = parent.join(&new);
                if new
                    == Path::new(&old)
                        .file_name()
                        .map(|f| f.to_string_lossy().into_owned())
                        .unwrap_or_default()
                {
                    self.renaming = None;
                    return;
                }
                // Même nom à la casse près : Windows le permet, exists() dirait oui.
                let same_ci = target.to_string_lossy().to_lowercase() == old.to_lowercase();
                if target.exists() && !same_ci {
                    *err = Some(trf("{} existe déjà", &[&new]));
                    return;
                }
                match std::fs::rename(&old, &target) {
                    Ok(()) => {
                        self.renaming = None;
                        if let State::Ready { tree, frozen, .. } = &mut self.state {
                            *frozen = Fz::None;
                            let tree = Arc::make_mut(tree);
                            tree.rename(n, &new);
                        }
                        self.tree_changed();
                        self.notify(trf("Renommé : {}", &[&target.display()]), false);
                    }
                    Err(e) => *err = Some(e.to_string()),
                }
            }
            None => {}
        }
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.confirm else {
            return;
        };
        let Some(t) = self.tree() else {
            self.confirm = None;
            return;
        };
        let (nodes, recycle, path, what, warn) = match *c {
            Confirm::One(n, recycle) => {
                let what = match t.kind(n) {
                    Kind::Dir => trf(
                        "Dossier · {} · {} fichiers",
                        &[&sizes_text(t, n), &fmt_count(t.files(n))],
                    ),
                    _ => trf("Fichier · {}", &[&sizes_text(t, n)]),
                };
                let path = t.path(n);
                let warn = diskray::blocked::warning(&path);
                (vec![n], recycle, path, what, warn)
            }
            Confirm::Basket(recycle) => {
                let mut list: Vec<String> =
                    self.basket.iter().take(6).map(|&n| t.path(n)).collect();
                if self.basket.len() > 6 {
                    list.push("…".into());
                }
                let total: u64 = self.basket.iter().map(|&n| t.size(n)).sum();
                let files: u64 = self.basket.iter().map(|&n| t.files(n)).sum();
                let what = trf(
                    "{} éléments · {} · {} fichiers",
                    &[&self.basket.len(), &fmt_size(total), &fmt_count(files)],
                );
                let warn: Vec<String> = self
                    .basket
                    .iter()
                    .filter_map(|&n| {
                        diskray::blocked::warning(&t.path(n))
                            .map(|w| format!("{} : {w}", t.name(n)))
                    })
                    .collect();
                let warn = (!warn.is_empty()).then(|| warn.join("\n"));
                (self.basket.clone(), recycle, list.join("\n"), what, warn)
            }
            Confirm::Empty(ref v) => {
                let mut list: Vec<String> = v.iter().take(6).map(|&n| t.path(n)).collect();
                if v.len() > 6 {
                    list.push("…".into());
                }
                let what = trf(
                    "{} dossiers vides, sans aucun fichier",
                    &[&fmt_count(v.len() as u64)],
                );
                let warn = tr("Chaque dossier est vérifié de nouveau sur le disque. Ceux qui contiennent un fichier, une jonction ou un lien sont gardés, comme les dossiers du système.").to_string();
                (v.clone(), false, list.join("\n"), what, Some(warn))
            }
        };
        match dialogs::confirm_delete(ctx, &path, &what, warn.as_deref(), recycle) {
            Some(true) => {
                let empty = matches!(self.confirm, Some(Confirm::Empty(_)));
                self.confirm = None;
                if empty {
                    self.start_empty(nodes);
                } else {
                    self.start_delete(&nodes, recycle);
                }
            }
            Some(false) => self.confirm = None,
            None => {}
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top")
            .frame(Frame::new().fill(BG).inner_margin(Margin {
                left: 10,
                right: 10,
                top: 8,
                bottom: 8,
            }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let big = |s: &str| RichText::new(s).size(17.0);
                    self.panel_button(ui, 0);
                    ui.add_space(4.0);
                    // Flèches dessinées : même trait que l'icône Rescanner à côté.
                    let arrow = |ui: &mut egui::Ui, can: bool, dir: Vec2, tip: &str| {
                        let b = ui.add_enabled(can, egui::Button::new(big("  ")));
                        let col = if can { TEXT } else { MUTED };
                        widgets::nav_arrow(ui.painter(), b.rect.center(), dir, col);
                        b.on_hover_text(tip).clicked()
                    };
                    if arrow(ui, self.nav.can_back(), Vec2::LEFT, tr("Précédent (Alt+←)")) {
                        self.nav_step(false);
                    }
                    if arrow(
                        ui,
                        self.nav.can_forward(),
                        Vec2::RIGHT,
                        tr("Suivant (Alt+→)"),
                    ) {
                        self.nav_step(true);
                    }
                    let can_up = self.tree().is_some_and(|t| t.parent(self.nav.view) != NONE);
                    if arrow(ui, can_up, Vec2::UP, tr("Dossier parent (Retour arrière)")) {
                        self.nav_up(true);
                    }
                    let can = self.state.root().is_some() && self.refreshing.is_none();
                    let rb = ui.add_enabled(can, egui::Button::new(big("  ")));
                    widgets::refresh_arrow(
                        ui.painter(),
                        rb.rect.center(),
                        if can { TEXT } else { MUTED },
                    );
                    let partial =
                        self.tree().is_some_and(|t| !t.method.is_image()) && self.nav.view != 0;
                    let tip = if partial {
                        tr("Rafraîchir le dossier affiché (F5)")
                    } else {
                        tr("Rescanner")
                    };
                    if rb.on_hover_text(tip).clicked() {
                        if partial {
                            self.start_refresh(self.nav.view);
                        } else if let Some(r) = self.state.root().map(Path::to_path_buf) {
                            self.start_scan(&r);
                        }
                    }
                    ui.add_space(6.0);
                    // Largeur des boutons de droite mesurée à l'image précédente.
                    let w = (ui.available_width() - self.top_right_w - 10.0).max(120.0);
                    self.address_bar(ui, w);
                    let r =
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            self.panel_button(ui, 1);
                            ui.add_space(4.0);
                            let out = extras::Bar {
                                mode: self.mode,
                                color_by: self.color_by,
                                history: &self.history,
                                since: self.compare.as_ref().map(|c| c.at),
                                settings_open: self.settings_open,
                                ready: self.tree().is_some(),
                            }
                            .show(ui);
                            let w = ui.min_rect().width();
                            self.bar_requests(out);
                            w
                        });
                    if (r.inner - self.top_right_w).abs() > 0.5 {
                        self.top_right_w = r.inner;
                        ui.ctx().request_repaint();
                    }
                });
            });
    }

    /// Fil d'Ariane, façon barre d'adresse ; champ de saisie sans arbre.
    fn address_bar(&mut self, ui: &mut egui::Ui, width: f32) {
        Frame::new()
            .fill(PANEL)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin {
                left: 10,
                right: 10,
                top: 5,
                bottom: 5,
            })
            .show(ui, |ui| {
                ui.set_width(width - 20.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let mut goto = None;
                    if let State::Ready { tree, .. } = &self.state {
                        let chain = tree.ancestors(self.nav.view);
                        let last = chain.len() - 1;
                        // Chemin trop long : il défile, calé sur la fin (le dossier affiché).
                        egui::ScrollArea::horizontal()
                            .id_salt("ariane")
                            .max_width((width - 110.0).max(60.0))
                            .stick_to_right(true)
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                            )
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    for (i, &n) in chain.iter().enumerate() {
                                        if i > 0 {
                                            ui.label(RichText::new("›").color(MUTED));
                                        }
                                        let name = tree.name(n).trim_end_matches('\\');
                                        let txt = if i == last {
                                            RichText::new(name).strong()
                                        } else {
                                            RichText::new(name)
                                        };
                                        if ui.add(egui::Button::new(txt).frame(false)).clicked() {
                                            goto = Some(n);
                                        }
                                    }
                                });
                            });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(fmt_size(tree.size(self.nav.view))).color(MUTED),
                            );
                        });
                    } else {
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut self.path_input)
                                .hint_text(tr("Chemin à analyser, par ex. C:\\Users"))
                                .frame(egui::Frame::NONE)
                                .desired_width(ui.available_width() - 90.0),
                        );
                        let go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if (ui.button(tr("Analyser")).clicked() || go)
                            && !self.path_input.trim().is_empty()
                        {
                            let p = PathBuf::from(self.path_input.trim());
                            self.open(&p);
                        }
                    }
                    if let Some(n) = goto {
                        self.go_animated(n);
                    }
                });
            });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        if self
            .notice
            .as_ref()
            .is_some_and(|n| n.2.elapsed() > Duration::from_secs(8))
        {
            self.notice = None;
        }
        let mut open_denied = false;
        let mut relaunch = false;
        egui::Panel::bottom("status")
            .frame(Frame::new().fill(BG).inner_margin(Margin { left: 12, right: 12, top: 5, bottom: 6 }))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let small = |s: &str| RichText::new(s).size(12.5).color(MUTED);
                    if let Some(d) = &self.deleting {
                        ui.add(egui::Spinner::new().size(12.0).color(ACCENT));
                        let what = if d.items.len() == 1 { d.items[0].1.clone() } else { trf("{} éléments", &[&d.items.len()]) };
                        match &d.progress {
                            Some((done, total)) => {
                                let n = done.load(Relaxed).min(*total);
                                ui.label(small(&trf(
                                    "Suppression forcée de {}… {} % ({} / {} fichiers)",
                                    &[&what, &(n * 100 / total), &fmt_count(n), &fmt_count(*total)],
                                )));
                            }
                            None => {
                                ui.label(small(&trf("Suppression de {}…", &[&what])));
                            }
                        }
                    } else if let Some(v) = &self.verifying {
                        ui.add(egui::Spinner::new().size(12.0).color(ACCENT));
                        let (done, total) = (v.prog.done.load(Relaxed), v.prog.total.load(Relaxed).max(1));
                        let pct = done * 100 / total;
                        ui.label(small(&if v.prog.step.load(Relaxed) <= 1 {
                            trf("Doublons : comparaison d'échantillons… {} %", &[&pct])
                        } else {
                            trf("Doublons : lecture des fichiers entiers… {} % ({} / {})", &[&pct, &fmt_size(done), &fmt_size(total)])
                        }));
                        if ui.add(egui::Button::new(RichText::new(tr("Annuler")).size(12.5)).frame(false)).clicked() {
                            v.prog.cancel.store(true, Relaxed);
                        }
                    } else if self.emptying.is_some() {
                        ui.add(egui::Spinner::new().size(12.0).color(ACCENT));
                        ui.label(small(tr("Suppression des dossiers vides…")));
                    } else if self.exporting.is_some() {
                        ui.add(egui::Spinner::new().size(12.0).color(ACCENT));
                        ui.label(small(tr("Export CSV…")));
                    } else if let Some(r) = &self.refreshing {
                        ui.add(egui::Spinner::new().size(12.0).color(ACCENT));
                        ui.label(small(&trf(
                            "Rafraîchissement de {}… {} dossiers",
                            &[&r.path, &fmt_count(r.prog.dirs.load(Relaxed))],
                        )));
                    } else if let Some(c) = &self.checking {
                        ui.add(egui::Spinner::new().size(12.0).color(ACCENT));
                        let d = c.prog.dirs.load(Relaxed);
                        ui.label(small(&if d == 0 {
                            tr("Vérification des modifications depuis l'analyse…").to_string()
                        } else {
                            trf("Mise à jour en arrière-plan… {} dossiers", &[&fmt_count(d)])
                        }));
                    } else if let Some((msg, err, _)) = &self.notice {
                        ui.label(RichText::new(msg).size(12.5).color(if *err { DANGER } else { OK }));
                    } else {
                        match &self.state {
                            State::Idle => {
                                ui.label(small(tr("Choisissez un lecteur ou un dossier à analyser")));
                            }
                            State::Scanning { prog, started, .. } => {
                                ui.label(small(&trf(
                                    "Analyse… {} dossiers · {} fichiers · {} · {} s",
                                    &[
                                        &fmt_count(prog.dirs.load(Relaxed)),
                                        &fmt_count(prog.files.load(Relaxed)),
                                        &fmt_size(prog.bytes.load(Relaxed)),
                                        &fnum(started.elapsed().as_secs_f64(), 0),
                                    ],
                                )));
                            }
                            State::Ready { tree, took, admin_hint, .. } => {
                                ui.label(small(&trf(
                                    "{} fichiers · {}   ·   {} dossiers analysés en {} s · arbre {}",
                                    &[
                                        &fmt_count(tree.files(self.nav.view)),
                                        &sizes_text(tree, self.nav.view),
                                        &fmt_count(tree.dirs),
                                        &fnum(took.as_secs_f64(), 1),
                                        &fmt_size(tree.bytes() as u64),
                                    ],
                                )));
                                let warn = |s: String| egui::Button::new(RichText::new(s).size(12.5).color(WARN)).frame(false);
                                if !tree.denied.is_empty() {
                                    let l = ui.add(warn(trf("·  {} dossiers inaccessibles", &[&fmt_count(tree.denied.len() as u64)])));
                                    open_denied = l.on_hover_text(tr("Voir la liste et la raison")).clicked();
                                }
                                if let (Some(label), Some(why)) = (tree.method.label(), tree.method.explanation()) {
                                    let text = format!("·  {label}");
                                    let text = if tree.method == Method::WalkWsl { RichText::new(text).size(12.5).color(WARN) } else { small(&text) };
                                    ui.label(text).on_hover_text(why);
                                }
                                if tree.method != Method::Mft
                                    && let Some(x) = admin_hint
                                {
                                    let why = format!("{}\n{}", Method::WalkNoAdmin.explanation().unwrap_or_default(), tr("Cliquer pour relancer en admin."));
                                    relaunch = ui.add(warn(format!("·  {}", trf("~{}× plus rapide en admin", &[x])))).on_hover_text(why).clicked();
                                }
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(small(&trf("RAM {} (privée {})", &[&fmt_size(self.mem.working_set), &fmt_size(self.mem.private)])))
                            .on_hover_text(tr("Mémoire de diskray : working set et mémoire privée"));
                        if self.tree().is_some()
                            && ui.add(egui::Button::new(RichText::new("?").size(13.0).color(MUTED)).frame(false)).on_hover_text(tr("Raccourcis clavier (?)")).clicked()
                        {
                            self.help = !self.help;
                        }
                    });
                });
            });
        if relaunch && let Some(r) = self.state.root().map(Path::to_path_buf) {
            self.relaunch_admin(&r, &ui.ctx().clone());
        }
        if open_denied && let Some(t) = self.tree() {
            let mut cache: HashMap<u32, String> = HashMap::new();
            let mut list: Vec<(String, String)> = t
                .denied
                .iter()
                .map(|&(n, code)| {
                    (
                        t.path(n),
                        cache
                            .entry(code)
                            .or_insert_with(|| sys::error_text(code))
                            .clone(),
                    )
                })
                .collect();
            list.sort();
            self.denied_list = Some(list);
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let current = self
            .state
            .root()
            .map(|r| r.to_string_lossy().to_uppercase());
        let tree = match &self.state {
            State::Ready { tree, .. } => Some(&**tree),
            _ => None,
        };
        let (exts, exts_folder) = tree.map_or((&[][..], None), |t| {
            folder_types(&self.folder_exts, self.nav.view, self.epoch, t)
        });
        let req = Sidebar {
            drives: &self.drives,
            distros: &self.distros,
            current,
            path_input: &mut self.path_input,
            tree,
            basket: &self.basket,
            tips: &self.tips,
            filter: self.finder.text.trim(),
            exts,
            exts_folder,
        }
        // Sans analyse, la colonne de gauche est le seul moyen d'en lancer une : toujours là.
        .show(
            ui,
            &mut (self.panels[0] || matches!(self.state, State::Idle)),
        );
        self.apply_requests(req);
    }

    /// Masque ou affiche un panneau latéral (0 : gauche, 1 : droite) et s'en souvient.
    fn toggle_panel(&mut self, i: usize) {
        self.panels[i] = !self.panels[i];
        save_panels(self.panels);
    }

    /// Bouton de la barre du haut qui masque ou affiche un panneau latéral.
    fn panel_button(&mut self, ui: &mut egui::Ui, i: usize) {
        let open = self.panels[i];
        let enabled = i == 1 || !matches!(self.state, State::Idle);
        let b = ui.add_enabled(enabled, egui::Button::new(RichText::new("  ").size(17.0)));
        let col = if !enabled {
            MUTED
        } else if b.hovered() {
            TEXT
        } else {
            TEXT.gamma_multiply(0.8)
        };
        widgets::panel_icon(ui.painter(), b.rect.center(), i == 0, open, col);
        let tip = match (i, open) {
            (0, true) => tr("Masquer le panneau de gauche (Ctrl+B)"),
            (0, false) => tr("Afficher le panneau de gauche (Ctrl+B)"),
            (_, true) => tr("Masquer le panneau de droite (Ctrl+Alt+B)"),
            (_, false) => tr("Afficher le panneau de droite (Ctrl+Alt+B)"),
        };
        if b.on_hover_text(tip).clicked() {
            self.toggle_panel(i);
        }
    }

    /// Demandes de la barre latérale et de la fenêtre Réglages.
    fn apply_requests(&mut self, req: crate::ui::sidebar::Requests) {
        if let Some(v) = req.exclusions {
            self.set_exclusions(v);
        }
        if let Some(v) = req.keep_scans {
            self.keep_scans = v;
            saved::set_enabled(v);
        }
        if req.forget_scans {
            saved::forget();
            self.notify(tr("Analyses enregistrées effacées").to_string(), false);
        }
        if let Some(v) = req.update_check {
            self.upd_auto = v;
            update::set_check_at_startup(v);
        }
        if req.check_now {
            self.check_updates(true);
        }
        if let Some(m) = req.mode {
            self.mode = m;
        }
        if let Some(c) = req.color_by {
            self.color_by = c;
        }
        if let Some(f) = req.filter {
            self.finder.text = f;
        }
        if let Some(n) = req.unmark {
            self.basket.retain(|&x| x != n);
        }
        if req.clear_basket {
            self.basket.clear();
        }
        if let Some(recycle) = req.delete_basket
            && !self.basket.is_empty()
            && self.deleting.is_none()
        {
            self.confirm = Some(Confirm::Basket(recycle));
        }
        if let Some(n) = req.goto {
            self.jump(n);
        }
        if req.all_types {
            self.types_win = true;
        }
        if let Some(l) = req.lang {
            i18n::set_lang(l);
            i18n::save(l);
            // Noms des lecteurs (« Disque local ») et raisons des dossiers inaccessibles.
            self.drives = sys::drives();
            self.denied_list = None;
            self.map.invalidate();
            self.part.invalidate();
        }
        if let (Some(v), State::Ready { tree, frozen, .. }) = (req.on_disk, &mut self.state) {
            *frozen = Fz::None;
            Arc::make_mut(tree).on_disk = v;
            self.map.invalidate();
            self.part.invalidate();
        }
        if let Some(p) = req.scan {
            self.open(&p);
        }
    }

    fn center(&mut self, ui: &mut egui::Ui) {
        let mut avail = ui.available_rect_before_wrap();
        self.center_rect = avail;
        // Le cadre couvre toute la zone, même quand le contenu est court (scan en cours).
        ui.set_min_size(avail.size());
        match &self.state {
            State::Idle => {
                let msg = match &self.error {
                    Some(e) => RichText::new(e).color(ACCENT).size(15.0),
                    None => RichText::new(tr(
                        "Cliquez sur un lecteur à gauche pour voir ce qui prend de la place",
                    ))
                    .color(MUTED)
                    .size(15.0),
                };
                ui.centered_and_justified(|ui| {
                    ui.label(msg);
                });
            }
            State::Scanning { .. } => self.scanning_screen(ui, avail),
            State::Ready { tree, .. } => {
                let busy =
                    self.verifying.is_some() || self.emptying.is_some() || self.deleting.is_some();
                let fo = self.finder.show(
                    ui,
                    tree,
                    self.mask.as_ref(),
                    self.filter_err.as_deref(),
                    busy,
                );
                let jump = fo.jump;
                let to_basket = fo
                    .to_basket
                    .then(|| self.mask.as_ref().map(|m| m.hits.clone()));
                let empty = fo
                    .delete_empty
                    .then(|| self.mask.as_ref().map(|m| empty_roots(tree, m)));
                ui.add_space(6.0);
                avail.min.y = ui.cursor().min.y;
                let (view, sel) = (self.nav.view, self.selected);
                let decor = Decor {
                    mask: self.mask.as_ref(),
                    mask_gen: self.mask_gen,
                    marked: &self.basket,
                    flash: self
                        .flash
                        .map(|(n, at)| (n, at.elapsed().as_secs_f32() / FLASH_SECS)),
                    motion: self.motion,
                    tooltips: !self.preview && !self.help,
                    delta: if self.color_by == ColorBy::Change {
                        self.compare.as_ref().and_then(|c| c.delta.as_deref())
                    } else {
                        None
                    },
                };
                let change = decor.delta.and_then(|d| match d.before(view) {
                    Before::Size(b) => Some((b, tree.size(view))),
                    _ => None,
                });
                let acts = match self.mode {
                    Mode::Map => self
                        .map
                        .show(ui, avail, tree, view, sel, self.color_by, &decor),
                    m => self
                        .part
                        .show(ui, avail, tree, view, sel, m, self.color_by, &decor),
                };
                self.actions.extend(acts);
                extras::legend(
                    ui,
                    avail,
                    self.color_by,
                    self.compare
                        .as_ref()
                        .filter(|c| c.delta.is_some())
                        .map(|c| c.at),
                    change,
                );
                if fo.verify {
                    self.start_verify();
                }
                if let Some(Some(v)) = empty
                    && !v.is_empty()
                {
                    self.confirm = Some(Confirm::Empty(v));
                }
                if let Some(n) = jump {
                    self.jump(n);
                }
                if let Some(Some(hits)) = to_basket {
                    self.mark_all(&hits);
                }
            }
        }
    }

    fn scanning_screen(&mut self, ui: &mut egui::Ui, avail: egui::Rect) {
        let State::Scanning {
            prog,
            started,
            root,
            admin_hint,
            wsl_slow,
            opening,
            ..
        } = &self.state
        else {
            return;
        };
        let (mut cancel, mut relaunch) = (false, false);
        // Ouverture d'un arbre déjà analysé : rien à compter tant qu'aucune analyse ne tourne.
        let quick = *opening && prog.dirs.load(Relaxed) == 0;
        let fmt = if quick {
            n_("Ouverture de {}…")
        } else {
            n_("Analyse de {}\n\n{} dossiers · {} fichiers · {}\n{} s")
        };
        let msg = trf(
            fmt,
            &[
                &if scan::is_all(root) {
                    self.all_roots()
                        .iter()
                        .map(|r| r[..2].to_string())
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    root.display().to_string()
                },
                &fmt_count(prog.dirs.load(Relaxed)),
                &fmt_count(prog.files.load(Relaxed)),
                &fmt_size(prog.bytes.load(Relaxed)),
                &fnum(started.elapsed().as_secs_f64(), 0),
            ],
        );
        ui.vertical_centered(|ui| {
            ui.add_space(avail.height() * 0.35);
            ui.add(egui::Spinner::new().size(28.0).color(ACCENT));
            ui.add_space(10.0);
            ui.label(RichText::new(msg).size(15.0));
            ui.add_space(10.0);
            cancel = ui.button(tr("Annuler")).clicked();
            if quick {
                return;
            }
            if *wsl_slow {
                ui.add_space(24.0);
                ui.label(RichText::new(Method::WalkWsl.explanation().unwrap_or_default()).size(13.5).color(WARN));
            }
            if let Some(x) = admin_hint {
                ui.add_space(24.0);
                ui.label(
                    RichText::new(trf(
                        "Sans droits admin, ce scan parcourt les dossiers un par un.\nEn admin, diskray lit directement la table du disque (MFT) : ~{}× plus rapide.",
                        &[x],
                    ))
                    .size(13.5)
                    .color(WARN),
                );
                ui.add_space(6.0);
                relaunch = ui.add(egui::Button::new(RichText::new(tr("Relancer en admin")).color(TEXT)).fill(PANEL)).clicked();
            }
        });
        if cancel {
            // Pas de résultat partiel : retour à l'écran d'accueil.
            self.state.cancel();
            self.state = State::Idle;
        } else if relaunch {
            let r = root.clone();
            self.relaunch_admin(&r, ui.ctx());
        }
    }
}

/// Dossiers vides trouvés par le filtre `:vides`, les plus hauts seulement, hors dossiers du
/// système.
fn empty_roots(t: &Tree, m: &Mask) -> Vec<u32> {
    t.order()
        .into_iter()
        .skip(1)
        .filter(|&i| {
            t.kind(i) == Kind::Dir
                && m.found(i)
                && !m.found(t.parent(i))
                && !diskray::empty::protected(&t.path(i))
        })
        .collect()
}

/// Nom de fichier proposé pour un export : « diskray-Users-2026-12-08.csv ».
fn export_name(t: &Tree, n: u32) -> String {
    let name: String = t
        .name(n)
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_matches('-');
    let day = extras::day(u64::from(now()));
    if name.is_empty() {
        format!("diskray-{day}.csv")
    } else {
        format!("diskray-{name}-{day}.csv")
    }
}

impl App {
    /// Retire des nœuds de l'arbre affiché (exclus, ou supprimés du disque).
    fn drop_nodes(&mut self, nodes: &[u32]) {
        if nodes.is_empty() {
            return;
        }
        if let State::Ready { tree, .. } = &mut self.state {
            let tree = Arc::make_mut(tree);
            for &n in nodes {
                tree.remove(n);
            }
            let t = &*tree;
            let alive = |x: u32| !t.ancestors(x).iter().any(|&a| t.is_gone(a));
            if !alive(self.nav.view) {
                self.nav.view = 0;
            }
            self.nav.retain(alive);
            self.basket.retain(|&b| alive(b));
            if self.selected.is_some_and(|s| !alive(s)) {
                self.selected = None;
            }
        }
        self.undo = None;
        self.tree_changed();
    }

    /// Nouvelle liste de dossiers exclus : appliquée tout de suite à l'arbre affiché.
    fn set_exclusions(&mut self, v: Vec<String>) {
        let before = self.exclusions.len();
        let rules = exclude::set(&v);
        self.exclusions = rules.lines.clone();
        let hit = self
            .tree()
            .map_or_else(Vec::new, |t| exclude::find(t, &rules));
        let n = hit.len();
        self.drop_nodes(&hit);
        if n > 0 {
            self.notify(
                trf("{} dossiers exclus des analyses", &[&fmt_count(n as u64)]),
                false,
            );
        } else if self.exclusions.len() < before {
            self.notify(
                tr("Exclusion retirée : visible à la prochaine analyse").to_string(),
                false,
            );
        }
    }

    fn bar_requests(&mut self, out: extras::BarOut) {
        if let Some(m) = out.mode {
            self.mode = m;
        }
        if let Some(c) = out.color_by {
            self.color_by = c;
        }
        if let Some(at) = out.compare {
            self.start_compare(at);
        }
        if let Some(min) = out.export {
            self.export(self.nav.view, min);
        }
        if out.settings {
            self.settings_open = !self.settings_open;
        }
    }

    /// Export CSV de `n` (enregistrement choisi par l'utilisateur), en arrière-plan.
    fn export(&mut self, n: u32, min: u64) {
        let State::Ready { tree, .. } = &self.state else {
            return;
        };
        if self.exporting.is_some() {
            return;
        }
        let Some(path) = extras::save_dialog(&export_name(tree, n)) else {
            return;
        };
        let t = Arc::clone(tree);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = std::fs::File::create(&path)
                .and_then(|f| {
                    let mut w = std::io::BufWriter::new(f);
                    // BOM : Excel lit alors les accents correctement.
                    std::io::Write::write_all(&mut w, "\u{feff}".as_bytes())?;
                    let rows = diskray::export::write_csv(&t, n, min, &mut w)?;
                    std::io::Write::flush(&mut w)?;
                    Ok(rows)
                })
                .map(|rows| (rows, path.display().to_string()))
                .map_err(|e| e.to_string());
            let _ = tx.send(r);
        });
        self.exporting = Some(rx);
    }

    fn start_verify(&mut self) {
        let State::Ready { tree, .. } = &self.state else {
            return;
        };
        let t = Arc::clone(tree);
        let prog = Arc::new(dupes::Progress::default());
        let p2 = Arc::clone(&prog);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let groups = filter::dup_candidates(&t);
            let _ = tx.send(dupes::verify(groups, &p2));
        });
        self.verifying = Some(Verifying { prog, rx });
    }

    fn start_empty(&mut self, nodes: Vec<u32>) {
        let Some(t) = self.tree() else { return };
        let list: Vec<(u32, String)> = nodes.into_iter().map(|n| (n, t.path(n))).collect();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = list
                .into_iter()
                .map(|(n, p)| {
                    let (k, gone) = diskray::empty::remove_empty(Path::new(&p));
                    (n, k, gone)
                })
                .collect();
            let _ = tx.send(r);
        });
        self.emptying = Some(rx);
    }

    fn start_compare(&mut self, at: u64) {
        let State::Ready { tree, root, .. } = &self.state else {
            return;
        };
        let (t, root) = (Arc::clone(tree), root.to_string_lossy().into_owned());
        let key = (self.epoch, tree.on_disk);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let d = diskray::saved::load_previous(&root, at)
                .map(|old| diskray::compare::compare(&t, &old, at));
            let _ = tx.send(d);
        });
        let delta = self
            .compare
            .take()
            .filter(|c| c.at == at)
            .and_then(|c| c.delta);
        self.compare = Some(Compare {
            at,
            key,
            delta,
            rx: Some(rx),
        });
        self.color_by = ColorBy::Change;
    }

    /// Résultats des tâches en arrière-plan : doublons, dossiers vides, export, comparaison.
    fn poll_extras(&mut self) {
        if let Some(v) = &self.verifying
            && let Ok(r) = v.rx.try_recv()
        {
            self.verifying = None;
            if let Some(r) = r {
                let unread = r.unread.len();
                self.verified = Some(Arc::new(r));
                self.filter_key = None;
                self.notify(
                    if unread > 0 {
                        trf("Doublons vérifiés · {} fichiers non lus (en ligne uniquement, verrouillés ou modifiés)", &[&unread])
                    } else {
                        tr("Doublons vérifiés par empreinte").to_string()
                    },
                    false,
                );
            }
        }
        if let Some(rx) = &self.emptying
            && let Ok(res) = rx.try_recv()
        {
            self.emptying = None;
            let removed: u64 = res.iter().map(|r| r.1).sum();
            let kept = res.iter().filter(|r| !r.2).count();
            let gone: Vec<u32> = res.iter().filter(|r| r.2).map(|r| r.0).collect();
            self.drop_nodes(&gone);
            // Dossier vidé en partie (une jonction ou un fichier apparu l'a gardé) : son contenu
            // affiché n'est plus juste.
            if let Some(&(n, _, _)) = res.iter().find(|r| !r.2 && r.1 > 0)
                && self.refreshing.is_none()
            {
                self.start_refresh(n);
            }
            let mut msg = trf("{} dossiers vides supprimés", &[&fmt_count(removed)]);
            if kept > 0 {
                msg.push_str(&format!(
                    " · {}",
                    trf("{} gardés (pas vides sur le disque)", &[&kept])
                ));
            }
            self.notify(msg, false);
        }
        if let Some(rx) = &self.exporting
            && let Ok(r) = rx.try_recv()
        {
            self.exporting = None;
            match r {
                Ok((rows, path)) => self.notify(
                    trf("Exporté : {} lignes dans {}", &[&fmt_count(rows), &path]),
                    false,
                ),
                Err(e) => self.notify(trf("Export impossible : {}", &[&e]), true),
            }
        }
        // Comparaison : résultat, ou à refaire si l'arbre a changé.
        let (epoch, on_disk) = (self.epoch, self.tree().is_some_and(|t| t.on_disk));
        let mut failed = false;
        let mut redo = None;
        if let Some(c) = &mut self.compare {
            if let Some(rx) = &c.rx
                && let Ok(d) = rx.try_recv()
            {
                c.rx = None;
                match d {
                    Some(d) => c.delta = Some(Arc::new(d)),
                    None => failed = true,
                }
                self.mask_gen += 1;
                self.map.invalidate();
                self.part.invalidate();
            } else if c.rx.is_none()
                && c.key != (epoch, on_disk)
                && self.color_by == ColorBy::Change
            {
                redo = Some(c.at);
            }
        }
        if failed {
            self.compare = None;
            self.color_by = ColorBy::Folder;
            self.notify(tr("Analyse précédente illisible").to_string(), true);
        }
        if let Some(at) = redo {
            self.start_compare(at);
        }
    }
}

fn panels_file() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("diskray")
            .join("panneaux.txt"),
    )
}

/// Panneaux latéraux affichés au lancement : « 1 1 » par défaut (les deux).
fn load_panels() -> [bool; 2] {
    let s = panels_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .unwrap_or_default();
    let mut it = s.split_whitespace().map(|w| w != "0");
    [it.next().unwrap_or(true), it.next().unwrap_or(true)]
}

fn save_panels(p: [bool; 2]) {
    if let Some(f) = panels_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, format!("{} {}", u8::from(p[0]), u8::from(p[1])));
    }
}
