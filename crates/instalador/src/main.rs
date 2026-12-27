#![windows_subsystem = "windows"]

//! Instala Claude Deck para el usuario actual, sin permisos de administrador.
//!
//!   ClaudeDeck-Setup-X.Y.Z.exe [/S] [--force-run]
//!   Desinstalar.exe /desinstalar [/S]
//!
//! Los argumentos son los del instalador NSIS de la v1, que es quien descarga y
//! ejecuta este al actualizarse. La v1 no se desinstala ni se tocan sus datos:
//! solo se le quitan los accesos, que se guardan para poder devolvérselos.

mod acceso;
mod rutas;

use std::fs;
use std::io;
use std::path::Path;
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

use rutas::{EXE, EXE_V1, Rutas};

const APP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.exe"));
const VERSION: &str = env!("VERSION_APP");
const ESPERA: Duration = Duration::from_secs(10);

#[derive(Debug, Default, PartialEq)]
struct Argumentos {
    silencioso: bool,
    lanzar: bool,
    desinstalar: bool,
}

impl Argumentos {
    fn de(args: impl Iterator<Item = String>) -> Argumentos {
        let mut r = Argumentos::default();
        for a in args {
            match a.to_lowercase().as_str() {
                "/s" => r.silencioso = true,
                "--force-run" => r.lanzar = true,
                "/desinstalar" => r.desinstalar = true,
                _ => {}
            }
        }
        // Como en NSIS: en silencio solo se abre la app si se pide.
        r.lanzar |= !r.silencioso;
        r
    }
}

fn main() {
    let a = Argumentos::de(std::env::args().skip(1));
    let r = Rutas::del_usuario().and_then(|r| {
        if a.desinstalar {
            desinstalar(&a, &r)
        } else {
            instalar(&a, &r)
        }
    });
    if let Err(e) = r {
        // Quien actualiza ya cerró su app: callar el fallo lo dejaría sin nada
        // en pantalla.
        if a.lanzar {
            mensaje(&format!("No se pudo completar: {e}"), MB_ICONERROR);
        }
        std::process::exit(1);
    }
}

fn instalar(a: &Argumentos, r: &Rutas) -> io::Result<()> {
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
        return Ok(());
    }
    esperar_cierre(&[EXE_V1, EXE]);

    fs::create_dir_all(&r.destino)?;
    reemplazar(&r.destino.join(EXE), APP)?;
    let yo = std::env::current_exe()?;
    let desinstalador = r.destino.join(rutas::DESINSTALADOR);
    if yo != desinstalador {
        reemplazar(&desinstalador, &fs::read(yo)?)?;
    }
    for lnk in &r.accesos {
        acceso::apartar_ajeno(lnk, &r.destino)?;
        acceso::crear(lnk, &r.destino.join(EXE))?;
    }
    registrar(r)?;
    // El Explorador recuerda el icono de cada ruta: sin esto, al actualizar
    // seguiría enseñando el anterior.
    // SAFETY: con SHCNF_IDLIST y sin elementos no lee ningún puntero.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    if a.lanzar {
        std::process::Command::new(r.destino.join(EXE))
            .current_dir(&r.destino)
            .spawn()?;
    }
    Ok(())
}

fn desinstalar(a: &Argumentos, r: &Rutas) -> io::Result<()> {
    let pregunta = "Se quitará Claude Deck de este equipo. Tus conversaciones y ajustes se \
                    conservan, y si la versión anterior sigue instalada recuperará sus accesos \
                    directos.\n\n¿Continuar?";
    if !a.silencioso && !confirmar(pregunta) {
        return Ok(());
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
    borrar(&viejo(&r.destino.join(EXE)))?;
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
    Ok(())
}

fn viejo(ruta: &Path) -> std::path::PathBuf {
    ruta.with_extension("old")
}

fn borrar(ruta: &Path) -> io::Result<()> {
    match fs::remove_file(ruta) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Escribe al lado y cambia al final: un corte a mitad no deja la app rota. Si
/// el anterior sigue en marcha se aparta, que Windows sí lo permite.
fn reemplazar(ruta: &Path, datos: &[u8]) -> io::Result<()> {
    let nuevo = ruta.with_extension("nuevo");
    {
        use io::Write;
        let mut f = fs::File::create(&nuevo)?;
        f.write_all(datos)?;
        f.sync_all()?;
    }
    let apartado = viejo(ruta);
    let _ = fs::remove_file(&apartado);
    if ruta.exists() {
        fs::rename(ruta, &apartado)?;
    }
    if let Err(e) = fs::rename(&nuevo, ruta) {
        let _ = fs::rename(&apartado, ruta);
        return Err(e);
    }
    let _ = fs::remove_file(&apartado);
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
    fn reemplaza_sin_dejar_restos() {
        let d = std::env::temp_dir().join(format!("deck-inst-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let f = d.join("app.exe");
        reemplazar(&f, b"uno").unwrap();
        fs::write(viejo(&f), "de otra vez").unwrap();
        reemplazar(&f, b"dos").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"dos");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        fs::remove_dir_all(&d).unwrap();
    }

    /// Un ejecutable en marcha, que es lo que hay al actualizar.
    #[test]
    fn reemplaza_uno_en_uso() {
        let d = std::env::temp_dir().join(format!("deck-inst-uso-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let f = d.join("deck-prueba-uso.exe");
        let sistema = std::env::var("SystemRoot").unwrap();
        fs::copy(format!("{sistema}/System32/ping.exe"), &f).unwrap();
        let mut p = std::process::Command::new(&f)
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert!(algun_proceso(&["DECK-prueba-uso.exe"]));
        let r = reemplazar(&f, b"nuevo");
        p.kill().unwrap();
        p.wait().unwrap();
        r.unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"nuevo");
        fs::remove_dir_all(&d).unwrap();
    }
}
