//! Icono en la bandeja de Windows, instancia única y avisos del sistema.
//!
//! La ventana oculta que recibe los mensajes vive en su propio hilo y existe
//! siempre, aunque el icono no se muestre: es también la que oye a una segunda
//! copia de la app que pide traer esta al frente.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use async_channel::{Receiver, Sender};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const DE_BANDEJA: u32 = WM_APP + 1;
const MENU_MOSTRAR: usize = 1;
const MENU_SALIR: usize = 2;
const ICONO: &[u8] = include_bytes!("../assets/claude-deck.ico");

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DeBandeja {
    Mostrar,
    Salir,
}

static SALIDA: OnceLock<Sender<DeBandeja>> = OnceLock::new();
static VENTANA: AtomicIsize = AtomicIsize::new(0);
static ACTIVA: AtomicBool = AtomicBool::new(false);
static TEXTO: Mutex<String> = Mutex::new(String::new());
/// Mensaje con el que otra copia pide traer esta al frente.
static TRAER: AtomicU32 = AtomicU32::new(0);
/// El Explorador se reinició y perdió los iconos.
static BARRA_NUEVA: AtomicU32 = AtomicU32::new(0);

/// `None` si ya hay otra copia con los mismos datos; se le pide que se muestre.
pub fn iniciar(datos: &Path) -> Option<Receiver<DeBandeja>> {
    let clave = clave(datos);
    let mensaje = ancho(&format!("ClaudeDeckRS-traer-{clave:x}"));
    let cerrojo = ancho(&format!("Local\\ClaudeDeckRS-{clave:x}"));
    // SAFETY: cadenas terminadas en cero que viven durante cada llamada. El
    // cerrojo no se cierra: dura lo que dura el proceso.
    unsafe {
        let traer = RegisterWindowMessageW(mensaje.as_ptr());
        CreateMutexW(std::ptr::null(), 0, cerrojo.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            AllowSetForegroundWindow(ASFW_ANY);
            PostMessageW(HWND_BROADCAST, traer, 0, 0);
            return None;
        }
        TRAER.store(traer, Relaxed);
        BARRA_NUEVA.store(
            RegisterWindowMessageW(ancho("TaskbarCreated").as_ptr()),
            Relaxed,
        );
    }
    let (tx, rx) = async_channel::unbounded();
    SALIDA.set(tx).ok();
    std::thread::Builder::new()
        .name("bandeja".into())
        .spawn(bucle)
        .ok();
    Some(rx)
}

fn bucle() {
    let clase = ancho("ClaudeDeckRSBandeja");
    // SAFETY: bucle de mensajes corriente; la ventana es de este hilo.
    unsafe {
        let modulo = GetModuleHandleW(std::ptr::null());
        let c = WNDCLASSW {
            lpfnWndProc: Some(atender),
            hInstance: modulo,
            lpszClassName: clase.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&c);
        let v = CreateWindowExW(
            0,
            clase.as_ptr(),
            clase.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            modulo,
            std::ptr::null(),
        );
        VENTANA.store(v as isize, Relaxed);
        if ACTIVA.load(Relaxed) {
            notificar(NIM_ADD, None);
        }
        let mut m = std::mem::zeroed::<MSG>();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&m);
        }
    }
}

unsafe extern "system" fn atender(v: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let decir = |d| {
        if let Some(s) = SALIDA.get() {
            s.try_send(d).ok();
        }
    };
    match m {
        DE_BANDEJA => match l as u32 {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => decir(DeBandeja::Mostrar),
            WM_RBUTTONUP => match unsafe { menu(v) } {
                MENU_MOSTRAR => decir(DeBandeja::Mostrar),
                MENU_SALIR => decir(DeBandeja::Salir),
                _ => {}
            },
            _ => {}
        },
        _ if m != 0 && m == TRAER.load(Relaxed) => decir(DeBandeja::Mostrar),
        _ if m != 0 && m == BARRA_NUEVA.load(Relaxed) => {
            if ACTIVA.load(Relaxed) {
                notificar(NIM_ADD, None);
            }
        }
        // SAFETY: se reenvían los mismos argumentos recibidos.
        _ => return unsafe { DefWindowProcW(v, m, w, l) },
    }
    0
}

unsafe fn menu(v: HWND) -> usize {
    let estado = ancho(
        &TEXTO
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    let (mostrar, salir) = (ancho("Mostrar Claude Deck"), ancho("Salir"));
    unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, estado.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, MENU_MOSTRAR, mostrar.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_SALIR, salir.as_ptr());
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        // Sin esto el menú no se cierra al hacer clic fuera.
        SetForegroundWindow(v);
        let r = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            p.x,
            p.y,
            0,
            v,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        r as usize
    }
}

pub fn activa() -> bool {
    ACTIVA.load(Relaxed)
}

pub fn activar(si: bool) {
    if ACTIVA.swap(si, Relaxed) != si {
        notificar(if si { NIM_ADD } else { NIM_DELETE }, None);
    }
}

pub fn resumir(texto: String) {
    let mut t = TEXTO
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *t != texto {
        *t = texto;
        drop(t);
        if activa() {
            notificar(NIM_MODIFY, None);
        }
    }
}

/// Aviso de Windows desde el icono. Sin icono, parpadea en la barra de tareas.
pub fn avisar(titulo: &str, texto: &str, principal: isize) {
    if activa() {
        return notificar(NIM_MODIFY, Some((titulo, texto)));
    }
    let f = FLASHWINFO {
        cbSize: size_of::<FLASHWINFO>() as u32,
        hwnd: principal as HWND,
        dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
        uCount: 3,
        dwTimeout: 0,
    };
    // SAFETY: estructura completa y válida durante la llamada.
    unsafe { FlashWindowEx(&f) };
}

