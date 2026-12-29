//! Registro en disco y rastro de los cierres inesperados.
//!
//! `logs\deck-AAAA-MM-DD.log` lleva lo que pasa; `logs\fallo-*.txt`, cada panic
//! o excepción nativa. Nunca se registra el texto de los mensajes: una línea
//! dice qué pasó, no qué se dijo.

use std::backtrace::Backtrace;
use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, OnceLock, TryLockError};
use std::thread::ThreadId;
use std::time::{Duration, SystemTime};

use futures_lite::FutureExt as _;
use gpui::{BackgroundExecutor, Task};
use log::{Level, LevelFilter, Log, Metadata, Record};
use regex::Regex;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const DIAS: u64 = 7;
const LARGO_MAX: u64 = 5 * 1024 * 1024;
const FALLOS_MAX: usize = 20;
const LINEA_MAX: usize = 600;
const LINEAS_DE_INFORME: usize = 40;
/// Existe mientras la app está abierta.
const MARCA: &str = "en-marcha.txt";
/// El último `fallo-*.txt` del que ya se avisó.
const VISTO: &str = "visto.txt";

static DIR: OnceLock<PathBuf> = OnceLock::new();
static HILO_UI: OnceLock<ThreadId> = OnceLock::new();
static DE_FONDO: AtomicUsize = AtomicUsize::new(0);
static ESCRITOS: AtomicUsize = AtomicUsize::new(0);
static CERRADO: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------- escritor

struct Registro {
    dir: PathBuf,
    tope: u64,
    salida: Mutex<Salida>,
}

#[derive(Default)]
struct Salida {
    dia: String,
    archivo: Option<File>,
    largo: u64,
}

impl Registro {
    fn nuevo(dir: PathBuf, tope: u64) -> Self {
        Registro {
            dir,
            tope,
            salida: Mutex::default(),
        }
    }

    fn escribir(&self, nivel: Level, texto: &str) {
        // El hook de panics también escribe: si el panic fue aquí dentro,
        // esperar el candado sería para siempre.
        let mut intentos = 0;
        let mut s = loop {
            match self.salida.try_lock() {
                Ok(s) => break s,
                Err(TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(TryLockError::WouldBlock) if intentos < 100 => {
                    intentos += 1;
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TryLockError::WouldBlock) => return,
            }
        };
        let (dia, hora) = ahora();
        let linea = format!("{dia} {hora} {nivel:<5} {}\n", limpio(texto));
        let _ = s.poner(&self.dir, self.tope, &dia, linea.as_bytes());
    }
}

impl Salida {
    fn poner(&mut self, dir: &Path, tope: u64, dia: &str, linea: &[u8]) -> io::Result<()> {
        let ruta = dir.join(format!("deck-{dia}.log"));
        if self.dia != dia {
            podar(dir, SystemTime::now());
            self.dia = dia.to_owned();
            self.archivo = None;
        }
        if self.archivo.is_some() && self.largo + linea.len() as u64 > tope {
            self.archivo = None;
            fs::rename(&ruta, dir.join(format!("deck-{dia}.1.log")))?;
        }
        if self.archivo.is_none() {
            let f = OpenOptions::new().create(true).append(true).open(&ruta)?;
            self.largo = f.metadata()?.len();
            self.archivo = Some(f);
        }
        if let Some(f) = &mut self.archivo {
            f.write_all(linea)?;
            self.largo += linea.len() as u64;
        }
        Ok(())
    }
}

impl Log for Registro {
    fn enabled(&self, m: &Metadata) -> bool {
        let propio = m.target().starts_with("deck_app") || m.target().starts_with("deck_core");
        m.level() <= if propio { Level::Info } else { Level::Warn }
    }

    fn log(&self, r: &Record) {
        if self.enabled(r.metadata()) {
            let texto = match r.target().strip_prefix("deck_") {
                Some(_) => r.args().to_string(),
                None => format!("[{}] {}", r.target(), r.args()),
            };
            self.escribir(r.level(), &texto);
        }
    }

