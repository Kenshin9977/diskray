//! Langues de l'interface : français, anglais, espagnol, allemand, chinois simplifié.
//!
//! La clé d'une traduction est le texte français lui-même (`tr("Annuler")`) : le
//! code reste lisible, et un texte sans traduction s'affiche en français.
//! `trf` remplace les `{}` dans l'ordre par les valeurs données.

mod zh;

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

/// Le discriminant indexe `Lang::ALL` ; moins un, il indexe les traductions de la table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Lang {
    Fr = 0,
    En = 1,
    Es = 2,
    De = 3,
    /// Chinois simplifié : table à part (`zh.rs`), repli sur l'anglais.
    Zh = 4,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Lang::Fr, Lang::En, Lang::Es, Lang::De, Lang::Zh];

    pub fn native_name(self) -> &'static str {
        match self {
            Lang::Fr => "Français",
            Lang::En => "English",
            Lang::Es => "Español",
            Lang::De => "Deutsch",
            Lang::Zh => "简体中文",
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Lang::Fr => "fr",
            Lang::En => "en",
            Lang::Es => "es",
            Lang::De => "de",
            Lang::Zh => "zh",
        }
    }
    pub fn from_code(s: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code() == s.trim())
    }
    /// Identifiant de langue Windows (pour les messages d'erreur du système).
    pub fn langid(self) -> u32 {
        // MAKELANGID(primaire, SUBLANG_DEFAULT = 1) ; chinois : SUBLANG_CHINESE_SIMPLIFIED = 2
        if self == Lang::Zh {
            return 0x0804;
        }
        let primary = match self {
            Lang::Fr => 0x0C,
            Lang::En => 0x09,
            Lang::Es => 0x0A,
            Lang::De => 0x07,
            Lang::Zh => 0x04,
        };
        (1 << 10) | primary
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn lang() -> Lang {
    Lang::ALL[LANG.load(Relaxed) as usize]
}

pub fn set_lang(l: Lang) {
    LANG.store(l as u8, Relaxed);
}

/// Langue de l'interface Windows ; anglais si ce n'est aucune des cinq (chinois traditionnel compris).
pub fn detect() -> Lang {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    let id = unsafe { GetUserDefaultUILanguage() };
    // zh-CN, zh-SG : chinois simplifié
    if id == 0x0804 || id == 0x1004 {
        return Lang::Zh;
    }
    match id & 0x3FF {
        0x0C => Lang::Fr,
        0x0A => Lang::Es,
        0x07 => Lang::De,
        _ => Lang::En,
    }
}

fn settings_file() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("APPDATA")?)
            .join("diskray")
            .join("langue.txt"),
    )
}

/// Langue enregistrée par l'utilisateur, sinon celle de Windows.
pub fn load() -> Lang {
    settings_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|s| Lang::from_code(&s))
        .unwrap_or_else(detect)
}

pub fn save(l: Lang) {
    if let Some(f) = settings_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, l.code());
    }
}

/// Texte traduit dans la langue courante (le texte français s'il manque).
pub fn tr(fr: &'static str) -> &'static str {
    match lang() {
        Lang::Fr => fr,
        Lang::Zh => zh_table()
            .get(fr)
            .copied()
            .or_else(|| table().get(fr).map(|t| t[0]))
            .unwrap_or(fr),
        l => table().get(fr).map_or(fr, |t| t[l as usize - 1]),
    }
}

/// Comme `tr`, puis remplace chaque `{}` par la valeur suivante.
pub fn trf(fr: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::new();
    let mut it = args.iter();
    let mut parts = tr(fr).split("{}");
    if let Some(p) = parts.next() {
        out.push_str(p);
    }
    for p in parts {
        if let Some(a) = it.next() {
            out.push_str(&a.to_string());
        }
        out.push_str(p);
    }
    out
}

/// Nombre décimal avec le séparateur de la langue (« 3,5 » ou « 3.5 »).
pub fn fnum(v: f64, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    if matches!(lang(), Lang::En | Lang::Zh) {
        s
    } else {
        s.replace('.', ",")
    }
}

/// Taille lisible : « 3,5 Go », « 512 Ko » (« 3.5 GB » en anglais).
pub fn fmt_size(b: u64) -> String {
    let units = if lang() == Lang::Fr {
        ["o", "Ko", "Mo", "Go", "To"]
    } else {
        ["B", "KB", "MB", "GB", "TB"]
    };
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    format!("{} {}", fnum(v, if i < 2 { 0 } else { 1 }), units[i])
}

/// Nombre entier avec le séparateur de milliers de la langue.
pub fn fmt_count(n: u64) -> String {
    let sep = match lang() {
        Lang::Fr => '\u{202f}',
        Lang::En | Lang::Zh => ',',
        Lang::Es | Lang::De => '.',
    };
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

fn zh_table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| zh::ROWS.iter().copied().collect())
}

