//! Catálogo de todas las sesiones de Claude Code guardadas en el PC
//! (`~/.claude/projects/*/*.jsonl`).
//!
//! Un transcript puede pasar de 1 GB, así que de cada archivo solo se leen la
//! cabecera (hasta el primer prompt), la cola y unas ventanas de muestra.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use serde_json::Value;

const COLA: u64 = 128 * 1024;
/// La última línea puede ser un resultado de varios MB: si no cabe ninguna
/// línea entera en la cola, se amplía hasta este tope.
const COLA_MAX: u64 = 4 * 1024 * 1024;
/// Hasta dónde se busca el primer prompt.
const CABECERA_MAX: u64 = 1024 * 1024;
const MUESTRAS: u64 = 8;
const MUESTRA: u64 = 64 * 1024;
const LARGO_TITULO: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum OrigenTitulo {
    /// Lo puso el usuario: en Claude Deck o con `/rename` en el CLI.
    Manual,
    /// Lo generó el CLI (`summary` o `ai-title`).
    Automatico,
    /// Primer mensaje del usuario, recortado.
    PrimerPrompt,
    SinTitulo,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SesionEnDisco {
    pub session_id: String,
    /// Directorio donde empezó la sesión: es el que necesita `--resume`.
    pub cwd: PathBuf,
    /// Vacío si `origen_titulo` es `SinTitulo`.
    pub titulo: String,
    pub origen_titulo: OrigenTitulo,
    pub modificada_ms: u64,
    /// Líneas de usuario y asistente, contando resultados de herramientas.
    /// Exacto en archivos pequeños, estimado por muestreo en los grandes.
    pub mensajes_aprox: u64,
    pub rama: Option<String>,
    /// Pestaña guardada que tiene esta sesión. Solo lo rellena
    /// `Gestor::listar_sesiones`.
    pub pestana: Option<String>,
}

/// Sesiones del usuario, de la más reciente a la más antigua. Hace E/S
/// síncrona: llamar fuera del hilo de la interfaz.
pub fn listar_sesiones() -> io::Result<Vec<SesionEnDisco>> {
    let home = std::env::var_os("USERPROFILE")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "USERPROFILE no está definido"))?;
    listar_sesiones_en(&PathBuf::from(home).join(".claude").join("projects"))
}

/// Un archivo ilegible o sin conversación se omite.
pub fn listar_sesiones_en(proyectos: &Path) -> io::Result<Vec<SesionEnDisco>> {
    let carpetas = match std::fs::read_dir(proyectos) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        r => r?,
    };
    let mut sesiones: Vec<_> = carpetas
        .flatten()
        .filter_map(|c| std::fs::read_dir(c.path()).ok())
        .flat_map(|archivos| archivos.flatten())
        .map(|a| a.path())
        .filter(|r| r.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|r| leer_sesion(&r).ok().flatten())
        .collect();
    sesiones.sort_by_key(|s| std::cmp::Reverse(s.modificada_ms));
    Ok(sesiones)
}

#[derive(Default)]
struct Datos {
    cwd: Option<String>,
    rama: Option<String>,
    prompt: Option<String>,
    /// Comando sin argumentos (`/clear`): título solo si no hay nada mejor.
    comando: Option<String>,
    personalizado: Option<String>,
    resumen: Option<String>,
    ia: Option<String>,
}

pub fn leer_sesion(ruta: &Path) -> io::Result<Option<SesionEnDisco>> {
    let Some(session_id) = ruta.file_stem().map(|s| s.to_string_lossy().into_owned()) else {
        return Ok(None);
    };
    let mut archivo = File::open(ruta)?;
    let meta = archivo.metadata()?;
    let total = meta.len();
    let mut d = Datos::default();

    let mut lector = BufReader::new((&mut archivo).take(CABECERA_MAX));
    let mut linea = Vec::new();
    while d.prompt.is_none() || d.cwd.is_none() {
        linea.clear();
        if lector.read_until(b'\n', &mut linea)? == 0 {
            break;
        }
        d.anotar(&linea);
    }
    drop(lector);

    for l in cola(&mut archivo, total)?.split(|b| *b == b'\n') {
        d.anotar(l);
    }

    let mensajes_aprox = contar_mensajes(&mut archivo, total)?;
    let (Some(cwd), true) = (d.cwd, mensajes_aprox > 0) else {
        return Ok(None);
    };
    let (titulo, origen_titulo) = if let Some(t) = d.personalizado {
        (t, OrigenTitulo::Manual)
    } else if let Some(t) = d.resumen.or(d.ia) {
        (t, OrigenTitulo::Automatico)
    } else if let Some(t) = d.prompt.or(d.comando) {
        (t, OrigenTitulo::PrimerPrompt)
    } else {
        (String::new(), OrigenTitulo::SinTitulo)
    };
    Ok(Some(SesionEnDisco {
        session_id,
        cwd: cwd.into(),
        titulo: recortar(&titulo),
        origen_titulo,
        modificada_ms: meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
        mensajes_aprox,
        rama: d.rama,
        pestana: None,
    }))
}

