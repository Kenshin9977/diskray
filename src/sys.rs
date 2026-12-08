//! Petits appels Windows : lecteurs, espace libre, mémoire du processus.

use crate::i18n::{tr, trf};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::{GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetLogicalDrives, GetVolumeInformationW, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_CDROM, DRIVE_REMOTE, DRIVE_REMOVABLE};

/// Texte terminé par un zéro, pour les fonctions « W » de Windows.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `CreateFileW` sur un chemin existant (`path` terminé par un zéro). Err : code d'erreur Windows.
pub(crate) fn open(path: &[u16], access: u32, share: u32, flags: u32) -> Result<OwnedHandle, u32> {
    debug_assert_eq!(path.last(), Some(&0));
    // SAFETY: `path` est terminé par un zéro et vit pendant l'appel ; pas d'attributs de
    // sécurité ni de modèle (pointeurs nuls permis).
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            access,
            share,
            std::ptr::null(),
            OPEN_EXISTING,
            flags,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        // SAFETY: aucune précondition ; lit l'erreur du thread juste après l'échec.
        Err(unsafe { GetLastError() })
    } else {
        // SAFETY: handle valide tout juste ouvert, dont personne d'autre n'est propriétaire.
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }
}

/// Volume `\\.\X:` (pas besoin des droits admin si `access` vaut 0).
pub(crate) fn open_volume(letter: char, access: u32, flags: u32) -> Result<OwnedHandle, u32> {
    open(
        &wide(&format!(r"\\.\{letter}:")),
        access,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        flags,
    )
}

pub(crate) fn raw(h: &OwnedHandle) -> HANDLE {
    h.as_raw_handle()
}

/// `DeviceIoControl` avec une requête et une réponse de taille fixe. false en cas d'échec.
pub(crate) fn ioctl<I, O>(h: &OwnedHandle, code: u32, input: Option<&I>, out: &mut O) -> bool {
    let (ip, il) = input.map_or((std::ptr::null(), 0), |i| {
        (std::ptr::from_ref(i).cast(), size_of::<I>() as u32)
    });
    let mut ret = 0u32;
    // SAFETY: `h` est un handle ouvert emprunté ; `input` (ou nul) et `out` sont des
    // références valides de `size_of::<I>()` et `size_of::<O>()` octets pendant l'appel
    // (synchrone, pas d'OVERLAPPED). L'appelant choisit pour `O` une structure C de Windows
    // pour laquelle tout motif d'octets est valide.
    let ok = unsafe {
        DeviceIoControl(
            raw(h),
            code,
            ip,
            il,
            std::ptr::from_mut(out).cast(),
            size_of::<O>() as u32,
            &mut ret,
            std::ptr::null_mut(),
        )
    };
    ok != 0
}

pub struct Drive {
    pub root: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
    pub removable: bool,
    /// Lecteur réseau.
    pub network: bool,
    /// Système de fichiers (« NTFS », « exFAT »…).
    pub fs: String,
}

/// Texte d'un tampon terminé par un zéro.
fn from_wide(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)])
}

pub fn drives() -> Vec<Drive> {
    // SAFETY: aucune précondition.
    let mask = unsafe { GetLogicalDrives() };
    let mut v = Vec::new();
    for i in 0..26u8 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i) as char);
        let w = wide(&root);
        // SAFETY: `w` est terminé par un zéro et vit pendant l'appel.
        let kind = unsafe { GetDriveTypeW(w.as_ptr()) };
        // Les lecteurs réseau sont gardés ; les lecteurs vides (CD, carte) sautés.
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: `w` terminé par un zéro ; `total` et `free` sont des u64 locaux modifiables ;
        // le paramètre facultatif est nul.
        let ok =
            unsafe { GetDiskFreeSpaceExW(w.as_ptr(), std::ptr::null_mut(), &mut total, &mut free) };
        if ok == 0 || total == 0 {
            continue;
        }
        let mut buf = [0u16; 128];
        let mut fsbuf = [0u16; 32];
        // SAFETY: `w` terminé par un zéro ; `buf` et `fsbuf` sont des tableaux locaux dont la
        // longueur passée est exacte ; les sorties facultatives sont nulles.
        let got = unsafe {
            GetVolumeInformationW(
                w.as_ptr(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fsbuf.as_mut_ptr(),
                fsbuf.len() as u32,
            )
        };
        let mut label = if got != 0 {
            from_wide(&buf)
        } else {
            String::new()
        };
        if label.is_empty() {
            label = if kind == DRIVE_REMOVABLE {
                tr("Lecteur USB")
            } else {
                tr("Disque local")
            }
            .into();
        }
        v.push(Drive {
            root,
            label,
            total,
            free,
            removable: kind == DRIVE_REMOVABLE || kind == DRIVE_CDROM,
            network: kind == DRIVE_REMOTE,
            fs: from_wide(&fsbuf),
        });
    }
    v
}