fn notificar(orden: u32, globo: Option<(&str, &str)>) {
    let v = VENTANA.load(Relaxed);
    if v == 0 {
        return;
    }
    // SAFETY: es una estructura de datos planos; a cero es válida.
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = v as HWND;
    d.uID = 1;
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = DE_BANDEJA;
    d.hIcon = icono(lado_de(SM_CXSMICON)) as HICON;
    copiar(
        &mut d.szTip,
        &format!(
            "Claude Deck: {}",
            TEXTO
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        ),
    );
    if let Some((titulo, texto)) = globo {
        d.uFlags |= NIF_INFO;
        d.dwInfoFlags = NIIF_USER | NIIF_NOSOUND;
        copiar(&mut d.szInfoTitle, titulo);
        copiar(&mut d.szInfo, texto);
    }
    // SAFETY: `d` está completa y los textos terminan en cero.
    unsafe { Shell_NotifyIconW(orden, &d) };
}

/// Los píxeles que pide Windows con la escala de la pantalla.
fn lado_de(medida: SYSTEM_METRICS_INDEX) -> i32 {
    // SAFETY: solo consulta un valor del sistema.
    unsafe { GetSystemMetrics(medida) }.max(16)
}

fn icono(lado: i32) -> isize {
    static HECHOS: Mutex<Vec<(i32, isize)>> = Mutex::new(Vec::new());
    let mut hechos = HECHOS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, h)) = hechos.iter().find(|(l, _)| *l == lado) {
        return *h;
    }
    let n = |i: usize| u32::from_le_bytes(ICONO[i..i + 4].try_into().unwrap());
    // Entradas de 16 bytes desde el 6, de menor a mayor: el ancho (0 es 256),
    // el tamaño y la posición de la imagen.
    let cuantas = usize::from(u16::from_le_bytes([ICONO[4], ICONO[5]]));
    let ancho = |i: usize| match ICONO[6 + 16 * i] {
        0 => 256,
        a => i32::from(a),
    };
    let i = (0..cuantas)
        .find(|i| ancho(*i) >= lado)
        .unwrap_or(cuantas - 1);
    let (largo, desde) = (n(14 + 16 * i), n(18 + 16 * i) as usize);
    // SAFETY: el tramo cae dentro del archivo incluido en el binario.
    let h = unsafe {
        CreateIconFromResourceEx(
            ICONO[desde..].as_ptr(),
            largo,
            1,
            0x0003_0000,
            lado,
            lado,
            LR_DEFAULTCOLOR,
        )
    } as isize;
    hechos.push((lado, h));
    h
}

/// GPUI no usa el icono del ejecutable en la ventana: se pone al abrirla.
pub fn vestir(principal: isize) {
    for (cual, lado) in [
        (ICON_SMALL, lado_de(SM_CXSMICON)),
        (ICON_BIG, lado_de(SM_CXICON)),
    ] {
        // SAFETY: el icono vive lo que dura el proceso.
        unsafe { SendMessageW(principal as HWND, WM_SETICON, cual as usize, icono(lado)) };
    }
}

pub fn ocultar(principal: isize) {
    // SAFETY: una ventana que ya no existe solo hace fallar la llamada.
    unsafe { ShowWindow(principal as HWND, SW_HIDE) };
}

pub fn dejar_al_fondo(principal: isize) {
    // SAFETY: solo cambia el estilo y la capa de una ventana propia.
    unsafe {
        // Ni un clic ni que se cierre la de delante la activan.
        let estilo = GetWindowLongPtrW(principal as HWND, GWL_EXSTYLE);
        SetWindowLongPtrW(
            principal as HWND,
            GWL_EXSTYLE,
            estilo | WS_EX_NOACTIVATE as isize,
        );
        SetWindowPos(
            principal as HWND,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        )
    };
}

pub fn mostrar(principal: isize) {
    let v = principal as HWND;
    // SAFETY: como en `ocultar`.
    unsafe {
        ShowWindow(
            v,
            if IsIconic(v) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetForegroundWindow(v);
    }
}

fn ancho(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn copiar(destino: &mut [u16], s: &str) {
    let max = destino.len() - 1;
    let mut n = 0;
    for c in s.chars() {
        let mut b = [0; 2];
        let u = c.encode_utf16(&mut b);
        if n + u.len() > max {
            break;
        }
        destino[n..n + u.len()].copy_from_slice(u);
        n += u.len();
    }
    destino[n] = 0;
}

/// Distingue la instancia por su carpeta de datos: dos carpetas son dos apps
/// que no se llaman entre sí.
fn clave(datos: &Path) -> u64 {
    std::path::absolute(datos)
        .unwrap_or_else(|_| datos.to_owned())
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn los_textos_se_recortan_sin_partir_un_caracter() {
        let mut d = [9u16; 4];
        copiar(&mut d, "ab😀c");
        assert_eq!(d, [b'a' as u16, b'b' as u16, 0, 9]);
    }

    #[test]
    fn el_icono_se_puede_crear() {
        assert_ne!(icono(16), 0);
    }

    #[test]
    fn cada_carpeta_de_datos_es_una_instancia() {
        let real = clave(Path::new(r"C:\U\AppData\Roaming\ClaudeDeckRS"));
        assert_ne!(real, clave(Path::new(r"C:\U\AppData\Local\Temp\datos")));
        assert_eq!(real, clave(Path::new("c:/u/appdata/roaming/ClaudeDeckRS/")));
    }
}
