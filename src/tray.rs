//! Icône dans la zone de notification : ouvrir NetShift, appliquer un preset en deux clics, état des cartes.
//!
//! L'icône vit dans son propre thread (fenêtre cachée + boucle de messages Win32). Les actions qui
//! touchent l'application passent par le `Bus` (thread de l'interface). La fenêtre principale est
//! affichée directement par Win32 : quand elle est cachée, eframe ne rafraîchit plus l'interface.

use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::tr;
use crate::ui::app::Bus;

#[derive(Clone, Debug, PartialEq)]
pub struct TrayPreset {
    pub id: String,
    pub name: String,
    /// Carte par défaut (guid, nom) si elle est présente.
    pub target: Option<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct TrayMenu {
    pub presets: Vec<TrayPreset>,
    /// (guid, nom, libellé « ●  nom — état »)
    pub adapters: Vec<(String, String, String)>,
}

struct Shared {
    bus: Bus,
    main: isize,
    menu: TrayMenu,
    icon: isize,
    taskbar_created: u32,
}

static SHARED: OnceLock<Mutex<Option<Shared>>> = OnceLock::new();

fn shared() -> &'static Mutex<Option<Shared>> {
    SHARED.get_or_init(|| Mutex::new(None))
}

const WM_TRAY: u32 = WM_APP + 1;
const ID_OPEN: usize = 1;
const ID_QUIT: usize = 2;
const ID_PRESET: usize = 1000;
const ICON_ID: u32 = 1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

pub struct Tray {
    hwnd: isize,
    thread: Option<JoinHandle<()>>,
}

// ------------------------------------------------------------------ fenêtre principale
pub fn window_visible(hwnd: isize) -> bool {
    if hwnd == 0 {
        return true;
    }
    unsafe { IsWindowVisible(hwnd as HWND) != 0 && IsIconic(hwnd as HWND) == 0 }
}

pub fn show_window(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let h = hwnd as HWND;
        ShowWindow(h, SW_SHOW);
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
    }
}

pub fn hide_window(hwnd: isize) {
    if hwnd != 0 {
        unsafe { ShowWindow(hwnd as HWND, SW_HIDE) };
    }
}

// ------------------------------------------------------------------------ icône
fn load_icon() -> HICON {
    static ICO: &[u8] = include_bytes!("../assets/netshift.ico");
    unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
        let off = LookupIconIdFromDirectoryEx(ICO.as_ptr(), 1, cx, cy, LR_DEFAULTCOLOR);
        if off > 0 && (off as usize) < ICO.len() {
            // retrouve la taille de l'entrée choisie dans le répertoire de l'ICO
            let count = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;
            let mut size = ICO.len() - off as usize;
            for i in 0..count {
                let e = 6 + i * 16;
                let sz = u32::from_le_bytes([ICO[e + 8], ICO[e + 9], ICO[e + 10], ICO[e + 11]]) as usize;
                let o = u32::from_le_bytes([ICO[e + 12], ICO[e + 13], ICO[e + 14], ICO[e + 15]]) as usize;
                if o == off as usize {
                    size = sz;
                }
            }
            let h = CreateIconFromResourceEx(ICO.as_ptr().add(off as usize), size as u32, 1, 0x0003_0000, cx, cy, LR_DEFAULTCOLOR);
            if !h.is_null() {
                return h;
            }
        }
        LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
    }
}

fn nid(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut n: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    n.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = hwnd;
    n.uID = ICON_ID;
    n
}

fn add_icon(hwnd: HWND, icon: isize) {
    let mut n = nid(hwnd);
    n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    n.uCallbackMessage = WM_TRAY;
    n.hIcon = icon as HICON;
    copy_wide(&mut n.szTip, "NetShift");
    unsafe { Shell_NotifyIconW(NIM_ADD, &n) };
}

// ------------------------------------------------------------------------- menu
unsafe fn append(menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
    let w = wide(text);
    AppendMenuW(menu, flags, id, w.as_ptr());
}