/// Mémoire du processus, en octets.
#[derive(Clone, Copy, Default)]
pub struct Memory {
    pub working_set: u64,
    pub private: u64,
    pub peak_private: u64,
}

pub fn memory() -> Memory {
    // SAFETY: PROCESS_MEMORY_COUNTERS_EX est une structure C d'entiers (zéro valide) ; `cb`
    // donne sa taille exacte ; le pseudo-handle du processus courant n'a pas à être fermé.
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), std::ptr::from_mut(&mut c).cast(), c.cb) == 0 {
            return Memory::default();
        }
        Memory {
            working_set: c.WorkingSetSize as u64,
            private: c.PrivateUsage as u64,
            peak_private: c.PeakPagefileUsage as u64,
        }
    }
}

/// Message d'erreur Windows dans la langue de l'interface si Windows l'a, sinon celle du système.
pub fn error_text(code: u32) -> String {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
    };
    let mut buf = [0u16; 512];
    // SAFETY: `buf` est un tableau de 512 u16 emprunté en écriture, longueur passée exacte ;
    // IGNORE_INSERTS : pas d'arguments à lire, source et arguments nuls.
    let call = |lang: u32, buf: &mut [u16; 512]| unsafe {
        FormatMessageW(
            FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
            std::ptr::null(),
            code,
            lang,
            buf.as_mut_ptr(),
            buf.len() as u32,
            std::ptr::null(),
        )
    };
    let mut n = call(crate::i18n::lang().langid(), &mut buf);
    if n == 0 {
        n = call(0, &mut buf); // langue absente de Windows : celle du système
    }
    let s = String::from_utf16_lossy(&buf[..n as usize])
        .trim()
        .trim_end_matches('.')
        .to_string();
    if s.is_empty() {
        trf("Erreur Windows {}", &[&code])
    } else {
        s
    }
}

/// Supprime un fichier ou un dossier. `recycle` : vers la Corbeille (annulable).
pub fn delete(path: &str, recycle: bool) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_WANTNUKEWARNING,
        SHFILEOPSTRUCTW, SHFileOperationW,
    };
    let p = std::path::Path::new(path);
    if p.parent().is_none() {
        return Err(tr("Refusé : c'est la racine d'un lecteur").into());
    }
    if !recycle {
        let r = if p.is_dir() {
            std::fs::remove_dir_all(p)
        } else {
            std::fs::remove_file(p)
        };
        return r.map_err(|e| e.to_string());
    }
    // pFrom doit finir par deux zéros.
    let from: Vec<u16> = path.encode_utf16().chain([0, 0]).collect();
    // SAFETY: SHFILEOPSTRUCTW est une structure C d'entiers et de pointeurs : tout à zéro
    // (pointeurs nuls) est valide.
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    // WANTNUKEWARNING : si c'est trop gros pour la Corbeille, Windows demande
    // avant de supprimer définitivement, au lieu de le faire en silence. NOERRORUI : pas de
    // fenêtre d'erreur de Windows (fichier utilisé, accès refusé) : diskray explique lui-même.
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_WANTNUKEWARNING) as u16;
    // SAFETY: `op` est initialisé ; `op.pFrom` pointe `from`, terminé par deux zéros et
    // vivant jusqu'à la fin de la fonction ; `pTo` est nul (inutile pour FO_DELETE).
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 {
        return Err(trf(
            "échec de la suppression (code {})",
            &[&format!("{rc:#x}")],
        ));
    }
    if op.fAnyOperationsAborted != 0 || p.exists() {
        return Err(tr("suppression annulée").into());
    }
    Ok(())
}

/// Remet à sa place le dernier élément envoyé à la Corbeille depuis `path`, comme
/// « Restaurer » dans l'Explorateur : `X:\$Recycle.Bin\<SID>\$Ixxx` décrit l'élément
/// (version, taille, date, chemin d'origine), `$Rxxx` est l'élément lui-même.
pub fn restore_recycled(path: &str) -> Result<(), String> {
    let letter = crate::paths::drive_of(path).ok_or_else(|| tr("pas de Corbeille ici"))?;
    let bin = std::path::PathBuf::from(format!("{letter}:\\$Recycle.Bin"));
    let want = path.trim_end_matches('\\').to_lowercase();
    let mut best: Option<(i64, std::path::PathBuf)> = None;
    // Seul le dossier de l'utilisateur courant est lisible : les autres sont ignorés.
    for user in std::fs::read_dir(&bin)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let Ok(items) = std::fs::read_dir(user.path()) else {
            continue;
        };
        for it in items.flatten() {
            if !it.file_name().to_string_lossy().starts_with("$I") {
                continue;
            }
            let Some((when, orig)) = std::fs::read(it.path()).ok().and_then(|b| recycle_info(&b))
            else {
                continue;
            };
            if orig.trim_end_matches('\\').to_lowercase() == want
                && best.as_ref().is_none_or(|x| when > x.0)
            {
                best = Some((when, it.path()));
            }
        }
    }
    let (_, info) = best.ok_or_else(|| tr("introuvable dans la Corbeille"))?;
    let name = info.file_name().unwrap_or_default().to_string_lossy();
    let data = info.with_file_name(format!("$R{}", &name[2..]));
    if std::path::Path::new(path).exists() {
        return Err(tr("un élément du même nom existe déjà").into());
    }
    std::fs::rename(&data, path).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&info);
    Ok(())
}

