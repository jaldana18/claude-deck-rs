//! Repintado del historial desde el transcript local que guarda el CLI en
//! `~/.claude/projects/<proyecto>/<session-id>.jsonl`.
//!
//! El CLI no reenvía el historial al retomar con `--resume`, así que la vista
//! se reconstruye pasando las líneas del transcript por el mismo reductor.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use claude_protocol::Mensaje;
use claude_protocol::mensajes::{Bloque, UsoModelo};
use serde_json::{Value, json};

use crate::actividad::Actividad;
use crate::uso::UsoAgente;

/// Mismo criterio que el CLI: todo lo que no es alfanumérico ni `-` pasa a `-`.
pub fn codificar_proyecto(cwd: &Path) -> String {
    cwd.to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

pub fn ruta_transcript(cwd: &Path, session_id: &str) -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")?;
    Some(
        PathBuf::from(home)
            .join(".claude")
            .join("projects")
            .join(codificar_proyecto(cwd))
            .join(format!("{session_id}.jsonl")),
    )
}

/// Un transcript puede pasar de 1 GB; se repinta solo su parte final.
const MAX_PRINCIPAL: u64 = 32 * 1024 * 1024;
const MAX_SUBAGENTE: u64 = 4 * 1024 * 1024;

/// Reconstruye la actividad de una sesión guardada: la conversación, el
/// trabajo de sus subagentes, el costo y los turnos. La ventana de contexto no
/// está en el transcript: la sesión la pide al CLI al arrancar.
pub fn repintar(ruta: &Path) -> io::Result<Actividad> {
    let principal = leer_final(ruta, MAX_PRINCIPAL)?;
    let subagentes = leer_subagentes(ruta);
    let mut a = reconstruir(&principal, &subagentes);
    a.salud.turnos = contar_turnos(BufReader::new(File::open(ruta)?))?;
    Ok(a)
}

/// Como `repintar`, sin subagentes.
pub fn repintar_texto(texto: &str) -> Actividad {
    let mut a = reconstruir(texto.as_bytes(), &[]);
    a.salud.turnos = contar_turnos(texto.as_bytes()).unwrap_or(0);
    a
}

/// Transcript de un subagente (`<sesión>/subagents/agent-<task_id>.jsonl`).
struct Subagente {
    task_id: String,
    /// Llamada `Agent` que lo lanzó.
    tool_use_id: String,
    terminado: bool,
    ruta: PathBuf,
}

fn carpeta_subagentes(ruta: &Path) -> PathBuf {
    ruta.with_extension("").join("subagents")
}

fn leer_subagentes(ruta: &Path) -> Vec<Subagente> {
    let Ok(archivos) = std::fs::read_dir(carpeta_subagentes(ruta)) else {
        return Vec::new();
    };
    archivos
        .flatten()
        .filter_map(|e| {
            let nombre = e.file_name().into_string().ok()?;
            let task_id = nombre.strip_prefix("agent-")?.strip_suffix(".meta.json")?;
            let meta: Value = serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
            Some(Subagente {
                task_id: task_id.to_owned(),
                tool_use_id: meta.get("toolUseId")?.as_str()?.to_owned(),
                terminado: meta.get("finished").and_then(Value::as_bool) == Some(true),
                ruta: e.path().with_file_name(format!("agent-{task_id}.jsonl")),
            })
        })
        .collect()
}