fn table() -> &'static HashMap<&'static str, [&'static str; 3]> {
    static T: OnceLock<HashMap<&'static str, [&'static str; 3]>> = OnceLock::new();
    T.get_or_init(|| {
        // français => [anglais, espagnol, allemand]
        let rows: &[(&str, [&str; 3])] = &[
            ("Dossier introuvable : {}", ["Folder not found: {}", "Carpeta no encontrada: {}", "Ordner nicht gefunden: {}"]),
            ("Relance en admin refusée ou annulée", ["Relaunch as admin refused or cancelled", "Reinicio como administrador rechazado o cancelado", "Neustart als Administrator abgelehnt oder abgebrochen"]),
            ("Supprimé : {} ({} libérés)", ["Deleted: {} ({} freed)", "Eliminado: {} ({} liberados)", "Gelöscht: {} ({} freigegeben)"]),
            ("Échec pour {} : {}", ["Failed for {}: {}", "Error con {}: {}", "Fehlgeschlagen für {}: {}"]),
            ("Zoomer ici", ["Zoom here", "Ampliar aquí", "Hierher zoomen"]),
            ("Ouvrir dans l'Explorateur", ["Open in Explorer", "Abrir en el Explorador", "Im Explorer öffnen"]),
            ("Afficher dans l'Explorateur", ["Show in Explorer", "Mostrar en el Explorador", "Im Explorer anzeigen"]),
            ("Copier le chemin", ["Copy path", "Copiar ruta", "Pfad kopieren"]),
            ("Envoyer à la Corbeille", ["Move to Recycle Bin", "Enviar a la Papelera", "In den Papierkorb verschieben"]),
            ("Supprimer définitivement", ["Delete permanently", "Eliminar definitivamente", "Endgültig löschen"]),
            ("Suppr", ["Del", "Supr", "Entf"]),
            ("Maj+Suppr", ["Shift+Del", "Mayús+Supr", "Umschalt+Entf"]),
            ("{} (sur disque : {})", ["{} (on disk: {})", "{} (en disco: {})", "{} (auf Datenträger: {})"]),
            ("Dossier · {} · {} fichiers", ["Folder · {} · {} files", "Carpeta · {} · {} archivos", "Ordner · {} · {} Dateien"]),
            ("Fichier · {}", ["File · {}", "Archivo · {}", "Datei · {}"]),
            ("Envoyer à la Corbeille ?", ["Move to Recycle Bin?", "¿Enviar a la Papelera?", "In den Papierkorb verschieben?"]),
            ("Supprimer définitivement ?", ["Delete permanently?", "¿Eliminar definitivamente?", "Endgültig löschen?"]),
            ("Cette action est irréversible.", ["This cannot be undone.", "Esta acción es irreversible.", "Dies kann nicht rückgängig gemacht werden."]),
            ("Supprimer", ["Delete", "Eliminar", "Löschen"]),
            ("Annuler", ["Cancel", "Cancelar", "Abbrechen"]),
            ("Dossiers inaccessibles ({})", ["Inaccessible folders ({})", "Carpetas inaccesibles ({})", "Nicht zugängliche Ordner ({})"]),
            ("Sans droits admin, ces dossiers ne sont pas comptés. Les tailles au-dessus d'eux sont donc des minimums.", [
                "Without admin rights these folders are not counted, so the sizes above them are minimums.",
                "Sin derechos de administrador estas carpetas no se cuentan, así que los tamaños por encima de ellas son mínimos.",
                "Ohne Administratorrechte werden diese Ordner nicht gezählt; die Größen darüber sind daher Mindestwerte.",
            ]),
            ("Copier la liste", ["Copy list", "Copiar la lista", "Liste kopieren"]),
            ("Précédent (Alt+←)", ["Back (Alt+←)", "Atrás (Alt+←)", "Zurück (Alt+←)"]),
            ("Suivant (Alt+→)", ["Forward (Alt+→)", "Adelante (Alt+→)", "Vorwärts (Alt+→)"]),
            ("Dossier parent (Retour arrière)", ["Parent folder (Backspace)", "Carpeta superior (Retroceso)", "Übergeordneter Ordner (Rücktaste)"]),
            ("Rescanner", ["Rescan", "Volver a analizar", "Erneut scannen"]),
            ("Chemin à analyser, par ex. C:\\Users", ["Path to scan, e.g. C:\\Users", "Ruta a analizar, p. ej. C:\\Users", "Zu scannender Pfad, z. B. C:\\Users"]),
            ("Analyser", ["Scan", "Analizar", "Scannen"]),
            ("Suppression de {}…", ["Deleting {}…", "Eliminando {}…", "{} wird gelöscht…"]),
            ("Choisissez un lecteur ou un dossier à analyser", ["Choose a drive or folder to scan", "Elija una unidad o carpeta para analizar", "Wählen Sie ein Laufwerk oder einen Ordner zum Scannen"]),
            ("Analyse… {} dossiers · {} fichiers · {} · {} s", ["Scanning… {} folders · {} files · {} · {} s", "Analizando… {} carpetas · {} archivos · {} · {} s", "Scan läuft… {} Ordner · {} Dateien · {} · {} s"]),
            ("{} fichiers · {}   ·   {} dossiers analysés en {} s · arbre {}", [
                "{} files · {}   ·   {} folders scanned in {} s · tree {}",
                "{} archivos · {}   ·   {} carpetas analizadas en {} s · árbol {}",
                "{} Dateien · {}   ·   {} Ordner gescannt in {} s · Baum {}",
            ]),
            ("·  {} dossiers inaccessibles", ["·  {} inaccessible folders", "·  {} carpetas inaccesibles", "·  {} Ordner nicht zugänglich"]),
            ("Voir la liste et la raison", ["Show the list and the reason", "Ver la lista y el motivo", "Liste und Grund anzeigen"]),
            ("lecture directe de la MFT", ["direct MFT read", "lectura directa de la MFT", "direktes Lesen der MFT"]),
            ("Lancé en admin : la table du disque a été lue d'un bloc. Les liens physiques ne sont comptés qu'une fois.", [
                "Running as admin: the disk's file table was read in one pass. Hard links are counted only once.",
                "Ejecutado como administrador: la tabla del disco se leyó de una vez. Los vínculos físicos se cuentan una sola vez.",
                "Als Administrator gestartet: Die Dateitabelle wurde in einem Durchgang gelesen. Hardlinks werden nur einmal gezählt.",
            ]),
            ("~{}× plus rapide en admin", ["~{}× faster as admin", "~{}× más rápido como administrador", "~{}× schneller als Administrator"]),
            ("Sans droits admin, diskray parcourt les dossiers un par un. En admin, il lit directement la table du disque (MFT), et plus aucun dossier n'est inaccessible.", [
                "Without admin rights, diskray walks folders one by one. As admin, it reads the disk's file table (MFT) directly, and no folder is left inaccessible.",
                "Sin derechos de administrador, diskray recorre las carpetas una a una. Como administrador, lee directamente la tabla del disco (MFT) y ninguna carpeta queda inaccesible.",
                "Ohne Administratorrechte durchläuft diskray die Ordner einzeln. Als Administrator liest es direkt die Dateitabelle (MFT), und kein Ordner bleibt unzugänglich.",
            ]),
            ("Cliquer pour relancer en admin.", ["Click to relaunch as admin.", "Haga clic para reiniciar como administrador.", "Klicken, um als Administrator neu zu starten."]),
            ("RAM {} (privée {})", ["RAM {} (private {})", "RAM {} (privada {})", "RAM {} (privat {})"]),
            ("Mémoire de diskray : working set et mémoire privée", ["diskray memory: working set and private memory", "Memoria de diskray: working set y memoria privada", "Speicher von diskray: Working Set und privater Speicher"]),
            ("Lecteurs", ["Drives", "Unidades", "Laufwerke"]),
            ("{} libres sur {}", ["{} free of {}", "{} libres de {}", "{} frei von {}"]),
            ("Analyser {}", ["Scan {}", "Analizar {}", "{} scannen"]),
            ("Dossier", ["Folder", "Carpeta", "Ordner"]),
            ("C:\\chemin\\…", ["C:\\path\\…", "C:\\ruta\\…", "C:\\Pfad\\…"]),
            ("Analyser ce dossier", ["Scan this folder", "Analizar esta carpeta", "Diesen Ordner scannen"]),
            ("Taille affichée", ["Displayed size", "Tamaño mostrado", "Angezeigte Größe"]),
            ("Taille des fichiers", ["File size", "Tamaño de los archivos", "Dateigröße"]),
            ("Taille sur le disque", ["Size on disk", "Tamaño en disco", "Größe auf Datenträger"]),
            ("(sans extension)", ["(no extension)", "(sin extensión)", "(ohne Endung)"]),
            ("Ajouter à la sélection", ["Add to selection", "Añadir a la selección", "Zur Auswahl hinzufügen"]),
            ("Retirer de la sélection", ["Remove from selection", "Quitar de la selección", "Aus der Auswahl entfernen"]),
            ("Aperçu", ["Preview", "Vista previa", "Vorschau"]),
            ("Contenu le plus lourd", ["Largest contents", "Contenido más pesado", "Größter Inhalt"]),
            ("Déjà dans la sélection avec {}", ["Already in the selection with {}", "Ya está en la selección con {}", "Bereits in der Auswahl mit {}"]),
            ("Effacer le filtre (Échap)", ["Clear the filter (Esc)", "Borrar el filtro (Esc)", "Filter löschen (Esc)"]),
            ("Espace : fermer · suit la souris", ["Space: close · follows the mouse", "Espacio: cerrar · sigue al ratón", "Leertaste: schließen · folgt der Maus"]),
            ("Espace", ["Space", "Espacio", "Leertaste"]),
            ("Fichiers", ["Files", "Archivos", "Dateien"]),
            ("Filtrer ou chercher : steam, *.mp4|*.mkv, >1Go, >2ans…  (Ctrl+F)", ["Filter or search: steam, *.mp4|*.mkv, >1GB, >2y…  (Ctrl+F)", "Filtrar o buscar: steam, *.mp4|*.mkv, >1GB, >2años…  (Ctrl+F)", "Filtern oder suchen: steam, *.mp4|*.mkv, >1GB, >2jahre…  (Strg+F)"]),
            ("Filtrer ou chercher, termes combinés :\n• steam : nom qui contient « steam »\n• \"Temp\" : nom exact\n• *.mp4|*.mkv : motifs, | pour « ou »\n• >1Go, <500Mo : taille\n• >2ans, <3mois : plus vieux, plus récent que\n• :vides : dossiers sans aucun fichier\n• :doublons : gros fichiers (256 Mo et plus) de même taille, à vérifier par empreinte\nCe qui ne correspond pas s'efface. ↑ ↓ puis Entrée : aller à un résultat. Échap : effacer.", ["Filter or search, terms combined:\n• steam: name containing “steam”\n• \"Temp\": exact name\n• *.mp4|*.mkv: patterns, | for “or”\n• >1GB, <500MB: size\n• >2y, <3months: older, newer than\n• :empty: folders without any file\n• :dups: big files (256 MB and more) of the same size, to verify by hash\nWhat does not match fades out. ↑ ↓ then Enter: go to a result. Esc: clear.", "Filtrar o buscar, términos combinados:\n• steam: nombre que contiene «steam»\n• \"Temp\": nombre exacto\n• *.mp4|*.mkv: patrones, | para «o»\n• >1GB, <500MB: tamaño\n• >2años, <3meses: más antiguo, más reciente que\n• :vacios: carpetas sin ningún archivo\n• :duplicados: archivos grandes (256 MB o más) del mismo tamaño, a verificar por huella\nLo que no coincide se atenúa. ↑ ↓ y Entrar: ir a un resultado. Esc: borrar.", "Filtern oder suchen, Begriffe kombiniert:\n• steam: Name enthält „steam“\n• \"Temp\": exakter Name\n• *.mp4|*.mkv: Muster, | für „oder“\n• >1GB, <500MB: Größe\n• >2jahre, <3monate: älter, neuer als\n• :leer: Ordner ohne jede Datei\n• :duplikate: große Dateien (ab 256 MB) gleicher Größe, per Prüfsumme zu prüfen\nWas nicht passt, wird ausgeblendet. ↑ ↓ dann Eingabe: zu einem Treffer. Esc: löschen."]),
            ("M ou Ctrl+clic", ["M or Ctrl+click", "M o Ctrl+clic", "M oder Strg+Klick"]),
            ("Modifié il y a", ["Modified", "Modificado hace", "Geändert vor"]),
            ("Sélection · {}", ["Selection · {}", "Selección · {}", "Auswahl · {}"]),
            ("Part de l'analyse", ["Share of the scan", "Parte del análisis", "Anteil am Scan"]),
            ("Pistes de ménage", ["Clean-up ideas", "Ideas de limpieza", "Aufräum-Ideen"]),
            ("Raccourcis clavier (?)", ["Keyboard shortcuts (?)", "Atajos de teclado (?)", "Tastenkürzel (?)"]),
            ("Raccourcis", ["Shortcuts", "Atajos", "Tastenkürzel"]),
            ("Rafraîchi : {}", ["Refreshed: {}", "Actualizado: {}", "Aktualisiert: {}"]),
            ("Rafraîchir ce dossier", ["Refresh this folder", "Actualizar esta carpeta", "Diesen Ordner aktualisieren"]),
            ("Rafraîchir le dossier affiché (F5)", ["Refresh the folder shown (F5)", "Actualizar la carpeta mostrada (F5)", "Angezeigten Ordner aktualisieren (F5)"]),
            ("Rafraîchissement de {}… {} dossiers", ["Refreshing {}… {} folders", "Actualizando {}… {} carpetas", "Aktualisiere {}… {} Ordner"]),
            ("Remettre en place depuis la Corbeille (Ctrl+Z)", ["Put back from the Recycle Bin (Ctrl+Z)", "Restaurar desde la Papelera (Ctrl+Z)", "Aus dem Papierkorb wiederherstellen (Strg+Z)"]),
            ("Sous-dossiers", ["Subfolders", "Subcarpetas", "Unterordner"]),
            ("Surtout des .{}", ["Mostly .{}", "Sobre todo .{}", "Meist .{}"]),
            ("Surtout", ["Mostly", "Sobre todo", "Meist"]),
            ("Terme incompris : {}", ["Not understood: {}", "Término no reconocido: {}", "Nicht verstanden: {}"]),
            ("Tous les types…", ["All types…", "Todos los tipos…", "Alle Typen…"]),
            ("Type", ["Type", "Tipo", "Typ"]),
            ("Types de fichiers", ["File types", "Tipos de archivo", "Dateitypen"]),
            ("Vider", ["Empty", "Vaciar", "Leeren"]),
            ("introuvable dans la Corbeille", ["not found in the Recycle Bin", "no encontrado en la Papelera", "nicht im Papierkorb gefunden"]),
            ("pas de Corbeille ici", ["no Recycle Bin here", "aquí no hay Papelera", "hier gibt es keinen Papierkorb"]),
            ("rien trouvé", ["nothing found", "nada encontrado", "nichts gefunden"]),
            ("un élément du même nom existe déjà", ["an item with the same name already exists", "ya existe un elemento con el mismo nombre", "ein Element mit demselben Namen existiert bereits"]),
            ("{} fichiers", ["{} files", "{} archivos", "{} Dateien"]),
            ("{} éléments remis en place", ["{} items put back", "{} elementos restaurados", "{} Elemente wiederhergestellt"]),
            ("{} éléments · {}", ["{} items · {}", "{} elementos · {}", "{} Elemente · {}"]),
            ("{} éléments", ["{} items", "{} elementos", "{} Elemente"]),
            ("{} éléments supprimés ({} libérés)", ["{} items deleted ({} freed)", "{} elementos eliminados ({} liberados)", "{} Elemente gelöscht ({} freigegeben)"]),
            ("Envoyé à la Corbeille : {} ({})", ["Sent to the Recycle Bin: {} ({})", "Enviado a la Papelera: {} ({})", "In den Papierkorb verschoben: {} ({})"]),
            ("{} éléments envoyés à la Corbeille ({})", ["{} items sent to the Recycle Bin ({})", "{} elementos enviados a la Papelera ({})", "{} Elemente in den Papierkorb verschoben ({})"]),
            ("{} éléments · {} · {} fichiers", ["{} items · {} · {} files", "{} elementos · {} · {} archivos", "{} Elemente · {} · {} Dateien"]),
            ("{} éléments · {} % de l'analyse\nClic : filtrer la carte ({})", ["{} items · {} % of the scan\nClick: filter the map ({})", "{} elementos · {} % del análisis\nClic: filtrar el mapa ({})", "{} Elemente · {} % des Scans\nKlick: Karte filtern ({})"]),
            ("{} fichiers · clic : les montrer sur la carte", ["{} files · click: show them on the map", "{} archivos · clic: mostrarlos en el mapa", "{} Dateien · Klick: auf der Karte zeigen"]),
            ("Sur toute l'analyse. Sur la carte, les petits fichiers d'un dossier sont repérés par leur extension majoritaire.", ["Over the whole scan. On the map, a folder's small files are matched by their main extension.", "En todo el análisis. En el mapa, los archivos pequeños de una carpeta se identifican por su extensión mayoritaria.", "Über den ganzen Scan. Auf der Karte werden die kleinen Dateien eines Ordners an ihrer häufigsten Endung erkannt."]),
            ("Double-clic : entrer · Espace : aperçu · Ctrl+clic : sélection · ? : raccourcis", ["Double-click: open · Space: preview · Ctrl+click: selection · ?: shortcuts", "Doble clic: entrar · Espacio: vista previa · Ctrl+clic: selección · ?: atajos", "Doppelklick: öffnen · Leertaste: Vorschau · Strg+Klick: Auswahl · ?: Tastenkürzel"]),
            ("Flèches", ["Arrows", "Flechas", "Pfeiltasten"]),
            ("Case voisine sur la carte (frère ou parent dans les anneaux et bandes)", ["Neighbouring block on the map (sibling or parent in rings and bands)", "Bloque vecino en el mapa (hermano o padre en anillos y bandas)", "Nachbarblock auf der Karte (Geschwister oder Eltern in Ringen und Bändern)"]),
            ("Entrée", ["Enter", "Entrar", "Eingabe"]),
            ("Entrer dans le dossier choisi", ["Open the selected folder", "Entrar en la carpeta elegida", "In den gewählten Ordner wechseln"]),
            ("Retour arrière", ["Backspace", "Retroceso", "Rücktaste"]),
            ("Dossier parent", ["Parent folder", "Carpeta superior", "Übergeordneter Ordner"]),
            ("Alt+← / Alt+→", ["Alt+← / Alt+→", "Alt+← / Alt+→", "Alt+← / Alt+→"]),
            ("Précédent / suivant", ["Back / forward", "Anterior / siguiente", "Zurück / vor"]),
            ("Aperçu de l'élément survolé ou choisi", ["Preview of the item under the mouse or selected", "Vista previa del elemento señalado o elegido", "Vorschau des Elements unter der Maus oder des gewählten"]),
            ("Ctrl+F", ["Ctrl+F", "Ctrl+F", "Strg+F"]),
            ("Filtrer ou chercher", ["Filter or search", "Filtrar o buscar", "Filtern oder suchen"]),
            ("Échap", ["Esc", "Esc", "Esc"]),
            ("Effacer le filtre, fermer", ["Clear the filter, close", "Borrar el filtro, cerrar", "Filter löschen, schließen"]),
            ("Ajouter à la sélection, ou retirer", ["Add to the selection, or remove", "Añadir a la selección, o quitar", "Zur Auswahl hinzufügen oder entfernen"]),
            ("Ctrl+Z", ["Ctrl+Z", "Ctrl+Z", "Strg+Z"]),
            ("Annuler l'envoi à la Corbeille", ["Undo sending to the Recycle Bin", "Deshacer el envío a la Papelera", "Verschieben in den Papierkorb rückgängig machen"]),
            ("F5", ["F5", "F5", "F5"]),
            ("Rafraîchir le dossier affiché", ["Refresh the folder shown", "Actualizar la carpeta mostrada", "Angezeigten Ordner aktualisieren"]),
            ("Double-clic", ["Double-click", "Doble clic", "Doppelklick"]),
            ("Entrer dans le dossier", ["Open the folder", "Entrar en la carpeta", "In den Ordner wechseln"]),
            ("?", ["?", "?", "?"]),
            ("Cette aide", ["This help", "Esta ayuda", "Diese Hilfe"]),
            ("Dépendances JavaScript (node_modules)", ["JavaScript dependencies (node_modules)", "Dependencias JavaScript (node_modules)", "JavaScript-Abhängigkeiten (node_modules)"]),
            ("Caches Python (__pycache__)", ["Python caches (__pycache__)", "Cachés de Python (__pycache__)", "Python-Caches (__pycache__)"]),
            ("Caches (.cache)", ["Caches (.cache)", "Cachés (.cache)", "Caches (.cache)"]),
            ("Fichiers temporaires (Temp)", ["Temporary files (Temp)", "Archivos temporales (Temp)", "Temporäre Dateien (Temp)"]),
            ("Fichiers temporaires (tmp)", ["Temporary files (tmp)", "Archivos temporales (tmp)", "Temporäre Dateien (tmp)"]),
            ("Ancien Windows (Windows.old)", ["Previous Windows (Windows.old)", "Windows anterior (Windows.old)", "Altes Windows (Windows.old)"]),
            ("Corbeille ($Recycle.Bin)", ["Recycle Bin ($Recycle.Bin)", "Papelera ($Recycle.Bin)", "Papierkorb ($Recycle.Bin)"]),
            ("Cache Gradle (.gradle)", ["Gradle cache (.gradle)", "Caché de Gradle (.gradle)", "Gradle-Cache (.gradle)"]),
            ("Paquets NuGet (.nuget)", ["NuGet packages (.nuget)", "Paquetes NuGet (.nuget)", "NuGet-Pakete (.nuget)"]),
            ("Cache npm (npm-cache)", ["npm cache (npm-cache)", "Caché de npm (npm-cache)", "npm-Cache (npm-cache)"]),
            ("Rapports de plantage (CrashDumps)", ["Crash dumps (CrashDumps)", "Informes de fallos (CrashDumps)", "Absturzberichte (CrashDumps)"]),
            ("Caches d'applications (Cache)", ["App caches (Cache)", "Cachés de aplicaciones (Cache)", "App-Caches (Cache)"]),
            ("Caches de code (Code Cache)", ["Code caches (Code Cache)", "Cachés de código (Code Cache)", "Code-Caches (Code Cache)"]),
            ("Caches GPU (GPUCache)", ["GPU caches (GPUCache)", "Cachés de GPU (GPUCache)", "GPU-Caches (GPUCache)"]),
            ("Téléchargements (Downloads)", ["Downloads", "Descargas (Downloads)", "Downloads"]),
            ("Fichiers de 1 Go et plus", ["Files of 1 GB and more", "Archivos de 1 GB o más", "Dateien ab 1 GB"]),
            ("Rien de modifié depuis 2 ans", ["Nothing changed for 2 years", "Nada modificado en 2 años", "Seit 2 Jahren unverändert"]),
            ("Archives et images disque", ["Archives and disk images", "Archivos comprimidos e imágenes de disco", "Archive und Datenträgerabbilder"]),
            ("1 élément · {}", ["1 item · {}", "1 elemento · {}", "1 Element · {}"]),
            ("Remis en place : {}", ["Put back: {}", "Restaurado: {}", "Wiederhergestellt: {}"]),
            ("Installer", ["Install", "Instalar", "Installieren"]),
            ("Nouveautés", ["What's new", "Novedades", "Neuerungen"]),
            ("Plus tard", ["Later", "Más tarde", "Später"]),
            ("Redémarrer maintenant", ["Restart now", "Reiniciar ahora", "Jetzt neu starten"]),
            ("Page de la release", ["Release page", "Página de la versión", "Release-Seite"]),
            ("Fermer", ["Close", "Cerrar", "Schließen"]),
            ("Relance impossible : ferme et rouvre diskray", ["Could not restart: close and reopen diskray", "No se pudo reiniciar: cierra y vuelve a abrir diskray", "Neustart fehlgeschlagen: diskray schließen und wieder öffnen"]),
            ("diskray {} est à jour", ["diskray {} is up to date", "diskray {} está actualizado", "diskray {} ist aktuell"]),
            ("Vérification des mises à jour impossible : {}", ["Could not check for updates: {}", "No se pudieron buscar actualizaciones: {}", "Suche nach Updates fehlgeschlagen: {}"]),
            ("Téléchargement de diskray {}…", ["Downloading diskray {}…", "Descargando diskray {}…", "diskray {} wird heruntergeladen…"]),
            ("Mise à jour impossible : {}", ["Update failed: {}", "No se pudo actualizar: {}", "Update fehlgeschlagen: {}"]),
            ("diskray {} est disponible (version actuelle : {})", ["diskray {} is available (current version: {})", "diskray {} está disponible (versión actual: {})", "diskray {} ist verfügbar (aktuelle Version: {})"]),
            ("diskray {} est installé et démarrera au prochain lancement", ["diskray {} is installed and will start next time", "diskray {} está instalado y se abrirá la próxima vez", "diskray {} ist installiert und startet beim nächsten Mal"]),
            ("À jour.", ["Up to date.", "Actualizado.", "Aktuell."]),
            ("Nouvelle version : {} ({})", ["New version: {} ({})", "Nueva versión: {} ({})", "Neue Version: {} ({})"]),
            ("Installé : {}. Les diskray et serveurs MCP déjà ouverts passeront à {} à leur redémarrage.", ["Installed: {}. diskray windows and MCP servers already open will switch to {} when they restart.", "Instalado: {}. Las ventanas de diskray y los servidores MCP ya abiertos pasarán a {} al reiniciarse.", "Installiert: {}. Bereits offene diskray-Fenster und MCP-Server wechseln beim Neustart auf {}."]),
            ("Mises à jour", ["Updates", "Actualizaciones", "Updates"]),
            ("Analyses", ["Scans", "Análisis", "Analysen"]),
            ("Ouverture de {}…", ["Opening {}…", "Abriendo {}…", "{} wird geöffnet…"]),
            ("Garder entre deux lancements", ["Keep between launches", "Conservar entre sesiones", "Zwischen Starts behalten"]),
            ("Effacer les analyses enregistrées", ["Delete saved scans", "Borrar los análisis guardados", "Gespeicherte Analysen löschen"]),
            ("Analyses enregistrées effacées", ["Saved scans deleted", "Análisis guardados borrados", "Gespeicherte Analysen gelöscht"]),
            ("Lancé en admin : les analyses ne sont pas enregistrées (elles contiennent des dossiers que vous ne pouvez pas lire sans admin).", ["Running as admin: scans are not saved (they include folders you cannot read without admin).", "Ejecutado como administrador: los análisis no se guardan (incluyen carpetas que no puedes leer sin administrador).", "Als Administrator gestartet: Analysen werden nicht gespeichert (sie enthalten Ordner, die Sie ohne Administratorrechte nicht lesen können)."]),
            ("Rouvre un lecteur sans attendre au lancement suivant ; le journal NTFS dit ce qui a changé entre-temps. Environ 12 Mo par lecteur, dans votre profil. Les analyses faites en admin ne sont pas enregistrées.", ["Reopens a drive instantly next time; the NTFS journal tells what changed in between. About 12 MB per drive, in your profile. Scans run as admin are not saved.", "Vuelve a abrir una unidad al instante la próxima vez; el diario NTFS indica qué cambió entretanto. Unos 12 MB por unidad, en tu perfil. Los análisis hechos como administrador no se guardan.", "Öffnet ein Laufwerk beim nächsten Start sofort; das NTFS-Journal zeigt, was sich inzwischen geändert hat. Etwa 12 MB pro Laufwerk, in Ihrem Profil. Als Administrator erstellte Analysen werden nicht gespeichert."]),
            ("Vérifier au démarrage", ["Check at startup", "Buscar al iniciar", "Beim Start prüfen"]),
            ("Vérifier maintenant", ["Check now", "Buscar ahora", "Jetzt prüfen"]),
            ("Version {}", ["Version {}", "Versión {}", "Version {}"]),
            ("Cette copie de diskray n'est pas signée : télécharge la nouvelle version sur GitHub", ["This copy of diskray is not signed: download the new version from GitHub", "Esta copia de diskray no está firmada: descarga la nueva versión desde GitHub", "Diese diskray-Kopie ist nicht signiert: lade die neue Version von GitHub herunter"]),
            ("lecture", ["read", "lectura", "Lesen"]),
            ("Réponse {} de {}", ["Response {} from {}", "Respuesta {} de {}", "Antwort {} von {}"]),
            ("Fichier absent de la release : {}", ["File missing from the release: {}", "Falta en la versión: {}", "Datei fehlt im Release: {}"]),
            ("Pas d'empreinte pour {} dans la release", ["No checksum for {} in the release", "No hay suma de comprobación para {} en la versión", "Keine Prüfsumme für {} im Release"]),
            ("Empreinte incorrecte pour {} : téléchargement corrompu", ["Wrong checksum for {}: corrupted download", "Suma de comprobación incorrecta para {}: descarga dañada", "Falsche Prüfsumme für {}: Download beschädigt"]),
            ("Écriture impossible dans {} : {}", ["Cannot write to {}: {}", "No se puede escribir en {}: {}", "Schreiben in {} nicht möglich: {}"]),
            ("{} n'est pas signé correctement", ["{} is not properly signed", "{} no está firmado correctamente", "{} ist nicht korrekt signiert"]),
            ("{} est signé par « {} », pas par « {} »", ["{} is signed by “{}”, not by “{}”", "{} está firmado por «{}», no por «{}»", "{} ist von „{}“ signiert, nicht von „{}“"]),
            ("Remplacement de {} impossible : {}", ["Could not replace {}: {}", "No se pudo reemplazar {}: {}", "{} konnte nicht ersetzt werden: {}"]),
            ("Réseau ({}) : {}", ["Network ({}): {}", "Red ({}): {}", "Netzwerk ({}): {}"]),
            ("Déposer pour analyser", ["Drop to scan", "Suelta para analizar", "Zum Analysieren ablegen"]),
            ("Nom invalide : il ne peut contenir aucun de ces caractères \\ / : * ? \" < > |", ["Invalid name: it cannot contain any of these characters \\ / : * ? \" < > |", "Nombre no válido: no puede contener ninguno de estos caracteres \\ / : * ? \" < > |", "Ungültiger Name: er darf keines dieser Zeichen enthalten \\ / : * ? \" < > |"]),
            ("1 élément ajouté à la sélection", ["1 item added to the selection", "1 elemento añadido a la selección", "1 Element zur Auswahl hinzugefügt"]),
            ("{} éléments ajoutés à la sélection", ["{} items added to the selection", "{} elementos añadidos a la selección", "{} Elemente zur Auswahl hinzugefügt"]),
            ("{} existe déjà", ["{} already exists", "{} ya existe", "{} existiert bereits"]),
            ("Renommé : {}", ["Renamed: {}", "Renombrado: {}", "Umbenannt: {}"]),
            ("Commande copiée", ["Command copied", "Comando copiado", "Befehl kopiert"]),
            ("Suppression impossible : {}", ["Cannot delete: {}", "No se puede eliminar: {}", "Löschen nicht möglich: {}"]),
            ("{} suppressions impossibles", ["{} items could not be deleted", "{} elementos no se pudieron eliminar", "{} Elemente konnten nicht gelöscht werden"]),
            ("Suppression impossible ({})", ["Cannot delete ({})", "No se puede eliminar ({})", "Löschen nicht möglich ({})"]),
            ("Avant de supprimer", ["Before deleting", "Antes de eliminar", "Vor dem Löschen"]),
            ("Comment faire", ["How to", "Cómo hacerlo", "So geht's"]),
            ("Ouvrir les réglages de performances", ["Open performance settings", "Abrir la configuración de rendimiento", "Leistungsoptionen öffnen"]),
            ("Copier la commande", ["Copy the command", "Copiar el comando", "Befehl kopieren"]),
            ("Échec : {}", ["Failed: {}", "Error: {}", "Fehlgeschlagen: {}"]),
            ("Fichier d'échange (mémoire virtuelle) du Windows en cours : il sert en ce moment.", ["Page file (virtual memory) of the running Windows: it is in use right now.", "Archivo de paginación (memoria virtual) del Windows en ejecución: está en uso ahora mismo.", "Auslagerungsdatei (virtueller Arbeitsspeicher) des laufenden Windows: Sie wird gerade verwendet."]),
            ("Fichier d'échange des applications du Microsoft Store, utilisé par le Windows en cours.", ["Swap file for Microsoft Store apps, used by the running Windows.", "Archivo de intercambio de las aplicaciones de Microsoft Store, usado por el Windows en ejecución.", "Auslagerungsdatei der Microsoft-Store-Apps, vom laufenden Windows verwendet."]),
            ("Windows y range la mémoire qui ne tient pas en RAM. On ne peut pas le supprimer tant qu'il sert. S'en passer complètement peut faire planter les programmes gourmands quand la mémoire manque.", ["Windows stores there the memory that does not fit in RAM. It cannot be deleted while in use. Going without one entirely can make memory-hungry programs crash when memory runs out.", "Windows guarda ahí la memoria que no cabe en la RAM. No se puede eliminar mientras se usa. Prescindir de él por completo puede hacer que los programas exigentes se bloqueen cuando falta memoria.", "Windows legt dort den Speicher ab, der nicht in den RAM passt. Solange sie verwendet wird, lässt sie sich nicht löschen. Ganz ohne sie können speicherhungrige Programme abstürzen, wenn der Speicher knapp wird."]),
            ("Pour le déplacer sur un autre lecteur ou le réduire : onglet Avancé, Mémoire virtuelle, Modifier. Décocher « Gestion automatique du fichier d'échange pour tous les lecteurs », choisir le lecteur et une taille (ou « Aucun fichier d'échange »), puis redémarrer : Windows retire alors le fichier lui-même.", ["To move it to another drive or shrink it: Advanced tab, Virtual memory, Change. Untick “Automatically manage paging file size for all drives”, pick the drive and a size (or “No paging file”), then restart: Windows then removes the file itself.", "Para moverlo a otra unidad o reducirlo: pestaña Opciones avanzadas, Memoria virtual, Cambiar. Desmarca «Administrar automáticamente el tamaño del archivo de paginación para todas las unidades», elige la unidad y un tamaño (o «Sin archivo de paginación») y reinicia: Windows quita entonces el archivo.", "Um sie auf ein anderes Laufwerk zu verschieben oder zu verkleinern: Registerkarte Erweitert, Virtueller Arbeitsspeicher, Ändern. „Auslagerungsdateigröße für alle Laufwerke automatisch verwalten“ abwählen, Laufwerk und Größe wählen (oder „Keine Auslagerungsdatei“), dann neu starten: Windows entfernt die Datei dann selbst."]),
            ("Fichier de la veille prolongée et du démarrage rapide du Windows en cours.", ["Hibernation and fast startup file of the running Windows.", "Archivo de hibernación y de inicio rápido del Windows en ejecución.", "Datei für Ruhezustand und Schnellstart des laufenden Windows."]),
            ("Le supprimer désactive la veille prolongée et le démarrage rapide : le PC démarre un peu moins vite après un arrêt. Rien d'autre ne change.", ["Deleting it turns off hibernation and fast startup: the PC starts a little slower after a shutdown. Nothing else changes.", "Eliminarlo desactiva la hibernación y el inicio rápido: el PC arranca algo más despacio tras apagarlo. Nada más cambia.", "Das Löschen deaktiviert Ruhezustand und Schnellstart: Der PC startet nach dem Herunterfahren etwas langsamer. Sonst ändert sich nichts."]),
            ("Dans un terminal en admin, cette commande le supprime (« powercfg /hibernate on » le remet) :", ["In an admin terminal, this command deletes it (“powercfg /hibernate on” brings it back):", "En un terminal como administrador, este comando lo elimina («powercfg /hibernate on» lo restablece):", "In einem Terminal als Administrator löscht dieser Befehl sie („powercfg /hibernate on“ stellt sie wieder her):"]),
            ("Reste d'une autre installation de Windows (par exemple un ancien disque système) : le Windows en cours ne s'en sert pas.", ["Left over from another Windows installation (an old system drive, for example): the running Windows does not use it.", "Resto de otra instalación de Windows (por ejemplo, un antiguo disco de sistema): el Windows en ejecución no lo usa.", "Überbleibsel einer anderen Windows-Installation (zum Beispiel eines alten Systemlaufwerks): Das laufende Windows verwendet sie nicht."]),
            ("Le supprimer est sans risque pour ce Windows. Si vous redémarrez un jour sur le Windows de ce disque, il le recréera.", ["Deleting it is safe for this Windows. If you ever boot the Windows on that drive again, it will recreate it.", "Eliminarlo no supone ningún riesgo para este Windows. Si algún día arrancas el Windows de ese disco, lo volverá a crear.", "Das Löschen ist für dieses Windows unbedenklich. Falls Sie je wieder das Windows dieses Laufwerks starten, legt es die Datei neu an."]),
            ("Même en admin, Windows le protège. Pour en prendre possession, dans un terminal en admin, puis supprimez-le à nouveau :", ["Even as admin, Windows protects it. To take ownership, run this in an admin terminal, then delete it again:", "Incluso como administrador, Windows lo protege. Para tomar posesión, ejecuta esto en un terminal como administrador y vuelve a eliminarlo:", "Selbst als Administrator schützt Windows sie. Um den Besitz zu übernehmen, dies in einem Terminal als Administrator ausführen und dann erneut löschen:"]),
            ("Windows le protège : il faut les droits admin. Relancez diskray en admin, puis supprimez-le à nouveau.", ["Windows protects it: admin rights are needed. Restart diskray as admin, then delete it again.", "Windows lo protege: hacen falta permisos de administrador. Reinicia diskray como administrador y vuelve a eliminarlo.", "Windows schützt sie: Administratorrechte sind nötig. diskray als Administrator neu starten und dann erneut löschen."]),
            ("Il fait partie de Windows ou d'un programme installé : le supprimer à la main peut casser ce programme, voire Windows. Préférez la désinstallation (Paramètres, Applications) ou le Nettoyage de disque.", ["It belongs to Windows or an installed program: deleting it by hand can break that program, or even Windows. Prefer uninstalling (Settings, Apps) or Disk Cleanup.", "Forma parte de Windows o de un programa instalado: eliminarlo a mano puede estropear ese programa, o incluso Windows. Mejor desinstalar (Configuración, Aplicaciones) o usar el Liberador de espacio en disco.", "Es gehört zu Windows oder einem installierten Programm: Manuelles Löschen kann dieses Programm oder sogar Windows beschädigen. Besser deinstallieren (Einstellungen, Apps) oder die Datenträgerbereinigung verwenden."]),
            ("Vérifiez qu'il n'appartient pas à un programme encore utilisé.", ["Check that it does not belong to a program you still use.", "Comprueba que no pertenece a un programa que aún usas.", "Prüfen Sie, dass es zu keinem noch genutzten Programm gehört."]),
            ("Ouvert par un programme en ce moment.", ["Open in a program right now.", "Abierto por un programa en este momento.", "Gerade von einem Programm geöffnet."]),
            ("Accès refusé : il appartient au système ou à un autre compte.", ["Access denied: it belongs to the system or to another account.", "Acceso denegado: pertenece al sistema o a otra cuenta.", "Zugriff verweigert: Es gehört dem System oder einem anderen Konto."]),
            ("Relancez diskray en admin, puis supprimez-le à nouveau.", ["Restart diskray as admin, then delete it again.", "Reinicia diskray como administrador y vuelve a eliminarlo.", "diskray als Administrator neu starten und dann erneut löschen."]),
            ("Accès refusé même en admin : son propriétaire (souvent SYSTEM ou TrustedInstaller) le protège.", ["Access denied even as admin: its owner (often SYSTEM or TrustedInstaller) protects it.", "Acceso denegado incluso como administrador: su propietario (a menudo SYSTEM o TrustedInstaller) lo protege.", "Zugriff selbst als Administrator verweigert: Sein Besitzer (oft SYSTEM oder TrustedInstaller) schützt es."]),
            ("Pour en prendre possession, dans un terminal en admin, puis supprimez-le à nouveau :", ["To take ownership, run this in an admin terminal, then delete it again:", "Para tomar posesión, ejecuta esto en un terminal como administrador y vuelve a eliminarlo:", "Um den Besitz zu übernehmen, dies in einem Terminal als Administrator ausführen und dann erneut löschen:"]),
            ("Un fichier à l'intérieur est protégé ou ouvert : analysez ce dossier pour le trouver.", ["A file inside is protected or open: scan this folder to find it.", "Un archivo de dentro está protegido o abierto: analiza esta carpeta para encontrarlo.", "Eine Datei darin ist geschützt oder geöffnet: Diesen Ordner analysieren, um sie zu finden."]),
            ("Accès refusé : Windows protège cet élément.", ["Access denied: Windows protects this item.", "Acceso denegado: Windows protege este elemento.", "Zugriff verweigert: Windows schützt dieses Element."]),
            ("Introuvable : {}", ["Not found: {}", "No encontrado: {}", "Nicht gefunden: {}"]),
            ("Réessayer", ["Retry", "Reintentar", "Erneut versuchen"]),
            ("Ouvert par : {}", ["Open in: {}", "Abierto por: {}", "Geöffnet von: {}"]),
            ("Un fichier de ce dossier est ouvert par : {}", ["A file in this folder is open in: {}", "Un archivo de esta carpeta está abierto por: {}", "Eine Datei in diesem Ordner ist geöffnet von: {}"]),
            ("Enregistrez votre travail et fermez ce programme (ou terminez-le dans le Gestionnaire des tâches), puis cliquez sur Réessayer.", ["Save your work and close this program (or end it in Task Manager), then click Retry.", "Guarda tu trabajo y cierra este programa (o finalízalo en el Administrador de tareas) y luego haz clic en Reintentar.", "Speichern Sie Ihre Arbeit und schließen Sie dieses Programm (oder beenden Sie es im Task-Manager), dann auf „Erneut versuchen“ klicken."]),
            ("Windows ne dit pas lequel (souvent un service ou un antivirus). Redémarrez le PC, puis supprimez-le à nouveau.", ["Windows does not say which one (often a service or an antivirus). Restart the PC, then delete it again.", "Windows no dice cuál (a menudo un servicio o un antivirus). Reinicia el PC y vuelve a eliminarlo.", "Windows verrät nicht, welches (oft ein Dienst oder ein Virenscanner). Den PC neu starten und dann erneut löschen."]),
            ("Fait partie d'une autre installation de Windows, présente sur {} : le Windows en cours ne s'en sert pas.", ["Part of another Windows installation, on {}: the running Windows does not use it.", "Forma parte de otra instalación de Windows, en {}: el Windows en ejecución no lo usa.", "Teil einer anderen Windows-Installation auf {}: Das laufende Windows verwendet es nicht."]),
            ("Sans risque pour ce Windows. En revanche, l'ancien Windows de ce disque ne démarrera plus, et les programmes installés sur ce disque ne fonctionneront plus.", ["Safe for this Windows. However, the old Windows on that drive will no longer start, and programs installed on that drive will stop working.", "Sin riesgo para este Windows. Eso sí, el antiguo Windows de ese disco ya no arrancará y los programas instalados en ese disco dejarán de funcionar.", "Für dieses Windows unbedenklich. Das alte Windows auf diesem Laufwerk startet danach aber nicht mehr, und dort installierte Programme funktionieren nicht mehr."]),
            ("Ses fichiers appartiennent à TrustedInstaller, que même l'admin ne peut pas supprimer. Pour en prendre possession (plusieurs minutes pour un dossier Windows), dans un terminal en admin, puis supprimez-le à nouveau :", ["Its files belong to TrustedInstaller, which even admins cannot delete. To take ownership (several minutes for a Windows folder), run this in an admin terminal, then delete it again:", "Sus archivos pertenecen a TrustedInstaller, y ni siquiera el administrador puede eliminarlos. Para tomar posesión (varios minutos para una carpeta Windows), ejecuta esto en un terminal como administrador y vuelve a eliminarlo:", "Seine Dateien gehören TrustedInstaller; selbst Administratoren können sie nicht löschen. Um den Besitz zu übernehmen (bei einem Windows-Ordner mehrere Minuten), dies in einem Terminal als Administrator ausführen und dann erneut löschen:"]),
            ("Accès refusé à des fichiers à l'intérieur : ils appartiennent au système ou à TrustedInstaller.", ["Access denied to files inside: they belong to the system or to TrustedInstaller.", "Acceso denegado a archivos de dentro: pertenecen al sistema o a TrustedInstaller.", "Zugriff auf Dateien darin verweigert: Sie gehören dem System oder TrustedInstaller."]),
            ("Suppression forcée de {}… {} % ({} / {} fichiers)", ["Force-deleting {}… {} % ({} / {} files)", "Eliminación forzada de {}… {} % ({} / {} archivos)", "Erzwungenes Löschen von {}… {} % ({} / {} Dateien)"]),
            ("Confirmer : supprimer définitivement", ["Confirm: delete permanently", "Confirmar: eliminar definitivamente", "Bestätigen: endgültig löschen"]),
            ("Supprimer en forçant", ["Force delete", "Forzar eliminación", "Löschen erzwingen"]),
            ("Supprime définitivement, sans passer par la Corbeille ni changer les droits : diskray utilise le droit de restauration de l'admin, comme une sauvegarde. Plus rapide que les commandes, avec la progression.", ["Deletes permanently, without the Recycle Bin and without changing permissions: diskray uses the admin's restore privilege, like a backup tool. Faster than the commands, with progress.", "Elimina definitivamente, sin pasar por la Papelera ni cambiar los permisos: diskray usa el privilegio de restauración del administrador, como una copia de seguridad. Más rápido que los comandos, con progreso.", "Löscht endgültig, ohne Papierkorb und ohne die Berechtigungen zu ändern: diskray nutzt das Wiederherstellungsrecht des Administrators, wie eine Sicherung. Schneller als die Befehle, mit Fortschritt."]),
            ("Il faut lancer diskray en admin pour forcer la suppression.", ["diskray must run as admin to force deletion.", "Hay que ejecutar diskray como administrador para forzar la eliminación.", "diskray muss als Administrator laufen, um das Löschen zu erzwingen."]),
            ("{} éléments non supprimés (premier : {})", ["{} items not deleted (first: {})", "{} elementos no eliminados (primero: {})", "{} Elemente nicht gelöscht (erstes: {})"]),
            ("Sans passer par la Corbeille (Maj+Suppr)", ["Without going through the Recycle Bin (Shift+Del)", "Sin pasar por la Papelera (Mayús+Supr)", "Ohne Papierkorb (Umschalt+Entf)"]),
            ("Ajouter une plage de lignes à la sélection", ["Add a range of rows to the selection", "Añadir un rango de filas a la selección", "Einen Zeilenbereich zur Auswahl hinzufügen"]),
            ("Maj+clic", ["Shift+click", "Mayús+clic", "Umschalt+Klick"]),
            ("À jour : rien n'a changé depuis l'analyse (il y a {})", ["Up to date: nothing has changed since the scan ({} ago)", "Al día: nada ha cambiado desde el análisis (hace {})", "Aktuell: seit der Analyse hat sich nichts geändert (vor {})"]),
            ("Mis à jour : 1 dossier modifié depuis l'analyse", ["Updated: 1 folder changed since the scan", "Actualizado: 1 carpeta modificada desde el análisis", "Aktualisiert: 1 Ordner seit der Analyse geändert"]),
            ("Mis à jour : {} dossiers modifiés depuis l'analyse", ["Updated: {} folders changed since the scan", "Actualizado: {} carpetas modificadas desde el análisis", "Aktualisiert: {} Ordner seit der Analyse geändert"]),
            ("Mis à jour : nouvelle analyse terminée", ["Updated: new scan finished", "Actualizado: nuevo análisis terminado", "Aktualisiert: neue Analyse abgeschlossen"]),
            ("Vérification des modifications depuis l'analyse…", ["Checking for changes since the scan…", "Comprobando los cambios desde el análisis…", "Änderungen seit der Analyse werden geprüft…"]),
            ("Mise à jour en arrière-plan… {} dossiers", ["Updating in the background… {} folders", "Actualizando en segundo plano… {} carpetas", "Aktualisierung im Hintergrund… {} Ordner"]),
            ("Tous les lecteurs", ["All drives", "Todas las unidades", "Alle Laufwerke"]),
            ("Renommer", ["Rename", "Renombrar", "Umbenennen"]),
            ("Tout sélectionner", ["Select all", "Seleccionar todo", "Alle auswählen"]),
            ("Ajoute à la sélection les copies en trop, pas l'original (le plus ancien)", ["Adds the extra copies to the selection, not the original (the oldest)", "Añade a la selección las copias sobrantes, no el original (el más antiguo)", "Fügt die überzähligen Kopien zur Auswahl hinzu, nicht das Original (das älteste)"]),
            ("Ajoute à la sélection les éléments trouvés (200 au plus)", ["Adds the items found to the selection (200 at most)", "Añade a la selección los elementos encontrados (200 como máximo)", "Fügt die gefundenen Elemente zur Auswahl hinzu (höchstens 200)"]),
            ("{} copies en trop · {} récupérables", ["{} extra copies · {} to reclaim", "{} copias sobrantes · {} recuperables", "{} überzählige Kopien · {} freizugeben"]),
            ("1 copie en trop · {} récupérables", ["1 extra copy · {} to reclaim", "1 copia sobrante · {} recuperables", "1 überzählige Kopie · {} freizugeben"]),
            ("1 dossier vide", ["1 empty folder", "1 carpeta vacía", "1 leerer Ordner"]),
            ("{} dossiers vides", ["{} empty folders", "{} carpetas vacías", "{} leere Ordner"]),
            ("Analyser {} en même temps", ["Scan {} at the same time", "Analizar {} a la vez", "{} gleichzeitig analysieren"]),
            ("Dans {} · estimation", ["In {} · estimate", "En {} · estimación", "In {} · Schätzung"]),
            ("Les gros fichiers (256 Mo et plus) sont comptés exactement. Les petits fichiers d'un dossier comptent pour son extension majoritaire.", ["Big files (256 MB and more) are counted exactly. A folder's small files count for its main extension.", "Los archivos grandes (256 MB o más) se cuentan exactamente. Los archivos pequeños de una carpeta cuentan para su extensión principal.", "Große Dateien (ab 256 MB) werden genau gezählt. Die kleinen Dateien eines Ordners zählen für seine häufigste Endung."]),
            ("Dans {}, estimation : les gros fichiers (256 Mo et plus) sont comptés exactement, les petits fichiers d'un dossier comptent pour son extension majoritaire.", ["In {}, estimate: big files (256 MB and more) are counted exactly, a folder's small files count for its main extension.", "En {}, estimación: los archivos grandes (256 MB o más) se cuentan exactamente, los pequeños de una carpeta cuentan para su extensión principal.", "In {}, Schätzung: große Dateien (ab 256 MB) werden genau gezählt, die kleinen Dateien eines Ordners zählen für seine häufigste Endung."]),
            ("Gros fichiers en double", ["Duplicate big files", "Archivos grandes duplicados", "Doppelte große Dateien"]),
            ("Ctrl+molette", ["Ctrl+wheel", "Ctrl+rueda", "Strg+Mausrad"]),
            ("Taille du texte", ["Text size", "Tamaño del texto", "Textgröße"]),
            ("Vue", ["View", "Vista", "Ansicht"]),
            ("Carte", ["Map", "Mapa", "Karte"]),
            ("Anneaux", ["Rings", "Anillos", "Ringe"]),
            ("Bandes", ["Bands", "Bandas", "Bänder"]),
            ("Couleur", ["Colour", "Color", "Farbe"]),
            ("Par dossier", ["By folder", "Por carpeta", "Nach Ordner"]),
            ("Par âge", ["By age", "Por antigüedad", "Nach Alter"]),
            ("Date de la dernière modification : récent en gris, ancien en ambre vif", [
                "Date of last change: recent in grey, old in bright amber",
                "Fecha de la última modificación: reciente en gris, antiguo en ámbar vivo",
                "Datum der letzten Änderung: neu in Grau, alt in kräftigem Bernstein",
            ]),
            ("récent", ["recent", "reciente", "neu"]),
            ("plus de 5 ans", ["over 5 years", "más de 5 años", "über 5 Jahre"]),
            ("Modifié il y a {}", ["Modified {} ago", "Modificado hace {}", "Vor {} geändert"]),
            ("Dernière modification il y a {}", ["Last change {} ago", "Última modificación hace {}", "Letzte Änderung vor {}"]),
            ("moins d'un jour", ["less than a day", "menos de un día", "weniger als einem Tag"]),
            ("{} jours", ["{} days", "{} días", "{} Tagen"]),
            ("{} mois", ["{} months", "{} meses", "{} Monaten"]),
            ("{} ans", ["{} years", "{} años", "{} Jahren"]),
            ("Clic : remonter", ["Click: go up", "Clic: subir", "Klick: nach oben"]),
            ("Place réellement occupée : tient compte de la compression NTFS, des fichiers creux et des fichiers OneDrive en ligne uniquement", [
                "Space actually used: accounts for NTFS compression, sparse files and online-only OneDrive files",
                "Espacio realmente ocupado: tiene en cuenta la compresión NTFS, los archivos dispersos y los archivos de OneDrive solo en línea",
                "Tatsächlich belegter Platz: berücksichtigt NTFS-Komprimierung, Sparse-Dateien und reine Online-Dateien von OneDrive",
            ]),
            ("Langue", ["Language", "Idioma", "Sprache"]),
            ("Arborescence", ["Tree", "Árbol", "Verzeichnisbaum"]),
            ("Taille", ["Size", "Tamaño", "Größe"]),
            ("Cliquez sur un lecteur à gauche pour voir ce qui prend de la place", [
                "Click a drive on the left to see what takes up space",
                "Haga clic en una unidad a la izquierda para ver qué ocupa espacio",
                "Klicken Sie links auf ein Laufwerk, um zu sehen, was Platz belegt",
            ]),
            ("Analyse de {}\n\n{} dossiers · {} fichiers · {}\n{} s", [
                "Scanning {}\n\n{} folders · {} files · {}\n{} s",
                "Analizando {}\n\n{} carpetas · {} archivos · {}\n{} s",
                "Scanne {}\n\n{} Ordner · {} Dateien · {}\n{} s",
            ]),
            ("Sans droits admin, ce scan parcourt les dossiers un par un.\nEn admin, diskray lit directement la table du disque (MFT) : ~{}× plus rapide.", [
                "Without admin rights, this scan walks folders one by one.\nAs admin, diskray reads the disk's file table (MFT) directly: ~{}× faster.",
                "Sin derechos de administrador, este análisis recorre las carpetas una a una.\nComo administrador, diskray lee directamente la tabla del disco (MFT): ~{}× más rápido.",
                "Ohne Administratorrechte durchläuft dieser Scan die Ordner einzeln.\nAls Administrator liest diskray direkt die Dateitabelle (MFT): ~{}× schneller.",
            ]),
            ("Relancer en admin", ["Relaunch as admin", "Reiniciar como administrador", "Als Administrator neu starten"]),
            ("Fichiers de ce dossier", ["Files in this folder", "Archivos de esta carpeta", "Dateien in diesem Ordner"]),
            ("Fichier", ["File", "Archivo", "Datei"]),
            ("{} · {} · {} fichiers · {} % de l'analyse", ["{} · {} · {} files · {} % of the scan", "{} · {} · {} archivos · {} % del análisis", "{} · {} · {} Dateien · {} % des Scans"]),
            ("{} · {} · {} % de l'analyse", ["{} · {} · {} % of the scan", "{} · {} · {} % del análisis", "{} · {} · {} % des Scans"]),
            // Filtres des pistes de ménage, écrits dans la langue de l'interface.
            ("Restaurer", ["Restore", "Restaurar", "Wiederherstellen"]),
            (">1Go", [">1GB", ">1GB", ">1GB"]),
            (">2ans", [">2y", ">2años", ">2jahre"]),
            (":doublons", [":duplicates", ":duplicados", ":duplikate"]),
            ("Double-clic : entrer · Clic droit : actions · Suppr : Corbeille", [
                "Double-click: open · Right-click: actions · Del: Recycle Bin",
                "Doble clic: entrar · Clic derecho: acciones · Supr: Papelera",
                "Doppelklick: öffnen · Rechtsklick: Aktionen · Entf: Papierkorb",
            ]),
            ("{}\n{} · {} % du parent · {} fichiers", ["{}\n{} · {} % of parent · {} files", "{}\n{} · {} % de la carpeta superior · {} archivos", "{}\n{} · {} % des übergeordneten Ordners · {} Dateien"]),
            ("Lecteur USB", ["USB drive", "Unidad USB", "USB-Laufwerk"]),
            ("Disque local", ["Local disk", "Disco local", "Lokaler Datenträger"]),
            ("Erreur Windows {}", ["Windows error {}", "Error de Windows {}", "Windows-Fehler {}"]),
            ("Refusé : c'est la racine d'un lecteur", ["Refused: this is a drive root", "Rechazado: es la raíz de una unidad", "Abgelehnt: Dies ist das Stammverzeichnis eines Laufwerks"]),
            ("échec de la suppression (code {})", ["deletion failed (code {})", "error al eliminar (código {})", "Löschen fehlgeschlagen (Code {})"]),
            ("suppression annulée", ["deletion cancelled", "eliminación cancelada", "Löschen abgebrochen"]),
            ("[fichiers]", ["[files]", "[archivos]", "[Dateien]"]),
            ("disque virtuel · {}", ["virtual disk · {}", "disco virtual · {}", "virtuelle Festplatte · {}"]),
            ("Analyser le contenu (ext4)", ["Scan contents (ext4)", "Analizar el contenido (ext4)", "Inhalt scannen (ext4)"]),
            ("{} est utilisé par une machine virtuelle : impossible de le lire", [
                "{} is in use by a virtual machine and cannot be read",
                "{} está en uso por una máquina virtual: no se puede leer",
                "{} wird von einer virtuellen Maschine verwendet und kann nicht gelesen werden",
            ]),
            ("Mode lent : WSL verrouille son disque ext4.vhdx, l'analyse passe donc par son partage réseau. Elle est plus lente et ne lit pas les dossiers réservés à root.\nArrêtez WSL (wsl --shutdown) pour que diskray lise directement le disque, en entier.", [
                "Slow mode: WSL is locking its ext4.vhdx disk, so the scan goes through its network share. It is slower and cannot read folders reserved for root.\nStop WSL (wsl --shutdown) so diskray can read the whole disk directly.",
                "Modo lento: WSL bloquea su disco ext4.vhdx, así que el análisis pasa por su recurso compartido de red. Es más lento y no lee las carpetas reservadas a root.\nDetenga WSL (wsl --shutdown) para que diskray lea el disco completo directamente.",
                "Langsamer Modus: WSL sperrt seine Festplatte ext4.vhdx, daher läuft der Scan über die Netzwerkfreigabe. Er ist langsamer und kann Ordner, die root vorbehalten sind, nicht lesen.\nBeenden Sie WSL (wsl --shutdown), damit diskray die ganze Festplatte direkt liest.",
            ]),
            ("mode lent : partage réseau de WSL", ["slow mode: WSL network share", "modo lento: recurso compartido de WSL", "langsamer Modus: WSL-Netzwerkfreigabe"]),
            ("image disque de WSL (en marche)", ["WSL disk image (running)", "imagen de disco de WSL (en ejecución)", "WSL-Datenträgerabbild (läuft)"]),
            ("WSL tourne : son disque a été lu directement, mais les toutes dernières écritures, encore en mémoire dans WSL, peuvent manquer.", [
                "WSL is running: its disk was read directly, but the very latest writes, still in WSL's memory, may be missing.",
                "WSL está en ejecución: su disco se leyó directamente, pero pueden faltar las escrituras más recientes, aún en la memoria de WSL.",
                "WSL läuft: Die Festplatte wurde direkt gelesen, aber die allerletzten Schreibvorgänge, die noch im Speicher von WSL liegen, können fehlen.",
            ]),
            ("lecture directe de l'image disque (ext4)", ["direct disk image read (ext4)", "lectura directa de la imagen de disco (ext4)", "direktes Lesen des Datenträgerabbilds (ext4)"]),
            ("Image disque en lecture seule : la suppression est désactivée.", [
                "Read-only disk image: deletion is disabled.",
                "Imagen de disco de solo lectura: la eliminación está desactivada.",
                "Schreibgeschütztes Datenträgerabbild: Löschen ist deaktiviert.",
            ]),
            ("Analyse annulée", ["Scan cancelled", "Análisis cancelado", "Scan abgebrochen"]),
            ("pas de système ext4 dans ce disque", ["no ext4 file system on this disk", "no hay sistema ext4 en este disco", "kein ext4-Dateisystem auf diesem Datenträger"]),
            // Ligne de commande et serveur MCP.
            ("{} — {} ({} sur le disque) · {} fichiers · {} dossiers · scan {} s", [
                "{} — {} ({} on disk) · {} files · {} folders · scan {} s",
                "{} — {} ({} en disco) · {} archivos · {} carpetas · análisis {} s",
                "{} — {} ({} auf Datenträger) · {} Dateien · {} Ordner · Scan {} s",
            ]),
            ("en cache depuis {}", ["cached for {}", "en caché desde hace {}", "seit {} im Cache"]),
            ("{} dossiers inaccessibles (tailles minimales)", [
                "{} inaccessible folders (sizes are minimums)",
                "{} carpetas inaccesibles (tamaños mínimos)",
                "{} Ordner nicht zugänglich (Größen sind Mindestwerte)",
            ]),
            ("[fichiers posés directement ici]", ["[files directly in this folder]", "[archivos directamente aquí]", "[Dateien direkt in diesem Ordner]"]),
            ("(fichier)", ["(file)", "(archivo)", "(Datei)"]),
            ("… {} autres plus petits", ["… {} smaller others", "… {} más pequeños", "… {} weitere, kleinere"]),
            ("Plus gros fichiers sous {} ({} de 256 Mo et plus) :", [
                "Largest files under {} ({} of 256 MB or more):",
                "Archivos más grandes en {} ({} de 256 MB o más):",
                "Größte Dateien unter {} ({} ab 256 MB):",
            ]),
            ("{} dossiers inaccessibles sous {} (leur contenu n'est pas compté) :", [
                "{} inaccessible folders under {} (their contents are not counted):",
                "{} carpetas inaccesibles en {} (su contenido no se cuenta):",
                "{} nicht zugängliche Ordner unter {} (ihr Inhalt wird nicht gezählt):",
            ]),
            ("{} : absent du scan de {}", ["{}: not in the scan of {}", "{}: no está en el análisis de {}", "{}: nicht im Scan von {}"]),
            ("{} : dossier introuvable (ou fichier : donner son dossier ; les images .vhdx sont acceptées)", [
                "{}: folder not found (or a file: give its folder; .vhdx images are accepted)",
                "{}: carpeta no encontrada (o es un archivo: indique su carpeta; se aceptan imágenes .vhdx)",
                "{}: Ordner nicht gefunden (oder eine Datei: ihren Ordner angeben; .vhdx-Abbilder werden akzeptiert)",
            ]),
            ("paramètre « path » manquant", ["missing “path” parameter", "falta el parámetro «path»", "Parameter „path“ fehlt"]),
            ("min_size : taille attendue, ex. « 500M », « 1G »", [
                "min_size: expected a size, e.g. “500M”, “1G”",
                "min_size: se esperaba un tamaño, p. ej. «500M», «1G»",
                "min_size: Größe erwartet, z. B. „500M“, „1G“",
            ]),
            ("outil inconnu : {}", ["unknown tool: {}", "herramienta desconocida: {}", "unbekanntes Werkzeug: {}"]),
            ("{} dossiers exclus des analyses", ["{} folders excluded from scans", "{} carpetas excluidas de los análisis", "{} Ordner von Analysen ausgeschlossen"]),
            ("{} dossiers vides supprimés", ["{} empty folders deleted", "{} carpetas vacías eliminadas", "{} leere Ordner gelöscht"]),
            ("{} dossiers vides, sans aucun fichier", ["{} empty folders, with no file at all", "{} carpetas vacías, sin ningún archivo", "{} leere Ordner, ohne jede Datei"]),
            ("{} gardés (pas vides sur le disque)", ["{} kept (not empty on disk)", "{} conservadas (no vacías en el disco)", "{} behalten (auf dem Datenträger nicht leer)"]),
            ("Analyse précédente illisible", ["Previous scan unreadable", "Análisis anterior ilegible", "Frühere Analyse nicht lesbar"]),
            ("Chaque dossier est vérifié de nouveau sur le disque. Ceux qui contiennent un fichier, une jonction ou un lien sont gardés, comme les dossiers du système.", ["Each folder is checked again on disk. Those holding a file, a junction or a link are kept, as are system folders.", "Cada carpeta se comprueba de nuevo en el disco. Las que contienen un archivo, una unión o un enlace se conservan, igual que las carpetas del sistema.", "Jeder Ordner wird erneut auf dem Datenträger geprüft. Ordner mit einer Datei, einer Verzeichnisverbindung oder einem Link bleiben erhalten, ebenso Systemordner."]),
            ("Doublons : comparaison d'échantillons… {} %", ["Duplicates: comparing samples… {}%", "Duplicados: comparando muestras… {} %", "Duplikate: Stichproben werden verglichen… {} %"]),
            ("Doublons : lecture des fichiers entiers… {} % ({} / {})", ["Duplicates: reading whole files… {}% ({} / {})", "Duplicados: leyendo archivos completos… {} % ({} / {})", "Duplikate: ganze Dateien werden gelesen… {} % ({} / {})"]),
            ("Doublons vérifiés · {} fichiers non lus (en ligne uniquement, verrouillés ou modifiés)", ["Duplicates verified · {} files not read (online-only, locked or changed)", "Duplicados verificados · {} archivos no leídos (solo en línea, bloqueados o modificados)", "Duplikate geprüft · {} Dateien nicht gelesen (nur online, gesperrt oder geändert)"]),
            ("Doublons vérifiés par empreinte", ["Duplicates verified by hash", "Duplicados verificados por huella", "Duplikate per Prüfsumme geprüft"]),
            ("Exclusion retirée : visible à la prochaine analyse", ["Exclusion removed: visible at the next scan", "Exclusión quitada: visible en el próximo análisis", "Ausschluss entfernt: bei der nächsten Analyse sichtbar"]),
            ("Export CSV…", ["CSV export…", "Exportación CSV…", "CSV-Export…"]),
            ("Export impossible : {}", ["Export failed: {}", "No se pudo exportar: {}", "Export fehlgeschlagen: {}"]),
            ("Exporté : {} lignes dans {}", ["Exported: {} rows to {}", "Exportado: {} filas en {}", "Exportiert: {} Zeilen nach {}"]),
            ("Suppression des dossiers vides…", ["Deleting empty folders…", "Eliminando carpetas vacías…", "Leere Ordner werden gelöscht…"]),
            ("À propos", ["About", "Acerca de", "Über"]),
            ("baisse", ["shrank", "bajada", "gesunken"]),
            ("Code source, problèmes et idées (GitHub)", ["Source code, issues and ideas (GitHub)", "Código fuente, problemas e ideas (GitHub)", "Quellcode, Probleme und Ideen (GitHub)"]),
            ("Comment brancher le serveur MCP", ["How to connect the MCP server", "Cómo conectar el servidor MCP", "MCP-Server anbinden"]),
            ("Compare avec une analyse d'un autre jour. diskray en garde une par jour (les six dernières) quand « Garder les analyses entre deux lancements » est coché : revenez un autre jour.", ["Compares with a scan from another day. diskray keeps one per day (the last six) when “Keep between launches” is ticked: come back another day.", "Compara con un análisis de otro día. diskray guarda uno por día (los seis últimos) si «Conservar entre dos inicios» está marcado: vuelva otro día.", "Vergleicht mit einer Analyse von einem anderen Tag. diskray behält eine pro Tag (die letzten sechs), wenn „Zwischen Starts behalten“ aktiviert ist: Schauen Sie an einem anderen Tag wieder vorbei."]),
            ("Couleur : {}", ["Color: {}", "Color: {}", "Farbe: {}"]),
            ("Depuis le {}", ["Since {}", "Desde el {}", "Seit {}"]),
            ("Dernière modification", ["Last modified", "Última modificación", "Letzte Änderung"]),
            ("diskray {} · licence MIT", ["diskray {} · MIT license", "diskray {} · licencia MIT", "diskray {} · MIT-Lizenz"]),
            ("Dossiers exclus", ["Excluded folders", "Carpetas excluidas", "Ausgeschlossene Ordner"]),
            ("Évolution depuis le {}", ["Change since {}", "Evolución desde el {}", "Veränderung seit {}"]),
            ("Évolution", ["Change over time", "Evolución", "Veränderung"]),
            ("Exclure", ["Exclude", "Excluir", "Ausschließen"]),
            ("Export CSV du dossier affiché", ["CSV export of the folder shown", "Exportación CSV de la carpeta mostrada", "CSV-Export des angezeigten Ordners"]),
            ("Exporter", ["Export", "Exportar", "Exportieren"]),
            ("Fichier bien plus court, plus facile à lire pour une IA", ["Much shorter file, easier for an AI to read", "Archivo mucho más corto, más fácil de leer para una IA", "Viel kürzere Datei, für eine KI leichter zu lesen"]),
            ("hausse · nouveau", ["grew · new", "subida · nuevo", "gewachsen · neu"]),
            ("Ni comptés, ni affichés, ni parcourus. Un chemin complet (D:\\Sauvegardes) ou un nom de dossier, avec * au besoin (node_modules, *.cache).", ["Not counted, shown or walked. A full path (D:\\Backups) or a folder name, with * if needed (node_modules, *.cache).", "Ni contadas, ni mostradas, ni recorridas. Una ruta completa (D:\\Copias) o un nombre de carpeta, con * si hace falta (node_modules, *.cache).", "Weder gezählt noch angezeigt noch durchsucht. Ein vollständiger Pfad (D:\\Sicherungen) oder ein Ordnername, bei Bedarf mit * (node_modules, *.cache)."]),
            ("node_modules, D:\\Sauvegardes…", ["node_modules, D:\\Backups…", "node_modules, D:\\Copias…", "node_modules, D:\\Sicherungen…"]),
            ("Orange : a grossi · bleu : a diminué · violet : nouveau · gris : inchangé", ["Orange: grew · blue: shrank · purple: new · gray: unchanged", "Naranja: creció · azul: disminuyó · violeta: nuevo · gris: sin cambios", "Orange: gewachsen · Blau: geschrumpft · Violett: neu · Grau: unverändert"]),
            ("Réglages", ["Settings", "Ajustes", "Einstellungen"]),
            ("Retirer (visible à la prochaine analyse)", ["Remove (visible at the next scan)", "Quitar (visible en el próximo análisis)", "Entfernen (bei der nächsten Analyse sichtbar)"]),
            ("Seulement ce qui pèse 100 Mo et plus…", ["Only items of 100 MB or more…", "Solo lo que pesa 100 MB o más…", "Nur Elemente ab 100 MB…"]),
            ("Soutenir diskray (Ko-fi)", ["Support diskray (Ko-fi)", "Apoyar diskray (Ko-fi)", "diskray unterstützen (Ko-fi)"]),
            ("Tout le contenu…", ["Everything…", "Todo el contenido…", "Gesamter Inhalt…"]),
            ("Un assistant qui tourne sur ce PC (Claude Code, Codex, Cursor…) n'a pas besoin d'export : le serveur MCP de diskray (diskray-cli mcp) lui donne les tailles directement.", ["An assistant running on this PC (Claude Code, Codex, Cursor…) needs no export: diskray's MCP server (diskray-cli mcp) gives it the sizes directly.", "Un asistente que se ejecuta en este PC (Claude Code, Codex, Cursor…) no necesita exportación: el servidor MCP de diskray (diskray-cli mcp) le da los tamaños directamente.", "Ein Assistent, der auf diesem PC läuft (Claude Code, Codex, Cursor…), braucht keinen Export: Der MCP-Server von diskray (diskray-cli mcp) liefert ihm die Größen direkt."]),
            ("Une analyse par jour est aussi gardée (les six dernières) : Couleur > Évolution montre ce qui a grossi depuis.", ["One scan per day is also kept (the last six): Color > Change over time shows what grew since.", "También se guarda un análisis por día (los seis últimos): Color > Evolución muestra lo que ha crecido desde entonces.", "Außerdem wird eine Analyse pro Tag behalten (die letzten sechs): Farbe > Veränderung zeigt, was seitdem gewachsen ist."]),
            ("Une ligne par dossier et par fichier de 256 Mo et plus : chemin complet, tailles en octets, nombre de fichiers, date. Pour un tableur, ou à joindre dans un chat avec une IA.", ["One row per folder and per file of 256 MB or more: full path, sizes in bytes, file count, date. For a spreadsheet, or to attach in a chat with an AI.", "Una fila por carpeta y por archivo de 256 MB o más: ruta completa, tamaños en bytes, número de archivos, fecha. Para una hoja de cálculo, o para adjuntar en un chat con una IA.", "Eine Zeile pro Ordner und pro Datei ab 256 MB: vollständiger Pfad, Größen in Bytes, Anzahl der Dateien, Datum. Für eine Tabellenkalkulation oder zum Anhängen in einem Chat mit einer KI."]),
            ("{} copies confirmées · {} récupérables", ["{} confirmed copies · {} recoverable", "{} copias confirmadas · {} recuperables", "{} bestätigte Kopien · {} freizugeben"]),
            ("{} copies probables · {}", ["{} likely copies · {}", "{} copias probables · {}", "{} wahrscheinliche Kopien · {}"]),
            ("1 copie confirmée · {} récupérables", ["1 confirmed copy · {} recoverable", "1 copia confirmada · {} recuperables", "1 bestätigte Kopie · {} freizugeben"]),
            ("1 copie probable · {}", ["1 likely copy · {}", "1 copia probable · {}", "1 wahrscheinliche Kopie · {}"]),
            ("Lit les fichiers de même taille (quel que soit le nom) et ne garde que ceux au contenu identique (SHA-256). Les fichiers OneDrive en ligne uniquement ne sont pas téléchargés.", ["Reads files of the same size (whatever their name) and keeps only those with identical content (SHA-256). OneDrive online-only files are not downloaded.", "Lee los archivos del mismo tamaño (sea cual sea su nombre) y solo conserva los de contenido idéntico (SHA-256). Los archivos de OneDrive solo en línea no se descargan.", "Liest Dateien gleicher Größe (unabhängig vom Namen) und behält nur die mit identischem Inhalt (SHA-256). Reine Online-Dateien von OneDrive werden nicht heruntergeladen."]),
            ("Supprimer les dossiers vides", ["Delete empty folders", "Eliminar carpetas vacías", "Leere Ordner löschen"]),
            ("Vérifier par empreinte", ["Verify by hash", "Verificar por huella", "Per Prüfsumme prüfen"]),
            ("+{} depuis le {}", ["+{} since {}", "+{} desde el {}", "+{} seit {}"]),
            ("−{} depuis le {}", ["−{} since {}", "−{} desde el {}", "−{} seit {}"]),
            ("Inchangé depuis le {}", ["Unchanged since {}", "Sin cambios desde el {}", "Unverändert seit {}"]),
            ("Nouveau depuis le {}", ["New since {}", "Nuevo desde el {}", "Neu seit {}"]),
            ("Exclure des analyses", ["Exclude from scans", "Excluir de los análisis", "Von Analysen ausschließen"]),
            ("Exporter en CSV…", ["Export to CSV…", "Exportar a CSV…", "Als CSV exportieren…"]),
        ];
        rows.iter().copied().collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trf_and_numbers() {
        set_lang(Lang::En);
        assert_eq!(
            trf("Supprimé : {} ({} libérés)", &[&"a", &"1 GB"]),
            "Deleted: a (1 GB freed)"
        );
        assert_eq!(fnum(3.26, 1), "3.3");
        set_lang(Lang::De);
        assert_eq!(fnum(3.5, 1), "3,5");
        assert_eq!(tr("texte sans traduction"), "texte sans traduction");
        set_lang(Lang::Fr);
        assert_eq!(tr("Annuler"), "Annuler");
        assert_eq!(fmt_count(1_234_567), "1\u{202f}234\u{202f}567");
        assert_eq!(fmt_size(3 << 29), "1,5 Go");
    }

    /// Littéraux passés à `tr("…")` / `trf("…", …)` dans `src`, décodés comme Rust le ferait.
    fn keys_in(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        for pat in ["tr(", "trf("] {
            for (i, _) in src.match_indices(pat) {
                let before = src[..i].chars().next_back();
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                // Le texte peut commencer à la ligne suivante (cargo fmt).
                let Some(rest) = src[i + pat.len()..].trim_start().strip_prefix('"') else {
                    continue;
                };
                let mut key = String::new();
                let mut chars = rest.chars();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => key.push('\n'),
                            Some(e) => key.push(e),
                            None => {}
                        },
                        c => key.push(c),
                    }
                }
                out.push(key);
            }
        }
        out
    }

    #[test]
    fn every_key_is_translated() {
        fn rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    rs_files(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        rs_files(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        assert!(files.len() > 10);
        let mut missing = Vec::new();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap().replace("\r\n", "\n");
            // Les tests utilisent exprès des textes sans traduction.
            let code = text.split("#[cfg(test)]").next().unwrap_or_default();
            for k in keys_in(code) {
                if !table().contains_key(k.as_str()) {
                    missing.push(format!("{}: {k:?}", f.display()));
                } else if !zh_table().contains_key(k.as_str()) {
                    missing.push(format!("{} (zh): {k:?}", f.display()));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "sans traduction :\n{}",
            missing.join("\n")
        );
        assert_eq!(
            keys_in(
                r#"x.tr("a\"b\\c\n") ctr("no") trf("d {}", &[&1]) tr(x) tr(
                "e")"#
            ),
            ["a\"b\\c\n", "e", "d {}"]
        );
    }
}