/// `$I` : (date de suppression, chemin d'origine). Version 1 (Vista) : chemin de
/// 260 caractères ; version 2 (Windows 10+) : longueur puis chemin.
fn recycle_info(b: &[u8]) -> Option<(i64, String)> {
    let num = |o: usize| Some(i64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?));
    let (version, when) = (num(0)?, num(16)?);
    let raw = match version {
        1 => b.get(24..24 + 520)?,
        2 => {
            let n = u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize;
            b.get(28..28 + n * 2)?
        }
        _ => return None,
    };
    let w: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .take_while(|&c| c != 0)
        .collect();
    Some((when, String::from_utf16_lossy(&w)))
}

/// Réglage Windows « Afficher les animations » : false s'il est coupé.
pub fn animations_enabled() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut on: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION écrit un BOOL (i32) dans `on`, local modifiable.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            std::ptr::from_mut(&mut on).cast(),
            0,
        )
    };
    ok == 0 || on != 0
}

/// Le processus tourne-t-il avec les droits admin (élevé) ?
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows_sys::Win32::System::Threading::OpenProcessToken;
    let mut tok: HANDLE = std::ptr::null_mut();
    // SAFETY: pseudo-handle du processus courant ; `tok` est un HANDLE local modifiable.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) } == 0 {
        return false;
    }
    // SAFETY: jeton tout juste ouvert, fermé à la fin de la portée.
    let tok = unsafe { OwnedHandle::from_raw_handle(tok) };
    let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut len = 0u32;
    // SAFETY: `tok` est un jeton ouvert avec TOKEN_QUERY ; `e` est un TOKEN_ELEVATION local
    // dont la taille passée est exacte.
    let ok = unsafe {
        GetTokenInformation(
            raw(&tok),
            TokenElevation,
            std::ptr::from_mut(&mut e).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    ok != 0 && e.TokenIsElevated != 0
}

/// Relance ce programme en admin (fenêtre UAC) avec `args`. false si refusé.
pub fn relaunch_admin(args: &str) -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = wide(&exe.to_string_lossy());
    let verb = wide("runas");
    let params = wide(args);
    // Retour > 32 : succès ; 1 = SW_SHOWNORMAL.
    // SAFETY: `verb`, `exe` et `params` sont terminés par un zéro et vivent pendant l'appel ;
    // fenêtre parente et dossier de travail nuls (permis).
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            exe.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            1,
        )
    };
    r as usize > 32
}

/// Ouvre un dossier avec l'action par défaut de Windows : l'Explorateur, ou le
/// gestionnaire de fichiers que l'utilisateur a choisi à sa place.
pub fn open_folder(path: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let file = wide(path);
    // SAFETY: `file` est terminé par un zéro et vit pendant l'appel ; les autres pointeurs
    // sont nuls (verbe par défaut, pas de paramètres).
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
    }
}

/// Disque à plateaux (temps de positionnement) ? None si inconnu.
pub fn is_hdd(letter: char) -> Option<bool> {
    use windows_sys::Win32::System::Ioctl::{
        DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
        STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
    };
    // Accès 0 : interroger le périphérique ne demande pas les droits admin.
    let h = open_volume(letter, 0, 0).ok()?;
    // SAFETY: STORAGE_PROPERTY_QUERY ne contient que des entiers : zéro est valide.
    let mut q: STORAGE_PROPERTY_QUERY = unsafe { std::mem::zeroed() };
    q.PropertyId = StorageDeviceSeekPenaltyProperty;
    q.QueryType = PropertyStandardQuery;
    // SAFETY: DEVICE_SEEK_PENALTY_DESCRIPTOR ne contient que des entiers et un booléen C
    // (u8) : zéro est valide.
    let mut d: DEVICE_SEEK_PENALTY_DESCRIPTOR = unsafe { std::mem::zeroed() };
    ioctl(&h, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q), &mut d).then_some(d.IncursSeekPenalty)
}

/// Gain mesuré en lisant la MFT plutôt qu'en parcourant les dossiers (premier scan) :
/// ~7× sur SSD (C: 46 s → 6 s), ~30× sur disque dur (E: 331 s → 11 s).
pub fn admin_speedup(letter: char) -> u32 {
    if is_hdd(letter) == Some(true) { 30 } else { 7 }
}

