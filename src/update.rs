//! Mise à jour : dernière release de GitHub, exes téléchargés puis vérifiés (SHA-256 de
//! la release et signature Authenticode du même éditeur que l'exe en cours), puis mis en
//! place par renommage. Un exe qui tourne peut être renommé sous Windows : diskray et les
//! serveurs MCP ouverts continuent sur l'ancien fichier jusqu'à leur redémarrage, et les
//! `*.old` sont effacés au lancement suivant.

use crate::i18n::{tr, trf};
use crate::sys::wide;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub const REPO: &str = "Kenshin9977/diskray";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Exes mis à jour quand ils sont présents à côté de l'exe en cours.
const EXES: [&str; 2] = ["diskray.exe", "diskray-cli.exe"];

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub page: String,
    /// (nom, adresse de téléchargement)
    assets: Vec<(String, String)>,
}

/// Avancement d'un téléchargement : octets reçus, octets attendus (0 : inconnu).
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
}

// ---------------------------------------------------------------- réglage

fn setting_file() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("diskray")
            .join("mises-a-jour.txt"),
    )
}

/// Vérification au démarrage : oui sauf si l'utilisateur l'a coupée.
pub fn check_at_startup() -> bool {
    if std::env::var_os("DISKRAY_NO_UPDATE").is_some_and(|v| v != "0") {
        return false;
    }
    setting_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .is_none_or(|s| s.trim() != "0")
}

pub fn set_check_at_startup(on: bool) {
    if let Some(f) = setting_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, if on { "1" } else { "0" });
    }
}

// ---------------------------------------------------------------- versions

fn parse_version(s: &str) -> Option<[u64; 3]> {
    let mut it = s.trim().trim_start_matches('v').split('.');
    let mut v = [0; 3];
    for x in &mut v {
        *x = it.next()?.split(['-', '+']).next()?.parse().ok()?;
    }
    Some(v)
}

/// `a` est plus récente que `b`.
pub fn newer(a: &str, b: &str) -> bool {
    matches!((parse_version(a), parse_version(b)), (Some(x), Some(y)) if x > y)
}

/// La dernière release, si elle est plus récente que cette version.
pub fn check() -> Result<Option<Release>, String> {
    let (status, body) = http_request(
        &format!("https://api.github.com/repos/{REPO}/releases/latest"),
        "application/vnd.github+json",
        None,
    )?;
    // Aucune release publiée.
    if status == 404 {
        return Ok(None);
    }
    if status != 200 {
        return Err(trf("Réponse {} de {}", &[&status, &"api.github.com"]));
    }
    let v: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| format!("GitHub : {e}"))?;
    let tag = v["tag_name"].as_str().unwrap_or_default();
    if !newer(tag, VERSION) {
        return Ok(None);
    }
    let assets = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some((
                        x["name"].as_str()?.to_string(),
                        x["browser_download_url"].as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        page: v["html_url"].as_str().unwrap_or_default().to_string(),
        assets,
    }))
}

// ---------------------------------------------------------------- installation

/// Dossier de l'exe en cours.
fn exe_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(exe.parent().ok_or("?")?.to_path_buf())
}