/// Consumo de un subagente según su transcript; `None` si aún no existe.
pub fn uso_de_subagente(ruta_sesion: &Path, task_id: &str) -> Option<UsoAgente> {
    // El id viene del CLI y se usa como nombre de archivo.
    if !task_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let ruta = carpeta_subagentes(ruta_sesion).join(format!("agent-{task_id}.jsonl"));
    let mut uso = UsoAgente::default();
    let mut lector = BufReader::new(File::open(ruta).ok()?);
    let mut linea = Vec::new();
    while lector.read_until(b'\n', &mut linea).ok()? > 0 {
        if contiene(&linea, br#""type":"assistant""#)
            && let Some((Mensaje::Asistente(m), _)) = mensaje_de(&linea, Some(task_id))
            && let (Some(modelo), Some(u)) = (&m.message.model, &m.message.usage)
        {
            uso.anotar(m.message.id.as_deref(), modelo, u);
        }
        linea.clear();
    }
    uso.exacto = true;
    Some(uso)
}

fn reconstruir(principal: &[u8], subagentes: &[Subagente]) -> Actividad {
    let mut a = Actividad::new();
    let mut linea_tiempo: Vec<(u64, Mensaje)> = Vec::new();
    // Subagentes cuya llamada está en lo que se va a pintar.
    let mut visibles: Vec<&Subagente> = Vec::new();
    agregar(
        principal,
        None,
        subagentes,
        &mut linea_tiempo,
        &mut visibles,
    );
    let mut i = 0;
    while let Some(s) = visibles.get(i).copied() {
        i += 1;
        if let Ok(texto) = leer_final(&s.ruta, MAX_SUBAGENTE) {
            // Un subagente puede haber lanzado otros: se añaden a la cola.
            agregar(
                &texto,
                Some(&s.tool_use_id),
                subagentes,
                &mut linea_tiempo,
                &mut visibles,
            );
        }
    }
    // Estable: a igual instante, primero quien lanza y después el lanzado.
    linea_tiempo.sort_by_key(|(ms, _)| *ms);

    let mut ultimo_ms = 0;
    for (ms, m) in &linea_tiempo {
        a.aplicar(m, *ms);
        ultimo_ms = *ms;
    }
    for s in visibles {
        // El final de uno en segundo plano no queda en la línea de su llamada.
        if s.terminado {
            let fin = Mensaje::desde_valor(json!({
                "type": "system", "subtype": "task_updated",
                "task_id": s.task_id, "patch": {"status": "completed"},
            }));
            a.aplicar(&fin, a.fin_de(&s.tool_use_id).unwrap_or(ultimo_ms));
        }
    }
    a.cerrar_abiertas(ultimo_ms);
    if let Some((total, por_modelo)) = ultimo_costo(principal) {
        a.fijar_costo(total, &por_modelo);
    }
    a
}

fn agregar<'a>(
    texto: &[u8],
    padre: Option<&str>,
    subagentes: &'a [Subagente],
    linea_tiempo: &mut Vec<(u64, Mensaje)>,
    visibles: &mut Vec<&'a Subagente>,
) {
    let mut ultimo_ms = 0;
    for linea in texto.split(|b| *b == b'\n') {
        let Some((m, ms)) = mensaje_de(linea, padre) else {
            continue;
        };
        ultimo_ms = ms.unwrap_or(ultimo_ms);
        if let Mensaje::Asistente(x) = &m {
            for b in &x.message.content {
                if let Bloque::UsoHerramienta { id, .. } = b
                    && let Some(s) = subagentes.iter().find(|s| s.tool_use_id == *id)
                    && !visibles.iter().any(|v| v.tool_use_id == *id)
                {
                    visibles.push(s);
                }
            }
        }
        linea_tiempo.push((ultimo_ms, m));
    }
}

/// Traduce una línea del transcript al mensaje que habría llegado por stdout.
/// Se saltan las ilegibles y las internas (`isMeta`).
fn mensaje_de(linea: &[u8], padre: Option<&str>) -> Option<(Mensaje, Option<u64>)> {
    const TIPOS: [&[u8]; 3] = [
        br#""type":"user""#,
        br#""type":"assistant""#,
        br#""subtype":"compact_boundary""#,
    ];
    if !TIPOS.iter().any(|t| contiene(linea, t)) {
        return None;
    }
    let mut v: Value = serde_json::from_slice(linea).ok()?;
    let si = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
    if si("isMeta") || (padre.is_none() && si("isSidechain")) {
        return None;
    }
    let ms = v
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(iso_a_ms);
    let tipo = v.get("type")?.as_str()?.to_owned();
    let mensaje = match tipo.as_str() {
        "user" | "assistant" => json!({
            "type": tipo,
            "message": v["message"].take(),
            "parent_tool_use_id": padre,
            "session_id": v["sessionId"].take(),
            "uuid": v["uuid"].take(),
            "tool_use_result": v["toolUseResult"].take(),
        }),
        "system" => json!({ "type": "system", "subtype": v["subtype"].take() }),
        _ => return None,
    };
    Some((Mensaje::desde_valor(mensaje), ms))
}

