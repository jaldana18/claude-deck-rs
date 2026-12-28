#![windows_subsystem = "windows"]

//! Instala Claude Deck para el usuario actual, sin permisos de administrador.
//!
//!   ClaudeDeck-Setup-X.Y.Z.exe [/S] [--force-run]
//!   Desinstalar.exe /desinstalar [/S]
//!
//! Los argumentos son los del instalador NSIS de la v1, que es quien descarga y
//! ejecuta este al actualizarse. La v1 no se desinstala ni se tocan sus datos:
//! solo se le quitan los accesos, que se guardan para poder devolvérselos.
//!
//! Termina con 0 si hizo lo pedido, 1 si algo falló, 2 si se canceló y 3 si no
//! entiende los argumentos. Lo que hizo queda en `%TEMP%\ClaudeDeck-Setup.log`.

mod acceso;
mod registro;
mod rutas;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNO,
    MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::HSTRING;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use registro::Registro;
use rutas::{EXE, EXE_V1, Rutas};

const APP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.exe"));
const VERSION: &str = env!("VERSION_APP");
const ESPERA: Duration = Duration::from_secs(10);

#[derive(Debug, Default, PartialEq)]
struct Argumentos {
    silencioso: bool,
    lanzar: bool,
    desinstalar: bool,
    desconocido: Option<String>,
}

impl Argumentos {
    fn de(args: impl Iterator<Item = String>) -> Argumentos {
        let mut r = Argumentos::default();
        for a in args {
            match a.to_lowercase().as_str() {
                // Git Bash convierte `/S` en una ruta, `S:/`.
                "/s" | "-s" | "--silent" | "s:/" | "s:\\" => r.silencioso = true,
                "--force-run" => r.lanzar = true,
                "/desinstalar" | "--desinstalar" => r.desinstalar = true,
                _ => r.desconocido = Some(a),
            }
        }
        // Como en NSIS: en silencio solo se abre la app si se pide.
        r.lanzar |= !r.silencioso;
        r
    }
}

#[derive(Debug, PartialEq)]
enum Fin {
    Hecho,
    Cancelado,
}

fn main() {
    let a = Argumentos::de(std::env::args().skip(1));
    let log = Registro::nuevo();
    log.anotar(&format!(
        "Claude Deck {VERSION}, argumentos {:?}",
        std::env::args().skip(1).collect::<Vec<_>>()
    ));
    // Preguntar con una ventana dejaría colgado a quien creyó pedir silencio.
    if let Some(x) = &a.desconocido {
        log.anotar(&format!("ERROR argumento desconocido: {x}"));
        std::process::exit(3);
    }
    let r = Rutas::del_usuario().and_then(|r| {
        if a.desinstalar {
            desinstalar(&a, &r)
        } else {
            instalar(&a, &r, &log)
        }
    });
    let codigo = match r {
        Ok(Fin::Hecho) => 0,
        Ok(Fin::Cancelado) => 2,
        Err(e) => {
            log.anotar(&format!("ERROR no se completó: {e}"));
            // Quien actualiza ya cerró su app: callar el fallo lo dejaría sin
            // nada en pantalla.
            if a.lanzar {
                mensaje(&format!("No se pudo completar: {e}"), MB_ICONERROR);
            }
            1
        }
    };
    log.anotar(&format!("termina con código {codigo}"));
    std::process::exit(codigo);
}

