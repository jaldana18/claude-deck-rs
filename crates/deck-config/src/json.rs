//! Lectura y escritura de los JSON que también escribe Claude Code.

use std::path::Path;

use serde_json::{Map, Value};

use crate::ErrorConfig;

/// Lectura para mostrar: un archivo ausente o roto no impide escanear el resto.
pub(crate) fn leer_o_nada(ruta: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(ruta).ok()?).ok()
}

/// Lectura para modificar: un archivo roto es un error, porque reescribirlo
/// borraría lo que el usuario tenga en él.
pub(crate) fn leer_para_editar(ruta: &Path) -> Result<Value, ErrorConfig> {
    match std::fs::read_to_string(ruta) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| {
            ErrorConfig(format!(
                "No se pudo leer {} ({e}); no se modifica para no corromperlo.",
                ruta.display()
            ))
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Object(Map::new())),
        Err(e) => Err(e.into()),
    }
}

/// Escritura atómica con el mismo formato que la app Electron (2 espacios y
/// salto de línea final).
pub(crate) fn escribir(ruta: &Path, valor: &Value) -> Result<(), ErrorConfig> {
    if let Some(dir) = ruta.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut texto = serde_json::to_string_pretty(valor).map_err(|e| ErrorConfig(e.to_string()))?;
    texto.push('\n');
    let tmp = ruta.with_extension("deck-tmp");
    std::fs::write(&tmp, texto)?;
    std::fs::rename(&tmp, ruta)?;
    Ok(())
}

const MAX_COPIAS: usize = 20;

/// Copia el archivo a `.deck-backups/` junto a él antes de modificarlo y
/// conserva las últimas 20 copias.
pub(crate) fn respaldar(ruta: &Path) -> Result<(), ErrorConfig> {
    if !ruta.exists() {
        return Ok(());
    }
    let (Some(dir), Some(nombre)) = (ruta.parent(), ruta.file_name().and_then(|n| n.to_str()))
    else {
        return Ok(());
    };
    let copias = dir.join(".deck-backups");
    std::fs::create_dir_all(&copias)?;
    std::fs::copy(ruta, copias.join(format!("{nombre}.{}.bak", sello_iso())))?;
    let mut existentes: Vec<_> = std::fs::read_dir(&copias)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with(nombre))
        .collect();
    existentes.sort();
    let sobran = existentes.len().saturating_sub(MAX_COPIAS);
    for viejo in &existentes[..sobran] {
        let _ = std::fs::remove_file(copias.join(viejo));
    }
    Ok(())
}

/// `2026-12-27T17-20-50-935Z`: el formato de la app Electron, para que las
/// copias de las dos apps se ordenen juntas por nombre.
fn sello_iso() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let (dias, resto) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // civil_from_days (H. Hinnant).
    let z = dias + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let (h, mi, s, mil) = (
        resto / 3_600_000,
        resto / 60_000 % 60,
        resto / 1000 % 60,
        resto % 1000,
    );
    format!("{y:04}-{m:02}-{d:02}T{h:02}-{mi:02}-{s:02}-{mil:03}Z")
}

#[cfg(test)]
mod tests {
    #[test]
    fn sello_con_forma_iso() {
        let s = super::sello_iso();
        assert_eq!(s.len(), 24, "{s}");
        assert!(s.ends_with('Z') && s.as_bytes()[10] == b'T', "{s}");
    }
}