/// Lettre du lecteur de Windows (C le plus souvent).
pub fn system_drive() -> char {
    std::env::var("SystemDrive")
        .ok()
        .and_then(|d| crate::paths::drive_letter(&d))
        .unwrap_or('C')
}

/// Lecteurs des fichiers d'échange actifs (`ExistingPageFiles`, lisible sans admin).
pub fn active_pagefiles() -> Option<Vec<char>> {
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_MULTI_SZ, RegGetValueW,
    };
    let key = wide(r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management");
    let name = wide("ExistingPageFiles");
    let mut buf = vec![0u16; 4096];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: `key` et `name` sont terminés par un zéro ; `buf` fait `len` octets et vit
    // pendant l'appel ; le type de sortie facultatif est nul.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_MULTI_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if r != 0 {
        return None;
    }
    buf.truncate(len as usize / 2);
    // « \??\C:\pagefile.sys », séparés par des zéros.
    Some(
        buf.split(|&c| c == 0)
            .filter_map(|s| {
                let s = String::from_utf16_lossy(s);
                let s = s.trim_start_matches(r"\??\");
                crate::paths::drive_of(s)
            })
            .collect(),
    )
}

/// Essaie d'ouvrir `path` pour le supprimer, sans rien supprimer : code d'erreur Windows
/// (5 : accès refusé, 32 : ouvert ailleurs), None s'il s'ouvre.
pub fn delete_probe(path: &str) -> Option<u32> {
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
    };
    open(
        &wide(path),
        DELETE,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
    )
    .err()
}

/// Programmes qui gardent ouverts ces fichiers (nom affiché, PID), via le Restart Manager
/// de Windows, comme l'Explorateur ; sans droits admin. Vide si personne ou si inconnu.
pub fn lockers(files: &[String]) -> Vec<(String, u32)> {
    use windows_sys::Win32::System::RestartManager::{
        CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
        RmStartSession,
    };
    const ERROR_MORE_DATA: u32 = 234;
    if files.is_empty() {
        return Vec::new();
    }
    let mut session = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: `key` a la place de CCH_RM_SESSION_KEY + 1 caractères comme demandé ;
    // `session` est un u32 local modifiable.
    if unsafe { RmStartSession(&mut session, 0, key.as_mut_ptr()) } != 0 {
        return Vec::new();
    }
    let names: Vec<Vec<u16>> = files.iter().map(|f| wide(f)).collect();
    let ptrs: Vec<*const u16> = names.iter().map(|n| n.as_ptr()).collect();
    let mut out = Vec::new();
    // SAFETY: `ptrs` contient `ptrs.len()` pointeurs vers les textes de `names`, terminés par
    // un zéro et vivants pendant l'appel ; pas de processus ni de services (nuls, 0).
    let ok = unsafe {
        RmRegisterResources(
            session,
            ptrs.len() as u32,
            ptrs.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
        )
    } == 0;
    if ok {
        let mut list: Vec<RM_PROCESS_INFO> = Vec::new();
        for _ in 0..3 {
            let (mut needed, mut count, mut reasons) = (0u32, list.len() as u32, 0u32);
            // SAFETY: `list` a de la place pour `count` (= list.len()) RM_PROCESS_INFO ; avec
            // une liste vide, le pointeur n'est pas lu et Windows répond ERROR_MORE_DATA.
            let r = unsafe {
                RmGetList(
                    session,
                    &mut needed,
                    &mut count,
                    list.as_mut_ptr(),
                    &mut reasons,
                )
            };
            if r == ERROR_MORE_DATA {
                list = vec![RM_PROCESS_INFO::default(); needed as usize];
                continue;
            }
            if r == 0 {
                list.truncate(count as usize);
                for p in &list {
                    let n = p
                        .strAppName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(p.strAppName.len());
                    out.push((
                        String::from_utf16_lossy(&p.strAppName[..n]),
                        p.Process.dwProcessId,
                    ));
                }
            }
            break;
        }
    }
    // SAFETY: `session` a été ouverte par RmStartSession ci-dessus et n'est fermée qu'ici.
    unsafe {
        RmEndSession(session);
    }
    out
}

/// Lettre qui veut dire « oui » aux questions de takeown, selon la langue de Windows.
pub fn yes_letter() -> char {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    // Langue principale : les 10 bits de poids faible.
    // SAFETY: aucune précondition.
    match unsafe { GetUserDefaultUILanguage() } & 0x3ff {
        0x0c => 'O',               // français
        0x07 | 0x13 => 'J',        // allemand, néerlandais
        0x0a | 0x10 | 0x16 => 'S', // espagnol, italien, portugais
        _ => 'Y',
    }
}