/// Construit le menu ; renvoie aussi la table id → (preset, carte).
unsafe fn build_menu(m: &TrayMenu) -> (HMENU, Vec<(String, String)>) {
    let mut actions: Vec<(String, String)> = Vec::new();
    let root = CreatePopupMenu();
    append(root, MF_STRING, ID_OPEN, &tr!("Ouvrir NetShift"));
    SetMenuDefaultItem(root, ID_OPEN as u32, 0);
    append(root, MF_SEPARATOR, 0, "");

    let presets = CreatePopupMenu();
    let mut any = false;
    for p in &m.presets {
        match &p.target {
            Some((guid, name)) => {
                append(presets, MF_STRING, ID_PRESET + actions.len(), &format!("{}   → {}", p.name, name));
                actions.push((p.id.clone(), guid.clone()));
                any = true;
            }
            None if !m.adapters.is_empty() => {
                let sub = CreatePopupMenu();
                for (guid, name, _) in &m.adapters {
                    append(sub, MF_STRING, ID_PRESET + actions.len(), name);
                    actions.push((p.id.clone(), guid.clone()));
                }
                append(presets, MF_POPUP, sub as usize, &p.name);
                any = true;
            }
            None => {}
        }
    }
    if !any {
        append(presets, MF_STRING | MF_GRAYED, 0, &tr!("Aucun preset"));
    }
    append(root, MF_POPUP, presets as usize, &tr!("Appliquer un preset"));

    let cards = CreatePopupMenu();
    if m.adapters.is_empty() {
        append(cards, MF_STRING | MF_GRAYED, 0, &tr!("Lecture en cours…"));
    }
    for (_, _, label) in &m.adapters {
        append(cards, MF_STRING | MF_GRAYED, 0, label);
    }
    append(root, MF_POPUP, cards as usize, &tr!("Cartes réseau"));
    append(root, MF_SEPARATOR, 0, "");
    append(root, MF_STRING, ID_QUIT, &tr!("Quitter"));
    (root, actions)
}

fn with_shared<R>(f: impl FnOnce(&mut Shared) -> R) -> Option<R> {
    shared().lock().ok().and_then(|mut g| g.as_mut().map(f))
}

fn open_main() {
    if let Some((bus, main)) = with_shared(|s| (s.bus.clone(), s.main)) {
        show_window(main);
        bus.ui(|_| {});
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let Some(menu) = with_shared(|s| s.menu.clone()) else { return };
    let (h, actions) = build_menu(&menu);
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(h, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null()) as usize;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(h);
    match cmd {
        0 => {}
        ID_OPEN => open_main(),
        ID_QUIT => {
            let Some((bus, main)) = with_shared(|s| (s.bus.clone(), s.main)) else { return };
            if IsWindowVisible(main as HWND) != 0 {
                show_window(main);
                bus.ui(|a| a.quit_app());
            } else {
                // fenêtre cachée : eframe ne traite plus les messages de l'interface
                let n = nid(hwnd);
                Shell_NotifyIconW(NIM_DELETE, &n);
                crate::exec::close_ps();
                std::process::exit(0);
            }
        }
        c if c >= ID_PRESET => {
            if let Some((pid, guid)) = actions.get(c - ID_PRESET).cloned() {
                // une confirmation peut être demandée : la fenêtre doit être visible
                open_main();
                if let Some(bus) = with_shared(|s| s.bus.clone()) {
                    bus.ui(move |a| a.tray_apply(pid, guid));
                }
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match lp as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => open_main(),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let n = nid(hwnd);
            Shell_NotifyIconW(NIM_DELETE, &n);
            PostQuitMessage(0);
            0
        }
        _ => {
            // Explorateur redémarré : l'icône doit être recréée
            if let Some((tc, icon)) = with_shared(|s| (s.taskbar_created, s.icon)) {
                if tc != 0 && msg == tc {
                    add_icon(hwnd, icon);
                    return 0;
                }
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}

impl Tray {
    /// Crée l'icône ; `None` si la zone de notification est indisponible.
    pub fn start(bus: Bus, main_hwnd: isize) -> Option<Tray> {
        let (tx, rx) = mpsc::channel::<isize>();
        let thread = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || unsafe {
                let hinst = GetModuleHandleW(std::ptr::null());
                let class = wide("NetShiftTrayWindow");
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wndproc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinst,
                    hIcon: std::ptr::null_mut(),
                    hCursor: std::ptr::null_mut(),
                    hbrBackground: std::ptr::null_mut(),
                    lpszMenuName: std::ptr::null(),
                    lpszClassName: class.as_ptr(),
                };
                RegisterClassW(&wc);
                let title = wide("NetShift tray");
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    let _ = tx.send(0);
                    return;
                }
                let icon = load_icon() as isize;
                let tc = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
                if let Ok(mut g) = shared().lock() {
                    *g = Some(Shared { bus, main: main_hwnd, menu: TrayMenu::default(), icon, taskbar_created: tc });
                }
                add_icon(hwnd, icon);
                let _ = tx.send(hwnd as isize);
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if let Ok(mut g) = shared().lock() {
                    *g = None;
                }
            })
            .ok()?;
        match rx.recv() {
            Ok(h) if h != 0 => Some(Tray { hwnd: h, thread: Some(thread) }),
            _ => None,
        }
    }

    pub fn set_menu(&self, menu: TrayMenu) {
        with_shared(|s| s.menu = menu);
    }

    /// Notification (bulle / toast Windows).
    pub fn notify(&self, message: &str, title: &str) {
        let mut n = nid(self.hwnd as HWND);
        n.uFlags = NIF_INFO;
        copy_wide(&mut n.szInfo, message);
        copy_wide(&mut n.szInfoTitle, title);
        n.dwInfoFlags = NIIF_INFO;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &n) };
    }

    pub fn stop(mut self) {
        unsafe { PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