fn instalar(a: &Argumentos, r: &Rutas, log: &Registro) -> io::Result<Fin> {
    if APP.is_empty() {
        return Err(io::Error::other(
            "este instalador se compiló sin la app dentro",
        ));
    }
    let pregunta = format!(
        "Se instalará Claude Deck {VERSION} en\n{}\n\nLa versión anterior no se borra. ¿Continuar?",
        r.destino.display()
    );
    if !a.silencioso && !confirmar(&pregunta) {
        return Ok(Fin::Cancelado);
    }
    if !esperar_cierre(&[EXE_V1, EXE]) {
        log.anotar("Claude Deck sigue abierto: el cambio se verá al reiniciarlo");
    }

    log.paso("crear la carpeta", fs::create_dir_all(&r.destino))?;
    let exe = r.destino.join(EXE);
    reemplazar(&exe, APP, log)?;
    let yo = std::env::current_exe()?;
    let desinstalador = r.destino.join(rutas::DESINSTALADOR);
    if yo != desinstalador {
        let datos = log.paso("leer el instalador", fs::read(yo))?;
        reemplazar(&desinstalador, &datos, log)?;
    }
    for lnk in &r.accesos {
        log.paso("apartar un acceso", acceso::apartar_ajeno(lnk, &r.destino))?;
        log.paso("crear un acceso", acceso::crear(lnk, &exe))?;
    }
    log.paso("escribir en el registro de Windows", registrar(r))?;
    // El Explorador recuerda el icono de cada ruta: sin esto, al actualizar
    // seguiría enseñando el anterior.
    // SAFETY: con SHCNF_IDLIST y sin elementos no lee ningún puntero.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    if a.lanzar {
        let app = std::process::Command::new(&exe)
            .current_dir(&r.destino)
            .spawn();
        log.paso("abrir la app", app)?;
    }
    Ok(Fin::Hecho)
}

fn desinstalar(a: &Argumentos, r: &Rutas) -> io::Result<Fin> {
    let pregunta = "Se quitará Claude Deck de este equipo. Tus conversaciones y ajustes se \
                    conservan, y si la versión anterior sigue instalada recuperará sus accesos \
                    directos.\n\n¿Continuar?";
    if !a.silencioso && !confirmar(pregunta) {
        return Ok(Fin::Cancelado);
    }
    if !esperar_cierre(&[EXE]) {
        return Err(io::Error::other(
            "Claude Deck sigue abierto. Ciérralo y vuelve a intentarlo",
        ));
    }
    for lnk in &r.accesos {
        acceso::devolver(lnk, r)?;
    }
    match RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&r.registro) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    // Solo lo que puso el instalador: en la carpeta podría haber algo más.
    borrar(&r.destino.join(EXE))?;
    for f in [EXE, rutas::DESINSTALADOR] {
        for n in 1..=APARTADOS_MAX {
            borrar(&viejo(&r.destino.join(f), n))?;
        }
    }
    let _ = fs::remove_dir(r.destino.join(rutas::APARTADOS));
    let desinstalador = r.destino.join(rutas::DESINSTALADOR);
    // Un ejecutable en marcha no se puede borrar, pero sí mover.
    let fuera = std::env::temp_dir().join("ClaudeDeckRS-desinstalado.exe");
    let _ = fs::remove_file(&fuera);
    if fs::rename(&desinstalador, &fuera).is_err() {
        let _ = fs::remove_file(&desinstalador);
    }
    let _ = fs::remove_dir(&r.destino);
    if !a.silencioso {
        mensaje("Claude Deck se ha desinstalado.", MB_ICONINFORMATION);
    }
    Ok(Fin::Hecho)
}

const APARTADOS_MAX: usize = 20;

/// `.old`, `.old2`, `.old3`…
fn viejo(ruta: &Path, n: usize) -> PathBuf {
    match n {
        1 => ruta.with_extension("old"),
        n => ruta.with_extension(format!("old{n}")),
    }
}

/// Un sitio libre donde apartar el anterior. Los restos de otras veces se
/// borran, salvo los que sigan en marcha.
fn hueco(ruta: &Path) -> io::Result<PathBuf> {
    let mut libre = None;
    for n in 1..=APARTADOS_MAX {
        let v = viejo(ruta, n);
        if borrar(&v).is_ok() && libre.is_none() {
            libre = Some(v);
        }
    }
    libre.ok_or_else(|| {
        io::Error::other(format!(
            "hay {APARTADOS_MAX} copias anteriores de {} en uso",
            ruta.display()
        ))
    })
}