/// Télécharge, vérifie et met en place les exes de `rel`. Renvoie la liste remplacée.
pub fn install(rel: &Release, prog: &Arc<Progress>) -> Result<Vec<String>, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let publisher = signer(&me).ok_or_else(|| {
        tr("Cette copie de diskray n'est pas signée : télécharge la nouvelle version sur GitHub")
            .to_string()
    })?;
    let dir = exe_dir()?;
    let names: Vec<&str> = EXES.into_iter().filter(|n| dir.join(n).is_file()).collect();
    let url = |name: &str| {
        rel.assets
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, u)| u.clone())
            .ok_or_else(|| trf("Fichier absent de la release : {}", &[&name]))
    };
    let sums = String::from_utf8_lossy(&http_get(
        &url("SHA256SUMS.txt")?,
        "application/octet-stream",
        None,
    )?)
    .into_owned();

    // Tout est téléchargé et vérifié avant de toucher à quoi que ce soit.
    let mut staged = Vec::new();
    for name in &names {
        let data = http_get(&url(name)?, "application/octet-stream", Some(prog))?;
        let want = sums
            .lines()
            .filter_map(|l| l.split_once(char::is_whitespace))
            .find(|(_, f)| f.trim().trim_start_matches('*') == *name)
            .map(|(h, _)| h.to_ascii_lowercase())
            .ok_or_else(|| trf("Pas d'empreinte pour {} dans la release", &[name]))?;
        if sha256_hex(&data)? != want {
            return Err(trf(
                "Empreinte incorrecte pour {} : téléchargement corrompu",
                &[name],
            ));
        }
        let new = dir.join(format!("{name}.new"));
        std::fs::write(&new, &data)
            .map_err(|e| trf("Écriture impossible dans {} : {}", &[&dir.display(), &e]))?;
        match signer(&new) {
            Some(s) if s == publisher => staged.push((*name, new)),
            other => {
                let _ = std::fs::remove_file(&new);
                return Err(match other {
                    None => trf("{} n'est pas signé correctement", &[name]),
                    Some(s) => trf(
                        "{} est signé par « {} », pas par « {} »",
                        &[name, &s, &publisher],
                    ),
                });
            }
        }
    }

    // Mise en place : l'ancien exe est renommé (possible même s'il tourne).
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (name, new) in &staged {
        let cur = dir.join(name);
        let old = dir.join(format!("{name}.{stamp}.old"));
        let r = std::fs::rename(&cur, &old).and_then(|_| {
            std::fs::rename(new, &cur).inspect_err(|_| {
                let _ = std::fs::rename(&old, &cur);
            })
        });
        if let Err(e) = r {
            // On remet ce qui a déjà été remplacé.
            for (cur, old) in done.iter().rev() {
                let _ = std::fs::remove_file(cur);
                let _ = std::fs::rename(old, cur);
            }
            for (_, n) in &staged {
                let _ = std::fs::remove_file(n);
            }
            return Err(trf("Remplacement de {} impossible : {}", &[name, &e]));
        }
        done.push((cur, old));
    }
    set_installed_version(&dir, &rel.version);
    Ok(names.iter().map(|s| s.to_string()).collect())
}