    fn flush(&self) {}
}

/// Día y hora locales.
fn ahora() -> (String, String) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(s: *mut [u16; 8]);
    }
    let mut t = [0u16; 8];
    // SAFETY: SYSTEMTIME son ocho u16.
    unsafe { GetLocalTime(&mut t) };
    (
        format!("{:04}-{:02}-{:02}", t[0], t[1], t[3]),
        format!("{:02}:{:02}:{:02}.{:03}", t[4], t[5], t[6], t[7]),
    )
}

/// Una línea, corta y sin credenciales ni contenido.
pub fn limpio(s: &str) -> String {
    static SECRETO: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(
            r#"(?i)\b(?:sk-[\w-]{8,}|gh[a-z]_\w{10,}|github_pat_\w+|xox[a-z]-[\w-]+|eyJ[\w.-]{10,}|bearer\s+\S+|basic\s+[\w+/=]{8,}|[\w-]*(?:token|secret|password|contraseña|api[_-]?key)["']?\s*[=:]\s*\S+)"#,
        )
        .ok()
    });
    // El panic de un corte dentro de un carácter cita el texto entero.
    let mut s = match (s.find(" of `"), s.rfind('`')) {
        (Some(a), Some(b)) if s.contains("byte") && b > a + 5 => {
            format!("{} of `…`{}", &s[..a], &s[b + 1..])
        }
        _ => s.to_owned(),
    };
    if let Some(r) = &*SECRETO {
        s = r.replace_all(&s, "«oculto»").into_owned();
    }
    let s = s.replace(['\n', '\r'], " ⏎ ");
    match s.char_indices().nth(LINEA_MAX) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s,
    }
}

fn podar(dir: &Path, hoy: SystemTime) {
    let viejo = |e: &fs::DirEntry| {
        e.metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| hoy.duration_since(m).ok())
            .is_some_and(|d| d > Duration::from_secs(DIAS * 24 * 3600))
    };
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name();
        let n = n.to_string_lossy();
        if n.starts_with("deck-") && n.ends_with(".log") && viejo(&e) {
            let _ = fs::remove_file(e.path());
        }
    }
    let f = fallos(dir);
    for n in &f[..f.len().saturating_sub(FALLOS_MAX)] {
        let _ = fs::remove_file(dir.join(n));
    }
}

/// Del más antiguo al más nuevo.
fn fallos(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = nombres(dir)
        .filter(|n| n.starts_with("fallo-") && n.ends_with(".txt"))
        .collect();
    v.sort();
    v
}

fn nombres(dir: &Path) -> impl Iterator<Item = String> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
}

// ---------------------------------------------------------------- arranque

/// Desde aquí se registra todo, también los panics.
pub fn iniciar(datos: &Path) {
    let dir = datos.join("logs");
    if fs::create_dir_all(&dir).is_err() || DIR.set(dir.clone()).is_err() {
        return;
    }
    HILO_UI.set(std::thread::current().id()).ok();
    if log::set_boxed_logger(Box::new(Registro::nuevo(dir, LARGO_MAX))).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    std::panic::set_hook(Box::new(al_fallar));
    nativo::vigilar();
}

/// Cómo acabó la vez anterior, si no acabó bien.
#[derive(Debug)]
pub struct Informe {
    pub aviso: &'static str,
    pub detalle: PathBuf,
    pub texto: String,
}

/// Solo la copia que se queda abierta: otra no debe tocar la marca.
pub fn empezar() -> Option<Informe> {
    let dir = DIR.get()?;
    let informe = revisar(dir);
    let _ = fs::write(
        dir.join(MARCA),
        format!(
            "Claude Deck {VERSION}, proceso {}, desde {} {}",
            std::process::id(),
            ahora().0,
            ahora().1
        ),
    );
    informe
}

