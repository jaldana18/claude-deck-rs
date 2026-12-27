//! Archivos adjuntos a un mensaje del usuario, traducidos a lo que entiende
//! el CLI: bloques de imagen o PDF, y menciones `@"ruta"` para lo demás.

use std::io;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// El CLI reduce las imágenes grandes por su cuenta (probado con 20 MB); este
/// tope solo evita cargar en memoria un archivo elegido por error.
const MAX_BINARIO: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Adjunto {
    /// Archivo o carpeta del disco. Las imágenes y los PDF viajan dentro del
    /// mensaje; el resto lo lee el CLI desde su ruta.
    Archivo { ruta: PathBuf },
    /// Imagen sin archivo, p. ej. pegada del portapapeles.
    Imagen {
        nombre: String,
        /// `image/png`, `image/jpeg`, `image/gif` o `image/webp`.
        tipo: String,
        datos_base64: String,
    },
}

impl Adjunto {
    pub fn imagen(nombre: impl Into<String>, tipo: impl Into<String>, datos: &[u8]) -> Self {
        Adjunto::Imagen {
            nombre: nombre.into(),
            tipo: tipo.into(),
            datos_base64: STANDARD.encode(datos),
        }
    }

    pub fn nombre(&self) -> String {
        match self {
            Adjunto::Archivo { ruta } => ruta.file_name().map_or_else(
                || ruta.display().to_string(),
                |n| n.to_string_lossy().into(),
            ),
            Adjunto::Imagen { nombre, .. } => nombre.clone(),
        }
    }
}

/// Bloques de contenido del mensaje. Falla si un adjunto no se puede leer: es
/// mejor no enviar que enviar un mensaje al que le falta algo.
pub fn contenido(texto: &str, adjuntos: &[Adjunto]) -> io::Result<Value> {
    let mut bloques = Vec::new();
    let mut texto = texto.to_owned();
    for a in adjuntos {
        match a {
            Adjunto::Imagen {
                tipo, datos_base64, ..
            } => bloques.push(bloque("image", tipo, datos_base64)),
            Adjunto::Archivo { ruta } => {
                let meta = std::fs::metadata(ruta).map_err(|e| con_ruta(ruta, e))?;
                match tipo_incrustado(ruta).filter(|_| meta.is_file()) {
                    Some((clase, tipo)) => {
                        if meta.len() > MAX_BINARIO {
                            return Err(con_ruta(ruta, io::Error::other("pesa más de 32 MB")));
                        }
                        let datos = std::fs::read(ruta).map_err(|e| con_ruta(ruta, e))?;
                        bloques.push(bloque(clase, tipo, &STANDARD.encode(datos)));
                    }
                    None => {
                        if !texto.is_empty() {
                            texto.push('\n');
                        }
                        texto.push_str(&format!("@\"{}\"", ruta.display()));
                    }
                }
            }
        }
    }
    // La API rechaza un bloque de texto vacío.
    if !texto.trim().is_empty() {
        bloques.push(json!({ "type": "text", "text": texto }));
    }
    Ok(Value::Array(bloques))
}

fn con_ruta(ruta: &Path, e: io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", ruta.display()))
}

fn bloque(clase: &str, tipo: &str, datos: &str) -> Value {
    json!({ "type": clase, "source": { "type": "base64", "media_type": tipo, "data": datos } })
}

fn tipo_incrustado(ruta: &Path) -> Option<(&'static str, &'static str)> {
    let ext = ruta.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => ("image", "image/png"),
        "jpg" | "jpeg" => ("image", "image/jpeg"),
        "gif" => ("image", "image/gif"),
        "webp" => ("image", "image/webp"),
        "pdf" => ("document", "application/pdf"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imagenes_en_bloques_y_archivos_como_mencion() {
        let dir = std::env::temp_dir().join(format!("deck-adjuntos-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (png, txt) = (dir.join("a.PNG"), dir.join("con espacio.txt"));
        std::fs::write(&png, [1, 2, 3]).unwrap();
        std::fs::write(&txt, "x").unwrap();
        let v = contenido(
            "mira",
            &[
                Adjunto::Archivo { ruta: txt.clone() },
                Adjunto::Archivo { ruta: png },
                Adjunto::imagen("pegada.png", "image/png", &[1, 2, 3]),
            ],
        )
        .unwrap();
        assert_eq!(v[0]["source"]["media_type"], "image/png");
        assert_eq!(v[0], v[1]);
        assert_eq!(
            v[2]["text"],
            format!("mira\n@\"{}\"", txt.display()).as_str()
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(contenido("x", &[Adjunto::Archivo { ruta: txt }]).is_err());
    }
}