/// Efface les exes remplacés par une mise à jour précédente (ceux encore ouverts restent).
pub fn cleanup() {
    let Ok(dir) = exe_dir() else { return };
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let ours = EXES.iter().any(|x| n.starts_with(&format!("{x}.")));
        if ours && (n.ends_with(".old") || n.ends_with(".new")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Relance l'exe (désormais à jour) avec `args`.
pub fn relaunch(args: &[String]) -> bool {
    std::env::current_exe()
        .and_then(|exe| std::process::Command::new(exe).args(args).spawn())
        .is_ok()
}

/// Copie installée par l'installeur : la version affichée par Windows suit la mise à jour.
fn set_installed_version(dir: &Path, version: &str) {
    use windows_sys::Win32::System::Registry::*;
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\diskray_is1");
    let mut h: HKEY = std::ptr::null_mut();
    // SAFETY: `key` est terminé par un zéro et vit pendant l'appel ; `h` est une locale qui reçoit la clé.
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut h,
        )
    } != 0
    {
        return;
    }
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let name = wide("InstallLocation");
    // SAFETY: `h` est ouverte ; `name` est terminé par un zéro ; `buf` fait `len` octets inscriptibles.
    let ok = unsafe {
        RegQueryValueExW(
            h,
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    } == 0;
    // En cas d'échec (valeur trop longue), `len` peut dépasser le tampon.
    let loc = String::from_utf16_lossy(&buf[..(len as usize / 2).min(buf.len())]);
    let same = |a: &str, b: &str| {
        a.trim_end_matches(['\0', '\\'])
            .eq_ignore_ascii_case(b.trim_end_matches(['\0', '\\']))
    };
    if ok && same(&loc, &dir.to_string_lossy()) {
        let v = wide(version);
        let n = wide("DisplayVersion");
        // SAFETY: `h` est ouverte en écriture ; `n` et `v` sont terminés par un zéro, `v` fait
        // `v.len() * 2` octets (zéro final compris, comme l'exige REG_SZ).
        unsafe {
            RegSetValueExW(
                h,
                n.as_ptr(),
                0,
                REG_SZ,
                v.as_ptr().cast(),
                (v.len() * 2) as u32,
            );
        }
    }
    // SAFETY: `h` a été ouverte par RegOpenKeyExW et n'est plus utilisée ensuite.
    unsafe { RegCloseKey(h) };
}

// ---------------------------------------------------------------- Windows : HTTPS, SHA-256, signature

/// GET en HTTPS qui doit répondre 200.
fn http_get(url: &str, accept: &str, prog: Option<&Arc<Progress>>) -> Result<Vec<u8>, String> {
    match http_request(url, accept, prog)? {
        (200, body) => Ok(body),
        (status, _) => Err(trf("Réponse {} de {}", &[&status, &host_of(url)])),
    }
}

fn host_of(url: &str) -> &str {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    &rest[..rest.find('/').unwrap_or(rest.len())]
}

/// GET en HTTPS (WinHTTP, proxy du système, redirections suivies) : statut et corps.
fn http_request(
    url: &str,
    accept: &str,
    prog: Option<&Arc<Progress>>,
) -> Result<(u32, Vec<u8>), String> {
    use windows_sys::Win32::Networking::WinHttp::*;
    let rest = url.strip_prefix("https://").ok_or("https://")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let path = if path.is_empty() { "/" } else { path };
    let err = |what: &str| {
        // SAFETY: GetLastError n'a pas de précondition.
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        trf("Réseau ({}) : {}", &[&what, &crate::sys::error_text(code)])
    };
    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: handle WinHTTP non nul possédé par `H`, fermé une seule fois ; les `H` sont
                // libérés dans l'ordre inverse (requête, connexion, session).
                unsafe { WinHttpCloseHandle(self.0) };
            }
        }
    }
    let agent = wide(&format!("diskray/{VERSION}"));
    // SAFETY: `agent` est terminé par un zéro et vit pendant l'appel ; proxy et contournement nuls autorisés.
    let s = H(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    });
    if s.0.is_null() {
        return Err(err("WinHttpOpen"));
    }
    // SAFETY: `s.0` est une session WinHTTP non nulle.
    unsafe { WinHttpSetTimeouts(s.0, 10_000, 10_000, 30_000, 30_000) };
    let host_w = wide(host);
    // SAFETY: `s.0` est une session non nulle ; `host_w` est terminé par un zéro et vit pendant l'appel.
    let c = H(unsafe { WinHttpConnect(s.0, host_w.as_ptr(), 443, 0) });
    if c.0.is_null() {
        return Err(err("connexion"));
    }
    let verb = wide("GET");
    let path_w = wide(path);
    // SAFETY: `c.0` est une connexion non nulle ; `verb` et `path_w` sont terminés par un zéro et
    // vivent pendant l'appel ; version, référent et types acceptés nuls autorisés.
    let r = H(unsafe {
        WinHttpOpenRequest(
            c.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if r.0.is_null() {
        return Err(err("requête"));
    }
    let headers = wide(&format!("Accept: {accept}\r\n"));
    // SAFETY: `r.0` est une requête non nulle ; `headers` est terminé par un zéro (longueur u32::MAX =
    // « jusqu'au zéro ») et vit pendant l'appel ; pas de corps ; appels synchrones.
    let sent = unsafe {
        WinHttpSendRequest(r.0, headers.as_ptr(), u32::MAX, std::ptr::null(), 0, 0, 0) != 0
            && WinHttpReceiveResponse(r.0, std::ptr::null_mut()) != 0
    };
    if !sent {
        return Err(err(host));
    }
    let query_num = |flag: u32| {
        let mut v: u32 = 0;
        let mut len = 4u32;
        // SAFETY: `r.0` est une requête valide ; avec WINHTTP_QUERY_FLAG_NUMBER, Windows écrit un u32
        // dans `v`, de 4 octets comme annoncé par `len`.
        let ok = unsafe {
            WinHttpQueryHeaders(
                r.0,
                flag | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut v as *mut u32).cast(),
                &mut len,
                std::ptr::null_mut(),
            )
        } != 0;
        ok.then_some(v)
    };
    let status = query_num(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
    if status != 200 {
        return Ok((status, Vec::new()));
    }
    if let (Some(p), Some(n)) = (prog, query_num(WINHTTP_QUERY_CONTENT_LENGTH)) {
        p.total.fetch_add(n as u64, Relaxed);
    }
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut got = 0u32;
        // SAFETY: `r.0` est une requête valide ; `buf` fait `buf.len()` octets inscriptibles.
        if unsafe { WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut got) } == 0
        {
            return Err(err(tr("lecture")));
        }
        if got == 0 {
            break;
        }
        out.extend_from_slice(&buf[..got as usize]);
        if let Some(p) = prog {
            p.done.fetch_add(got as u64, Relaxed);
        }
    }
    Ok((status, out))
}