fn revisar(dir: &Path) -> Option<Informe> {
    let marca = fs::read_to_string(dir.join(MARCA)).ok();
    let visto = fs::read_to_string(dir.join(VISTO)).unwrap_or_default();
    let nuevo = fallos(dir).pop().filter(|n| *n > visto);
    if let Some(n) = &nuevo {
        let _ = fs::write(dir.join(VISTO), n);
    }
    let registro = nombres(dir)
        .filter(|n| n.starts_with("deck-") && n.ends_with(".log") && !n.ends_with(".1.log"))
        .max()
        .map(|n| dir.join(n));
    let aviso = match (&marca, &nuevo) {
        (Some(_), _) => "Claude Deck se cerró inesperadamente la última vez",
        (None, Some(_)) => "Claude Deck tuvo un fallo interno la última vez",
        (None, None) => return None,
    };
    let detalle = nuevo.map(|n| dir.join(n)).or(registro.clone())?;
    let mut texto = format!("{aviso}\n{}\n", marca.unwrap_or_default());
    if Some(&detalle) != registro.as_ref() {
        texto += &format!("\n{}\n", fs::read_to_string(&detalle).unwrap_or_default());
    }
    if let Some(r) = registro.and_then(|r| fs::read_to_string(r).ok()) {
        let l: Vec<&str> = r.lines().collect();
        let desde = l.len().saturating_sub(LINEAS_DE_INFORME);
        texto += &format!(
            "\nÚltimas líneas del registro:\n{}\n",
            l[desde..].join("\n")
        );
    }
    Some(Informe {
        aviso,
        detalle,
        texto,
    })
}

pub fn cierre_normal() {
    if let Some(dir) = DIR.get()
        && !CERRADO.swap(true, Relaxed)
    {
        log::info!("cierre normal");
        let _ = fs::remove_file(dir.join(MARCA));
    }
}

// ---------------------------------------------------------------- fallos

fn al_fallar(p: &PanicHookInfo) {
    let actual = std::thread::current();
    let hilo = if HILO_UI.get() == Some(&actual.id()) {
        "interfaz".to_owned()
    } else {
        format!(
            "{} ({:?})",
            actual.name().unwrap_or("de fondo"),
            actual.id()
        )
    };
    let mensaje = limpio(p.payload_as_str().unwrap_or("sin mensaje"));
    let sitio = p.location().map(|l| l.to_string()).unwrap_or_default();
    log::error!("panic en el hilo {hilo}, {sitio}: {mensaje}");
    if let Some(dir) = DIR.get() {
        guardar_fallo(
            dir,
            &format!(
                "Panic\nHilo: {hilo}\nSitio: {sitio}\nMensaje: {mensaje}\n\n{:#}",
                Backtrace::force_capture()
            ),
        );
    }
}

fn guardar_fallo(dir: &Path, texto: &str) {
    // Una tarea que se repite y siempre falla no debe llenar el disco.
    if ESCRITOS.fetch_add(1, Relaxed) >= FALLOS_MAX {
        return;
    }
    let (dia, hora) = ahora();
    let base = format!("fallo-{dia}_{}", hora.replace([':', '.'], "-"));
    for n in 0..10 {
        let sufijo = if n == 0 {
            String::new()
        } else {
            format!("-{n}")
        };
        let ruta = dir.join(format!("{base}{sufijo}.txt"));
        let Ok(mut f) = OpenOptions::new().write(true).create_new(true).open(ruta) else {
            continue;
        };
        let _ = write!(
            f,
            "Claude Deck {VERSION}, {dia} {hora}\nBase del ejecutable: {:#x}\n{texto}",
            nativo::base()
        );
        return;
    }
}

/// Lo que un panic no ve: acceso a memoria inválida o pila agotada.
mod nativo {
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