fn borrar(ruta: &Path) -> io::Result<()> {
    match fs::remove_file(ruta) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Escribe al lado y cambia al final: un corte a mitad no deja la app rota. Si
/// el anterior sigue en marcha se aparta, que Windows sí lo permite.
fn reemplazar(ruta: &Path, datos: &[u8], log: &Registro) -> io::Result<()> {
    let nombre = ruta.file_name().unwrap_or_default().to_string_lossy();
    let nuevo = ruta.with_extension("nuevo");
    let escrito = fs::File::create(&nuevo).and_then(|mut f| {
        use io::Write;
        f.write_all(datos)?;
        f.sync_all()
    });
    let r = log
        .paso(&format!("escribir {nombre}"), escrito)
        .and_then(|()| cambiar(ruta, &nuevo, log));
    if r.is_err() {
        let _ = fs::remove_file(&nuevo);
        return r;
    }
    let tamano = log.paso(&format!("comprobar {nombre}"), fs::metadata(ruta))?;
    if tamano.len() != datos.len() as u64 {
        let e = io::Error::other("el archivo no quedó entero");
        return log.paso(&format!("comprobar {nombre}"), Err(e));
    }
    log.anotar(&format!("{nombre} reemplazado, {} bytes", datos.len()));
    Ok(())
}

fn cambiar(ruta: &Path, nuevo: &Path, log: &Registro) -> io::Result<()> {
    if !ruta.exists() {
        return log.paso("poner el nuevo", fs::rename(nuevo, ruta));
    }
    let apartado = log.paso("hacer sitio al anterior", hueco(ruta))?;
    log.paso("apartar el anterior", fs::rename(ruta, &apartado))?;
    if let Err(e) = log.paso("poner el nuevo", fs::rename(nuevo, ruta)) {
        log.paso("devolver el anterior", fs::rename(&apartado, ruta))?;
        return Err(e);
    }
    // Si aún está en marcha se borrará la próxima vez.
    if borrar(&apartado).is_err() {
        log.anotar(&format!("el anterior sigue en uso: {}", apartado.display()));
    }
    Ok(())
}

fn registrar(r: &Rutas) -> io::Result<()> {
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&r.registro)?;
    let desinstalador = r.destino.join(rutas::DESINSTALADOR);
    let orden = format!("\"{}\" /desinstalar", desinstalador.display());
    k.set_value("DisplayName", &"Claude Deck RS")?;
    k.set_value("DisplayVersion", &VERSION)?;
    k.set_value("Publisher", &"Claude Deck")?;
    k.set_value("DisplayIcon", &r.destino.join(EXE).as_os_str())?;
    k.set_value("InstallLocation", &r.destino.as_os_str())?;
    k.set_value("UninstallString", &orden)?;
    k.set_value("QuietUninstallString", &format!("{orden} /S"))?;
    k.set_value("EstimatedSize", &((APP.len() / 1024 * 2) as u32))?;
    k.set_value("NoModify", &1u32)?;
    k.set_value("NoRepair", &1u32)
}