fn sha256_hex(data: &[u8]) -> Result<String, String> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut out = [0u8; 32];
    // SAFETY: pseudo-handle SHA-256 (Windows 10) sans clé ; `data` est lu sur `data.len()` octets ;
    // `out` fait 32 octets, la taille d'un SHA-256.
    let st = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            data.as_ptr(),
            data.len() as u32,
            out.as_mut_ptr(),
            32,
        )
    };
    if st != 0 {
        return Err(format!("SHA-256 : 0x{st:08x}"));
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Nom de l'éditeur d'un exe à la signature Authenticode valide, sinon None.
pub fn signer(path: &Path) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{
        CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW,
    };
    use windows_sys::Win32::Security::WinTrust::*;
    let p = wide(&path.to_string_lossy());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: p.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    // SAFETY: structure C d'entiers, de pointeurs et d'une union : tout à zéro est valide (pointeurs nuls).
    let mut data: WINTRUST_DATA = unsafe { std::mem::zeroed() };
    data.cbStruct = size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.Anonymous.pFile = &mut file;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` est rempli pour un fichier ; `file` et `p` (chemin terminé par un zéro) vivent
    // jusqu'à la fin de la fonction, après l'appel de fermeture.
    let ok = unsafe {
        WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    } == 0;
    let mut name = None;
    if ok {
        // SAFETY: `data.hWVTStateData` est l'état laissé par la vérification réussie, valide jusqu'à
        // WTD_STATEACTION_CLOSE ; les pointeurs rendus sont testés avant usage ; `pasCertChain` a
        // `csCertChain` > 0 éléments ; `buf` fait 256 u16 inscriptibles.
        unsafe {
            let prov = WTHelperProvDataFromStateData(data.hWVTStateData);
            let sgnr = if prov.is_null() {
                std::ptr::null_mut()
            } else {
                WTHelperGetProvSignerFromChain(prov, 0, 0, 0)
            };
            if !sgnr.is_null() && (*sgnr).csCertChain > 0 {
                let cert = (*(*sgnr).pasCertChain).pCert;
                let mut buf = [0u16; 256];
                let n = CertGetNameStringW(
                    cert,
                    CERT_NAME_SIMPLE_DISPLAY_TYPE,
                    0,
                    std::ptr::null(),
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                );
                if n > 1 {
                    name = Some(String::from_utf16_lossy(&buf[..n as usize - 1]));
                }
            }
        }
    }
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: libère l'état de la vérification précédente ; `data`, `file` et `p` sont toujours en vie.
    unsafe {
        WinVerifyTrust(
            std::ptr::null_mut(),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("v0.1.1", "0.1.0"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
        assert!(!newer("pas-une-version", "0.1.0"));
        assert!(!newer("1.0.0", "1.0.0-beta"));
    }

    #[test]
    fn sha256() {
        assert_eq!(
            sha256_hex(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn unsigned_test_exe_has_no_signer() {
        assert_eq!(signer(&std::env::current_exe().unwrap()), None);
    }
}