fn ultimo_costo(texto: &[u8]) -> Option<(f64, HashMap<String, UsoModelo>)> {
    let linea = texto
        .rsplit(|b| *b == b'\n')
        .find(|l| contiene(l, br#""type":"cost-state""#))?;
    let mut v: Value = serde_json::from_slice(linea).ok()?;
    let total = v.get("totalCostUSD")?.as_f64()?;
    let modelos = serde_json::from_value(v["modelUsage"].take()).unwrap_or_default();
    Some((total, modelos))
}

/// Mensajes que abrieron un turno: los del usuario y los avisos de subagentes en
/// segundo plano, igual que se cuentan en vivo. Recorre todo el archivo sin parsearlo.
fn contar_turnos(mut lector: impl BufRead) -> io::Result<u32> {
    let mut n = 0;
    let mut linea = Vec::new();
    while lector.read_until(b'\n', &mut linea)? > 0 {
        let propia = contiene(&linea, br#""type":"user""#)
            && ![
                &br#""type":"tool_result""#[..],
                br#""isMeta":true"#,
                br#""isSidechain":true"#,
                b"[Request interrupted by user",
                b"<local-command-",
            ]
            .iter()
            .any(|t| contiene(&linea, t));
        n += u32::from(propia);
        linea.clear();
    }
    Ok(n)
}

fn contiene(linea: &[u8], aguja: &[u8]) -> bool {
    memchr::memmem::find(linea, aguja).is_some()
}

/// Últimos `max` bytes, desde el principio de una línea.
fn leer_final(ruta: &Path, max: u64) -> io::Result<Vec<u8>> {
    let mut f = File::open(ruta)?;
    let desde = f.metadata()?.len().saturating_sub(max);
    f.seek(SeekFrom::Start(desde))?;
    let mut datos = Vec::new();
    f.read_to_end(&mut datos)?;
    if desde > 0 {
        let corte = memchr::memchr(b'\n', &datos).map_or(datos.len(), |p| p + 1);
        datos.drain(..corte);
    }
    Ok(datos)
}

/// `2026-12-27T17:20:50.935Z` → milisegundos desde 1970 (solo UTC con `Z`).
pub fn iso_a_ms(s: &str) -> Option<u64> {
    let s = s.strip_suffix('Z')?;
    let (fecha, hora) = s.split_once('T')?;
    let mut f = fecha.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (f.next()??, f.next()??, f.next()??);
    let (hms, frac) = hora.split_once('.').unwrap_or((hora, "0"));
    let mut h = hms.splitn(3, ':').map(|x| x.parse::<i64>().ok());
    let (hh, mm, ss) = (h.next()??, h.next()??, h.next()??);
    let milis: i64 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    // Días desde 1970-01-01 (algoritmo days_from_civil de H. Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let dias = era * 146_097 + doe - 719_468;
    let ms = ((dias * 24 + hh) * 60 + mm) * 60_000 + ss * 1000 + milis;
    u64::try_from(ms).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modelo::{Entrada, EstadoTarjeta};

    #[test]
    fn codifica_como_el_cli() {
        assert_eq!(
            codificar_proyecto(Path::new(
                r"C:\Users\jaldana\AppData\Local\Temp\sonda-rs-17764"
            )),
            "C--Users-jaldana-AppData-Local-Temp-sonda-rs-17764"
        );
    }

    #[test]
    fn convierte_fechas_iso() {
        assert_eq!(iso_a_ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(
            iso_a_ms("2026-12-27T17:20:50.935Z"),
            Some(1_798_392_050_935)
        );
        assert_eq!(iso_a_ms("2000-02-29T12:00:00Z"), Some(951_825_600_000));
        assert_eq!(iso_a_ms("no es fecha"), None);
    }

    #[test]
    fn repinta_la_cadena_principal() {
        let t = [
            r#"{"type":"session-owner","accountUuid":"x"}"#,
            r#"{"type":"user","isSidechain":false,"timestamp":"2026-12-27T17:00:00.000Z","sessionId":"s1","message":{"role":"user","content":[{"type":"text","text":"hola"}]}}"#,
            r#"{"type":"user","isMeta":true,"timestamp":"2026-12-27T17:00:00.500Z","message":{"role":"user","content":"interno"}}"#,
            r#"{"type":"assistant","isSidechain":false,"timestamp":"2026-12-27T17:00:01.000Z","message":{"model":"claude-x","content":[{"type":"tool_use","id":"tu1","name":"Edit","input":{"file_path":"a.txt"}}]}}"#,
            r#"{"type":"user","isSidechain":false,"timestamp":"2026-12-27T17:00:02.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu1","content":"ok"}]},"toolUseResult":{"structuredPatch":[{"oldStart":1,"newStart":1,"lines":["-a","+b"]}]}}"#,
            r#"{"type":"assistant","isSidechain":true,"timestamp":"2026-12-27T17:00:03.000Z","message":{"content":[{"type":"text","text":"de un subagente"}]}}"#,
            r#"{"type":"assistant","isSidechain":false,"timestamp":"2026-12-27T17:00:04.000Z","message":{"content":[{"type":"tool_use","id":"tu2","name":"Bash","input":{}}]}}"#,
            "línea rota",
        ]
        .join("\n");
        let a = repintar_texto(&t);
        assert!(matches!(&a.linea[0], Entrada::Usuario { texto, .. } if texto == "hola"));
        let edit = a.tarjeta("tu1").unwrap();
        assert_eq!(edit.estado, EstadoTarjeta::Completada);
        assert_eq!(edit.duracion_ms(0), 1000);
        assert!(edit.diff().is_some());
        // Lo que quedó sin resultado no puede seguir «ejecutándose».
        assert_eq!(
            a.tarjeta("tu2").unwrap().estado,
            EstadoTarjeta::Interrumpida
        );
        assert!(
            !a.linea
                .iter()
                .any(|e| matches!(e, Entrada::Texto { texto, .. } if texto.contains("subagente")))
        );
        assert!(
            !a.linea
                .iter()
                .any(|e| matches!(e, Entrada::Usuario { texto, .. } if texto == "interno"))
        );
    }
}