/// Falso si pasado el plazo alguno sigue abierto. Nunca se cierra a la fuerza:
/// podría tener un turno a medias.
fn esperar_cierre(nombres: &[&str]) -> bool {
    let inicio = Instant::now();
    loop {
        if !algun_proceso(nombres) {
            return true;
        }
        if inicio.elapsed() >= ESPERA {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn algun_proceso(nombres: &[&str]) -> bool {
    // SAFETY: instantánea propia, cerrada al salir; `dwSize` va informado.
    unsafe {
        let Ok(foto) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut p = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut hay = false;
        let mut sigue = Process32FirstW(foto, &mut p).is_ok();
        while sigue && !hay {
            let fin = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let nombre = String::from_utf16_lossy(&p.szExeFile[..fin]);
            hay = nombres.iter().any(|n| n.eq_ignore_ascii_case(&nombre));
            sigue = Process32NextW(foto, &mut p).is_ok();
        }
        let _ = CloseHandle(foto);
        hay
    }
}

fn mensaje(texto: &str, estilo: MESSAGEBOX_STYLE) -> bool {
    // SAFETY: las cadenas viven durante la llamada.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(texto),
            &HSTRING::from("Claude Deck"),
            estilo | MB_SETFOREGROUND,
        ) == IDYES
    }
}

fn confirmar(texto: &str) -> bool {
    mensaje(texto, MB_YESNO | MB_ICONQUESTION)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Argumentos {
        Argumentos::de(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn argumentos_de_la_v1_y_del_doble_clic() {
        let v1 = args(&["/S", "--force-run"]);
        assert!(v1.silencioso && v1.lanzar && !v1.desinstalar);
        assert!(!args(&["/S"]).lanzar);
        assert!(args(&[]).lanzar);
        assert!(args(&["/desinstalar", "/s"]).desinstalar);
    }

    #[test]
    fn el_silencio_sobrevive_a_git_bash_y_lo_desconocido_no_pregunta() {
        for x in ["/S", "/s", "-s", "--silent", "S:/", "S:\\"] {
            let a = args(&[x]);
            assert!(a.silencioso && !a.lanzar && a.desconocido.is_none(), "{x}");
        }
        assert_eq!(args(&["/Q"]).desconocido.as_deref(), Some("/Q"));
    }

    fn carpeta(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deck-inst-{nombre}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn en_marcha(f: &Path) -> std::process::Child {
        let sistema = std::env::var("SystemRoot").unwrap();
        fs::copy(format!("{sistema}/System32/ping.exe"), f).unwrap();
        std::process::Command::new(f)
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    fn parar(mut p: std::process::Child) {
        p.kill().unwrap();
        p.wait().unwrap();
    }

    fn quedan(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| !n.ends_with(".log"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn reemplaza_sin_dejar_restos() {
        let d = carpeta("restos");
        let log = Registro::en(&d);
        let f = d.join("app.exe");
        reemplazar(&f, b"uno", &log).unwrap();
        fs::write(viejo(&f, 1), "de otra vez").unwrap();
        fs::write(viejo(&f, 3), "de otra vez").unwrap();
        reemplazar(&f, b"dos", &log).unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"dos");
        assert_eq!(quedan(&d), ["app.exe"]);
        fs::remove_dir_all(&d).unwrap();
    }

    /// Lo que había en el equipo: la app abierta y un `.old` de otra vez.
    #[test]
    fn reemplaza_uno_en_uso_con_un_old_previo() {
        let d = carpeta("uso");
        let log = Registro::en(&d);
        let f = d.join("deck-prueba-uso.exe");
        let p = en_marcha(&f);
        fs::write(viejo(&f, 1), "de otra vez").unwrap();
        assert!(algun_proceso(&["DECK-prueba-uso.exe"]));
        let r = reemplazar(&f, b"nuevo", &log);
        let durante = quedan(&d);
        parar(p);
        r.unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"nuevo");
        assert_eq!(durante, ["deck-prueba-uso.exe", "deck-prueba-uso.old"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn si_el_old_tambien_esta_en_uso_busca_otro_nombre() {
        let d = carpeta("dos");
        let log = Registro::en(&d);
        let f = d.join("deck-prueba-dos.exe");
        let primera = en_marcha(&f);
        let a = reemplazar(&f, b"x", &log);
        let segunda = en_marcha(&f);
        let b = reemplazar(&f, b"final", &log);
        let durante = quedan(&d);
        parar(primera);
        parar(segunda);
        a.unwrap();
        b.unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"final");
        assert_eq!(
            durante,
            [
                "deck-prueba-dos.exe",
                "deck-prueba-dos.old",
                "deck-prueba-dos.old2"
            ]
        );
        // Ya cerradas, la siguiente vez no queda ninguna.
        reemplazar(&f, b"otra", &log).unwrap();
        assert_eq!(quedan(&d), ["deck-prueba-dos.exe"]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn un_fallo_se_devuelve_se_anota_y_deja_el_anterior() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = carpeta("fallo");
        let log = Registro::en(&d);
        let f = d.join("app.exe");
        fs::write(&f, "viejo").unwrap();
        // Sin compartir: ni se puede mover ni borrar.
        let abierto = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&f)
            .unwrap();
        assert!(reemplazar(&f, b"nuevo", &log).is_err());
        drop(abierto);
        assert_eq!(fs::read(&f).unwrap(), b"viejo");
        assert_eq!(quedan(&d), ["app.exe"]);
        let texto = fs::read_to_string(d.join("ClaudeDeck-Setup.log")).unwrap();
        assert!(texto.contains("ERROR apartar el anterior"), "{texto}");
        fs::remove_dir_all(&d).unwrap();
    }
}
