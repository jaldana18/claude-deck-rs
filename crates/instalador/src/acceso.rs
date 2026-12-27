//! Accesos directos.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
    STGM_READ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface};

use crate::rutas::{APARTADOS, Rutas};

fn enlace() -> io::Result<IShellLinkW> {
    // SAFETY: repetir la inicialización en el mismo hilo es válido.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(io::Error::other)
    }
}

pub fn crear(lnk: &Path, exe: &Path) -> io::Result<()> {
    if let Some(d) = lnk.parent() {
        fs::create_dir_all(d)?;
    }
    let e = enlace()?;
    let carpeta = exe.parent().unwrap_or(exe);
    // SAFETY: las cadenas viven durante cada llamada.
    unsafe {
        e.SetPath(&HSTRING::from(exe))
            .and_then(|()| e.SetWorkingDirectory(&HSTRING::from(carpeta)))
            .and_then(|()| e.SetIconLocation(&HSTRING::from(exe), 0))
            .and_then(|()| e.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk), true))
            .map_err(io::Error::other)
    }
}

/// A qué apunta. `None` si no existe o no se entiende.
pub fn destino(lnk: &Path) -> Option<PathBuf> {
    if !lnk.is_file() {
        return None;
    }
    let e = enlace().ok()?;
    let mut ruta = [0u16; 1024];
    // SAFETY: el búfer va con su tamaño y Windows lo termina en cero.
    unsafe {
        e.cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(lnk), STGM_READ)
            .ok()?;
        e.GetPath(&mut ruta, std::ptr::null_mut(), 0).ok()?;
    }
    let fin = ruta.iter().position(|c| *c == 0)?;
    (fin > 0).then(|| PathBuf::from(String::from_utf16_lossy(&ruta[..fin])))
}

fn apartado(lnk: &Path, instalacion: &Path) -> PathBuf {
    let lugar = lnk
        .parent()
        .and_then(Path::file_name)
        .map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    instalacion.join(APARTADOS).join(format!("{lugar}.lnk"))
}

/// Guarda el acceso que hubiera, si no es ya de esta app.
pub fn apartar_ajeno(lnk: &Path, instalacion: &Path) -> io::Result<()> {
    if !lnk.is_file() || destino(lnk).is_some_and(|d| d.starts_with(instalacion)) {
        return Ok(());
    }
    let a = apartado(lnk, instalacion);
    fs::create_dir_all(instalacion.join(APARTADOS))?;
    fs::copy(lnk, a).map(|_| ())
}

/// Devuelve el acceso a la v1 si sigue instalada; si no, lo quita.
pub fn devolver(lnk: &Path, r: &Rutas) -> io::Result<()> {
    let a = apartado(lnk, &r.destino);
    let anterior = destino(&a).filter(|d| d.is_file());
    // El usuario pudo cambiarlo por otro suyo: ese no se toca.
    let nuestro = destino(lnk).is_none_or(|d| d.starts_with(&r.destino));
    if nuestro {
        if anterior.is_some() {
            fs::copy(&a, lnk)?;
        } else if r.v1.is_file() {
            crear(lnk, &r.v1)?;
        } else {
            crate::borrar(lnk)?;
        }
    }
    crate::borrar(&a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_v1_recupera_su_acceso() {
        let d = std::env::temp_dir().join(format!("deck-lnk-{}", std::process::id()));
        let r = Rutas {
            destino: d.join("rs"),
            v1: d.join("v1.exe"),
            accesos: [d.join("Escritorio/a.lnk"), d.join("Inicio/a.lnk")],
            registro: String::new(),
        };
        let otra = d.join("otra carpeta/Claude Deck.exe");
        let mia = r.destino.join("rs.exe");
        for f in [&otra, &mia, &r.v1] {
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "x").unwrap();
        }
        let igual = |lnk: &Path, exe: &Path| {
            let (a, b) = (destino(lnk).unwrap(), exe.to_path_buf());
            assert_eq!(a.canonicalize().unwrap(), b.canonicalize().unwrap());
        };
        let [con, sin] = &r.accesos;
        crear(con, &otra).unwrap();
        for lnk in &r.accesos {
            // Dos veces, como al actualizar: lo apartado no se pierde.
            for _ in 0..2 {
                apartar_ajeno(lnk, &r.destino).unwrap();
                crear(lnk, &mia).unwrap();
            }
            igual(lnk, &mia);
        }
        devolver(con, &r).unwrap();
        igual(con, &otra);
        devolver(sin, &r).unwrap();
        igual(sin, &r.v1);
        // Sin v1 no queda ninguno.
        fs::remove_file(&r.v1).unwrap();
        crear(sin, &mia).unwrap();
        devolver(sin, &r).unwrap();
        assert!(!sin.exists());
        fs::remove_dir_all(&d).unwrap();
    }
}
