//! Banc d'essai du parcours sans MFT, à froid (à lancer en admin pour la purge).
//!
//!   walkbench <dossier|lecteur> <étiquette>
//!
//! Vide le cache de fichiers de Windows, puis parcourt la cible et ajoute une ligne sur la
//! sortie. DISKRAY_THREADS impose le nombre de threads ; WALKBENCH_WARM=1 garde le cache.

use diskray::scan::{self, Progress};
use std::time::Instant;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSetSystemInformation(class: i32, info: *mut core::ffi::c_void, len: u32) -> i32;
}

fn enable(privilege: &str) {
    let name: Vec<u16> = privilege.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `name` est terminé par un zéro et vit jusqu'à la fin ; `tok` et `luid` sont des
    // locales (LUID tout à zéro est valide) ; `tp` vit pendant AdjustTokenPrivileges ; `tok` est fermé une fois.
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut tok,
        );
        let mut luid: LUID = std::mem::zeroed();
        LookupPrivilegeValueW(std::ptr::null(), name.as_ptr(), &mut luid);
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        AdjustTokenPrivileges(tok, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut());
        CloseHandle(tok);
    }
}

/// SystemMemoryListInformation (80) : 2 = vider les working sets, 3 = écrire la liste
/// modifiée, 4 = purger la liste d'attente (le cache disque part avec).
fn purge() {
    enable("SeProfileSingleProcessPrivilege");
    enable("SeIncreaseQuotaPrivilege");
    for cmd in [2i32, 3, 4] {
        let mut c = cmd;
        // SAFETY: `c` est un i32 local de 4 octets, la taille annoncée, vivant pendant l'appel.
        let st = unsafe { NtSetSystemInformation(80, std::ptr::from_mut(&mut c).cast(), 4) };
        assert!(st >= 0, "purge {cmd} : statut {st:#x} (lancer en admin)");
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let target = args.next().expect("walkbench <cible> <étiquette>");
    let label = args.next().unwrap_or_default();
    // SAFETY: appelé au début de main, avant tout autre thread.
    unsafe { std::env::set_var("DISKRAY_NO_MFT", "1") };
    if std::env::var_os("WALKBENCH_WARM").is_none() {
        purge();
    }
    std::thread::sleep(std::time::Duration::from_secs(2));
    let prog = Progress::default();
    let t = Instant::now();
    let root = std::path::Path::new(&target);
    let tree = scan::scan_with_method(root, &prog).expect("scan");
    println!(
        "{label:<14} threads={:<2} secs={:>7.2} dirs={} files={} denied={} logical={} alloc={}",
        scan::threads(root),
        t.elapsed().as_secs_f64(),
        tree.dirs,
        tree.files(0),
        tree.denied.len(),
        tree.logical(0),
        tree.alloc_size(0)
    );
}
