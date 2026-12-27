//! Dónde va cada cosa.

use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, KF_FLAG_DEFAULT,
    SHGetKnownFolderPath,
};
use windows::core::GUID;

/// Distinto del de la v1: hay que distinguirlos en la lista de procesos.
pub const EXE: &str = "Claude Deck RS.exe";
pub const EXE_V1: &str = "Claude Deck.exe";
pub const DESINSTALADOR: &str = "Desinstalar.exe";
/// Accesos que había antes, para devolverlos al desinstalar.
pub const APARTADOS: &str = "accesos-anteriores";
const ACCESO: &str = "Claude Deck.lnk";
/// Solo para pruebas: todo, también los accesos y el registro, va aparte.
const VAR_PRUEBA: &str = "DECK_INSTALADOR_PRUEBA";

#[derive(Debug, PartialEq)]
pub struct Rutas {
    pub destino: PathBuf,
    /// Donde la v1 se instala si no se cambia la carpeta.
    pub v1: PathBuf,
    /// Los del escritorio y el menú Inicio, con el nombre que usaba la v1.
    pub accesos: [PathBuf; 2],
    /// Clave dentro de `HKCU`.
    pub registro: String,
}

impl Rutas {
    pub fn del_usuario() -> io::Result<Rutas> {
        if let Some(d) = std::env::var_os(VAR_PRUEBA).filter(|d| !d.is_empty()) {
            return Ok(Rutas::de_prueba(Path::new(&d)));
        }
        Ok(Rutas::con(
            &conocida(&FOLDERID_LocalAppData)?,
            &conocida(&FOLDERID_Desktop)?,
            &conocida(&FOLDERID_Programs)?,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ClaudeDeckRS",
        ))
    }

    fn de_prueba(raiz: &Path) -> Rutas {
        Rutas::con(
            &raiz.join("Local"),
            &raiz.join("Escritorio"),
            &raiz.join("Inicio"),
            r"Software\ClaudeDeckRS-Pruebas\Uninstall\ClaudeDeckRS",
        )
    }

    fn con(local: &Path, escritorio: &Path, inicio: &Path, registro: &str) -> Rutas {
        let programas = local.join("Programs");
        Rutas {
            destino: programas.join("Claude Deck RS"),
            v1: programas.join("Claude Deck").join(EXE_V1),
            accesos: [escritorio.join(ACCESO), inicio.join(ACCESO)],
            registro: registro.into(),
        }
    }
}

/// La carpeta real: el escritorio puede estar en OneDrive.
fn conocida(id: &GUID) -> io::Result<PathBuf> {
    // SAFETY: la cadena devuelta se copia antes de liberarla.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(io::Error::other)?;
        let r = p.to_string().map_err(io::Error::other);
        CoTaskMemFree(Some(p.0 as *const _));
        r.map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn va_junto_a_la_v1_sin_pisarla() {
        let r = Rutas::con(
            Path::new(r"C:\L"),
            Path::new(r"C:\E"),
            Path::new(r"C:\I"),
            "k",
        );
        assert_eq!(r.destino, Path::new(r"C:\L\Programs\Claude Deck RS"));
        assert_eq!(
            r.v1,
            Path::new(r"C:\L\Programs\Claude Deck\Claude Deck.exe")
        );
        assert_eq!(r.accesos[0], Path::new(r"C:\E\Claude Deck.lnk"));
        assert_eq!(r.accesos[1], Path::new(r"C:\I\Claude Deck.lnk"));
        assert_ne!(EXE, EXE_V1);
    }

    #[test]
    fn las_pruebas_no_salen_de_su_carpeta() {
        let raiz = Path::new(r"C:\Temp\x");
        let r = Rutas::de_prueba(raiz);
        for p in [&r.destino, &r.v1, &r.accesos[0], &r.accesos[1]] {
            assert!(p.starts_with(raiz));
        }
        assert!(!r.registro.contains("CurrentVersion"));
    }
}