    use windows_sys::Win32::System::Diagnostics::Debug::{
        EXCEPTION_POINTERS, SetUnhandledExceptionFilter,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    static CODIGO: AtomicU32 = AtomicU32::new(0);
    static DONDE: AtomicUsize = AtomicUsize::new(0);

    pub fn vigilar() {
        // SAFETY: el filtro es una función estática.
        unsafe { SetUnhandledExceptionFilter(Some(filtro)) };
    }

    pub fn base() -> usize {
        // SAFETY: sin nombre devuelve el propio ejecutable, que no se libera.
        unsafe { GetModuleHandleW(std::ptr::null()) as usize }
    }

    unsafe extern "system" fn filtro(p: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows garantiza el registro mientras dura el filtro.
        if let Some(r) = unsafe { p.as_ref().and_then(|p| p.ExceptionRecord.as_ref()) } {
            CODIGO.store(r.ExceptionCode as u32, Relaxed);
            DONDE.store(r.ExceptionAddress as usize, Relaxed);
        }
        // En otro hilo: a este puede no quedarle pila.
        if let Ok(h) = std::thread::Builder::new().spawn(anotar) {
            let _ = h.join();
        }
        0
    }

    fn anotar() {
        let (codigo, donde) = (CODIGO.load(Relaxed), DONDE.load(Relaxed));
        let que = match codigo {
            0xC000_0005 => "acceso a memoria inválido",
            0xC000_00FD => "pila agotada",
            _ => "excepción de Windows",
        };
        let texto = format!("{que} ({codigo:#x}) en {donde:#x}");
        log::error!("{texto}");
        if let Some(dir) = super::DIR.get() {
            super::guardar_fallo(dir, &texto);
        }
    }
}

// ---------------------------------------------------------------- de fondo

/// Tareas de fondo de cuyo fallo aún no se ha avisado.
pub fn fallos_de_fondo() -> usize {
    DE_FONDO.swap(0, Relaxed)
}

/// GPUI ejecuta estas tareas en una función que no admite unwind: un panic
/// abortaría la app entera. Aquí se queda en el registro y la tarea no acaba.
async fn protegida<R>(f: impl Future<Output = R>) -> R {
    match AssertUnwindSafe(f).catch_unwind().await {
        Ok(r) => r,
        Err(_) => {
            DE_FONDO.fetch_add(1, Relaxed);
            std::future::pending().await
        }
    }
}

pub trait EnFondo {
    /// Como `spawn`, pero un panic no cierra la app.
    fn en_fondo<R: Send + 'static>(&self, f: impl Future<Output = R> + Send + 'static) -> Task<R>;
}

