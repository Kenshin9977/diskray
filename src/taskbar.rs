//! Progression du scan sur l'icône de la barre des tâches (ITaskbarList3).
//!
//! windows-sys ne décrit pas les interfaces COM : la table de méthodes est déclarée ici.

use std::ffi::c_void;
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GW_OWNER, GetWindow, GetWindowTextLengthW, IsWindowVisible,
};
use windows_sys::core::{BOOL, GUID, HRESULT};

const CLSID_TASKBAR_LIST: GUID = GUID::from_u128(0x56fdf344_fd6d_11d0_958a_006097c9a090);
const IID_ITASKBAR_LIST3: GUID = GUID::from_u128(0xea1afb91_9e28_4b86_90e9_9e9f8a5eefaf);

const TBPF_NOPROGRESS: u32 = 0;
const TBPF_INDETERMINATE: u32 = 1;
const TBPF_NORMAL: u32 = 2;

#[repr(C)]
struct Vtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    hr_init: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    add_tab: usize,
    delete_tab: usize,
    activate_tab: usize,
    set_active_alt: usize,
    mark_fullscreen_window: usize,
    set_progress_value: unsafe extern "system" fn(*mut c_void, HWND, u64, u64) -> HRESULT,
    set_progress_state: unsafe extern "system" fn(*mut c_void, HWND, u32) -> HRESULT,
}

/// Ce que montre l'icône.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    None,
    /// Avancement inconnu (barre qui défile).
    Busy,
    /// Fraction faite, de 0 à 1.
    Part(f32),
}

pub struct Taskbar {
    obj: *mut c_void,
    hwnd: HWND,
    shown: State,
}

unsafe extern "system" fn first_window(h: HWND, out: LPARAM) -> BOOL {
    // SAFETY: appelée par EnumThreadWindows avec une fenêtre du fil ; `out` est l'adresse du
    // `HWND` local de `Taskbar::new`, vivant pendant toute l'énumération.
    unsafe {
        // winit crée aussi des fenêtres auxiliaires visibles, sans titre.
        if IsWindowVisible(h) != 0
            && GetWindow(h, GW_OWNER).is_null()
            && GetWindowTextLengthW(h) > 0
        {
            *(out as *mut HWND) = h;
            return 0;
        }
    }
    1
}

impl Taskbar {
    /// À appeler depuis le fil de la fenêtre (celui de l'interface), une fois qu'elle est visible.
    pub fn new() -> Option<Taskbar> {
        let mut hwnd: HWND = std::ptr::null_mut();
        // SAFETY: `first_window` respecte la signature d'un WNDENUMPROC ; `hwnd` vit jusqu'au
        // retour d'EnumThreadWindows, qui est synchrone.
        unsafe {
            EnumThreadWindows(
                GetCurrentThreadId(),
                Some(first_window),
                &mut hwnd as *mut HWND as LPARAM,
            );
        }
        if hwnd.is_null() {
            return None;
        }
        let mut obj: *mut c_void = std::ptr::null_mut();
        // Sans effet si la fenêtre a déjà initialisé COM sur ce fil (glisser-déposer).
        // SAFETY: réservé nul comme l'exige l'API ; un échec (mode déjà choisi) est sans danger.
        unsafe {
            CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        }
        // SAFETY: CLSID et IID sont des constantes statiques ; `obj` est une variable locale où
        // COM écrit un ITaskbarList3 dont on prend la référence.
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_TASKBAR_LIST,
                std::ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ITASKBAR_LIST3,
                &mut obj,
            )
        };
        if hr < 0 || obj.is_null() {
            return None;
        }
        let t = Taskbar {
            obj,
            hwnd,
            shown: State::None,
        };
        // SAFETY: `obj` est un ITaskbarList3 valide, et HrInit est la 4e méthode de sa table.
        if unsafe { (t.vtbl().hr_init)(obj) } < 0 {
            return None;
        }
        Some(t)
    }

    fn vtbl(&self) -> &Vtbl {
        // SAFETY: `obj` est un objet COM vivant (référence tenue jusqu'à `drop`) dont le premier
        // champ pointe sa table de méthodes, déclarée dans l'ordre d'ITaskbarList3 par `Vtbl`.
        unsafe { &**(self.obj as *const *const Vtbl) }
    }

    pub fn set(&mut self, s: State) {
        if s == self.shown {
            return;
        }
        let v = self.vtbl();
        // SAFETY: méthodes d'un ITaskbarList3 vivant, appelées depuis le fil qui l'a créé
        // (`Taskbar` n'est ni Send ni Sync) ; un `hwnd` périmé ne fait qu'échouer l'appel.
        unsafe {
            match s {
                State::None => (v.set_progress_state)(self.obj, self.hwnd, TBPF_NOPROGRESS),
                State::Busy => (v.set_progress_state)(self.obj, self.hwnd, TBPF_INDETERMINATE),
                State::Part(f) => {
                    if !matches!(self.shown, State::Part(_)) {
                        (v.set_progress_state)(self.obj, self.hwnd, TBPF_NORMAL);
                    }
                    (v.set_progress_value)(
                        self.obj,
                        self.hwnd,
                        (f.clamp(0.0, 1.0) * 1000.0) as u64,
                        1000,
                    )
                }
            };
        }
        self.shown = s;
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        // SAFETY: rend la seule référence obtenue par CoCreateInstance ; `obj` n'est plus utilisé.
        unsafe {
            (self.vtbl().release)(self.obj);
        }
    }
}
