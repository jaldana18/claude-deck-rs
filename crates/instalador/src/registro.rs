//! Registro corto de lo que hace el instalador, en `%TEMP%`.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use windows::Win32::System::SystemInformation::GetLocalTime;

const NOMBRE: &str = "ClaudeDeck-Setup.log";
/// Con esto caben muchas instalaciones; pasado, se empieza de nuevo.
const MAXIMO: u64 = 64 * 1024;

pub struct Registro {
    ruta: PathBuf,
}

impl Registro {
    pub fn nuevo() -> Self {
        Registro::en(&std::env::temp_dir())
    }

    pub fn en(dir: &Path) -> Self {
        let ruta = dir.join(NOMBRE);
        if fs::metadata(&ruta).is_ok_and(|m| m.len() > MAXIMO) {
            let _ = fs::remove_file(&ruta);
        }
        Registro { ruta }
    }

    /// No poder anotar no es motivo para no instalar.
    pub fn anotar(&self, texto: &str) {
        // SAFETY: sin parámetros ni punteros.
        let h = unsafe { GetLocalTime() };
        let r = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.ruta)
            .and_then(|mut f| {
                writeln!(
                    f,
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {texto}",
                    h.wYear, h.wMonth, h.wDay, h.wHour, h.wMinute, h.wSecond
                )
            });
        drop(r);
    }

    /// Un error que diga en qué paso ocurrió, también en el registro.
    pub fn paso<T>(&self, que: &str, r: io::Result<T>) -> io::Result<T> {
        r.map_err(|e| {
            let e = io::Error::new(e.kind(), format!("{que}: {e}"));
            self.anotar(&format!("ERROR {e}"));
            e
        })
    }
}