impl Datos {
    fn anotar(&mut self, linea: &[u8]) {
        // Filtro barato: la mayoría de los bytes son líneas internas del CLI
        // que no aportan nada y no merece la pena parsear.
        const TIPOS: [&[u8]; 5] = [
            br#""type":"user""#,
            br#""type":"assistant""#,
            br#""type":"custom-title""#,
            br#""type":"summary""#,
            br#""type":"ai-title""#,
        ];
        if !TIPOS.iter().any(|t| contar(linea, t) > 0) {
            return;
        }
        let Ok(v) = serde_json::from_slice::<Value>(linea) else {
            return;
        };
        let texto = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        match v.get("type").and_then(Value::as_str) {
            // El último gana; vacío equivale a quitar el nombre.
            Some("custom-title") => self.personalizado = texto("customTitle"),
            Some("summary") => self.resumen = texto("summary"),
            Some("ai-title") => self.ia = texto("aiTitle"),
            Some(tipo @ ("user" | "assistant")) => {
                if self.cwd.is_none() {
                    self.cwd = texto("cwd");
                }
                // Fuera de un repositorio el CLI anota «HEAD».
                if v.get("gitBranch").is_some() {
                    self.rama = texto("gitBranch").filter(|r| r != "HEAD");
                }
                let interna = ["isMeta", "isSidechain"]
                    .iter()
                    .any(|k| v.get(k).and_then(Value::as_bool) == Some(true));
                if self.prompt.is_none() && tipo == "user" && !interna {
                    match v.pointer("/message/content").and_then(prompt) {
                        Some(p) if p.starts_with('/') && !p.contains(char::is_whitespace) => {
                            self.comando.get_or_insert(p);
                        }
                        p => self.prompt = p,
                    }
                }
            }
            _ => {}
        }
    }
}

/// Texto escrito por el usuario; `None` si la línea es un resultado de
/// herramienta o un aviso que el CLI inyecta como mensaje de usuario.
fn prompt(contenido: &Value) -> Option<String> {
    let textos: Vec<&str> = match contenido {
        Value::String(s) => vec![s],
        Value::Array(b) => b
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect(),
        _ => return None,
    };
    textos.into_iter().map(str::trim).find_map(|t| {
        if let Some(comando) = entre(t, "<command-name>", "</command-name>") {
            let args = entre(t, "<command-args>", "</command-args>").unwrap_or("");
            return Some(format!("{comando} {args}").trim().to_owned());
        }
        let inyectado = t.is_empty()
            || t.starts_with("<local-command")
            || t.starts_with("<system-reminder")
            || t.starts_with("<task-notification")
            || t.starts_with("[Request interrupted");
        (!inyectado).then(|| t.to_owned())
    })
}

fn entre<'a>(t: &'a str, abre: &str, cierra: &str) -> Option<&'a str> {
    Some(t.split_once(abre)?.1.split_once(cierra)?.0.trim())
}

fn recortar(t: &str) -> String {
    let mut palabras = String::new();
    for p in t.split_whitespace() {
        if !palabras.is_empty() {
            palabras.push(' ');
        }
        palabras.push_str(p);
        if palabras.len() > LARGO_TITULO * 4 {
            break;
        }
    }
    if palabras.chars().count() <= LARGO_TITULO {
        return palabras;
    }
    let corto: String = palabras.chars().take(LARGO_TITULO - 1).collect();
    format!("{}…", corto.trim_end())
}

/// Líneas completas del final del archivo.
fn cola(archivo: &mut File, total: u64) -> io::Result<Vec<u8>> {
    let mut largo = COLA;
    loop {
        let desde = total.saturating_sub(largo);
        let mut buf = ventana(archivo, desde, total - desde)?;
        if desde == 0 {
            return Ok(buf);
        }
        let corte = buf
            .iter()
            .position(|b| *b == b'\n')
            .map_or(buf.len(), |p| p + 1);
        if corte < buf.len() || largo >= COLA_MAX {
            return Ok(buf.split_off(corte));
        }
        largo *= 4;
    }
}

fn contar_mensajes(archivo: &mut File, total: u64) -> io::Result<u64> {
    let contar_en =
        |b: &[u8]| (contar(b, br#""type":"user""#) + contar(b, br#""type":"assistant""#)) as u64;
    let leido = MUESTRAS * MUESTRA;
    if total <= leido {
        return Ok(contar_en(&ventana(archivo, 0, total)?));
    }
    let mut n = 0;
    for i in 0..MUESTRAS {
        let desde = (total - MUESTRA) / (MUESTRAS - 1) * i;
        n += contar_en(&ventana(archivo, desde, MUESTRA)?);
    }
    Ok((n as f64 * total as f64 / leido as f64).round() as u64)
}

fn ventana(archivo: &mut File, desde: u64, largo: u64) -> io::Result<Vec<u8>> {
    archivo.seek(SeekFrom::Start(desde))?;
    let mut buf = Vec::with_capacity(largo as usize);
    archivo.take(largo).read_to_end(&mut buf)?;
    Ok(buf)
}

fn contar(pajar: &[u8], aguja: &[u8]) -> usize {
    memchr::memmem::find_iter(pajar, aguja).count()
}