impl EnFondo for BackgroundExecutor {
    fn en_fondo<R: Send + 'static>(&self, f: impl Future<Output = R> + Send + 'static) -> Task<R> {
        self.spawn(protegida(f))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn carpeta(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deck-registro-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// No es una prueba: es la app de mentira que lanzan las de abajo.
    #[test]
    fn hijo() {
        let Some(datos) = std::env::var_os("DECK_PRUEBA_REGISTRO") else {
            return;
        };
        iniciar(Path::new(&datos));
        assert!(empezar().is_none());
        log::info!("arranque");
        match std::env::var("DECK_PRUEBA_FALLO").as_deref() {
            Ok("fondo") => {
                let h = std::thread::Builder::new()
                    .name("lector".into())
                    .spawn(|| {
                        let f = protegida(async {
                            let s = String::from("mensaje señalado del usuario");
                            let n = std::hint::black_box(11);
                            s[..n].len()
                        });
                        let espera = async {
                            async_io_timer().await;
                            0
                        };
                        futures_lite::future::block_on(futures_lite::future::or(f, espera))
                    })
                    .unwrap();
                assert_eq!(h.join().unwrap(), 0);
                assert_eq!(fallos_de_fondo(), 1);
                cierre_normal();
            }
            Ok("ui") => {
                extern "C" fn sin_unwind() {
                    None::<u8>.expect("token=abc123 roto");
                }
                sin_unwind()
            }
            Ok("pila") => {
                #[allow(unconditional_recursion)]
                fn hondo(n: u64) -> u64 {
                    let a = std::hint::black_box([n; 512]);
                    hondo(n + 1) + a[3]
                }
                std::hint::black_box(hondo(0));
            }
            _ => cierre_normal(),
        }
        std::process::exit(0);
    }

    async fn async_io_timer() {
        std::thread::sleep(Duration::from_millis(5));
    }

    /// Código de salida y lo que vería el siguiente arranque.
    fn lanzar(fallo: &str) -> (PathBuf, Option<i32>, Option<Informe>) {
        let datos = carpeta(fallo);
        let s = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "registro::tests::hijo", "--test-threads=1"])
            .env("DECK_PRUEBA_REGISTRO", &datos)
            .env("DECK_PRUEBA_FALLO", fallo)
            .output()
            .unwrap();
        let dir = datos.join("logs");
        let i = revisar(&dir);
        (dir, s.status.code(), i)
    }

    #[test]
    fn un_cierre_normal_no_avisa() {
        let (dir, codigo, informe) = lanzar("nada");
        assert_eq!(codigo, Some(0));
        assert!(informe.is_none());
        let log = nombres(&dir).find(|n| n.ends_with(".log")).unwrap();
        let log = fs::read_to_string(dir.join(log)).unwrap();
        assert!(log.contains("INFO  arranque") && log.contains("cierre normal"));
    }

    #[test]
    fn un_panic_de_fondo_se_registra_y_la_app_sigue() {
        let (_, codigo, informe) = lanzar("fondo");
        assert_eq!(codigo, Some(0));
        let i = informe.unwrap();
        assert!(i.aviso.contains("fallo interno"));
        assert!(i.texto.contains("lector") && i.texto.contains("registro.rs"));
        assert!(!i.texto.contains("señalado"), "{}", i.texto);
    }

    #[test]
    fn un_panic_que_cierra_la_app_deja_informe_una_sola_vez() {
        let (dir, codigo, informe) = lanzar("ui");
        assert_ne!(codigo, Some(0));
        let i = informe.unwrap();
        assert!(i.aviso.contains("inesperadamente"));
        assert!(
            i.detalle
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("fallo-")
        );
        assert!(i.texto.contains("Sitio: ") && i.texto.contains("sin_unwind"));
        assert!(!i.texto.contains("abc123"));
        fs::remove_file(dir.join(MARCA)).unwrap();
        assert!(revisar(&dir).is_none());
    }

    #[test]
    fn la_pila_agotada_tambien_deja_rastro() {
        let (_, codigo, informe) = lanzar("pila");
        assert_ne!(codigo, Some(0));
        assert!(informe.unwrap().texto.contains("pila agotada"));
    }

    #[test]
    fn sin_fallo_escrito_el_detalle_es_el_registro() {
        let dir = carpeta("matada");
        fs::write(dir.join(MARCA), "Claude Deck 9.9.9").unwrap();
        fs::write(dir.join("deck-2026-01-02.log"), "a\nb\n").unwrap();
        let i = revisar(&dir).unwrap();
        assert!(i.detalle.ends_with("deck-2026-01-02.log"));
        assert!(i.texto.contains("9.9.9") && i.texto.contains("a\nb"));
    }

    #[test]
    fn rota_por_tamano_y_borra_lo_de_hace_mas_de_siete_dias() {
        let dir = carpeta("rotacion");
        let r = Registro::nuevo(dir.clone(), 1000);
        for _ in 0..30 {
            r.escribir(Level::Info, &"x".repeat(60));
        }
        let logs: Vec<_> = nombres(&dir).collect();
        assert_eq!(logs.len(), 2);
        for n in &logs {
            assert!(fs::metadata(dir.join(n)).unwrap().len() <= 1000);
        }
        for n in 0..FALLOS_MAX + 3 {
            fs::write(dir.join(format!("fallo-{n:02}.txt")), "").unwrap();
        }
        fs::write(dir.join("otro.txt"), "").unwrap();
        podar(&dir, SystemTime::now() + Duration::from_secs(8 * 24 * 3600));
        assert_eq!(nombres(&dir).filter(|n| n.ends_with(".log")).count(), 0);
        assert_eq!(fallos(&dir).len(), FALLOS_MAX);
        assert_eq!(fallos(&dir)[0], "fallo-03.txt");
    }

    #[test]
    fn no_pasan_credenciales_ni_textos_largos() {
        let l = limpio("Error: Bearer abc.def\nAPI_KEY=zzz sk-ant-api03-qwertyuiop fin");
        assert!(!l.contains("abc") && !l.contains("zzz") && !l.contains("qwerty"));
        assert!(l.contains('⏎') && l.ends_with("fin"));
        assert!(limpio(&"ñ".repeat(5000)).chars().count() <= LINEA_MAX + 1);
        assert_eq!(limpio("sin `nada` raro"), "sin `nada` raro");
    }
}
