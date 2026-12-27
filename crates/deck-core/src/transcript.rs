//! Repintado del historial desde el transcript local que guarda el CLI en
//! `~/.claude/projects/<proyecto>/<session-id>.jsonl`.
//!
//! El CLI no reenvía el historial al retomar con `--resume`, así que la vista
//! se reconstruye pasando las líneas del transcript por el mismo reductor.

use std::io;
use std::path::{Path, PathBuf};

use claude_protocol::Mensaje;
use serde_json::{Value, json};

use crate::actividad::Actividad;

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

pub fn repintar(ruta: &Path) -> io::Result<Actividad> {
    Ok(repintar_texto(&std::fs::read_to_string(ruta)?))
}

/// Solo la cadena principal: las líneas de subagentes (`isSidechain`) y las
/// internas (`isMeta`) se omiten. Una línea ilegible se salta.
pub fn repintar_texto(texto: &str) -> Actividad {
    let mut a = Actividad::new();
    let mut ultimo_ms = 0;
    for linea in texto.lines() {
        let Ok(v) = serde_json::from_str::<Value>(linea) else {
            continue;
        };
        let tipo = v.get("type").and_then(Value::as_str).unwrap_or("");
        if !matches!(tipo, "user" | "assistant")
            || v.get("isSidechain").and_then(Value::as_bool) == Some(true)
            || v.get("isMeta").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let ms = v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(iso_a_ms)
            .unwrap_or(ultimo_ms);
        ultimo_ms = ms;
        let mensaje = json!({
            "type": tipo,
            "message": v.get("message").cloned().unwrap_or(Value::Null),
            "parent_tool_use_id": null,
            "session_id": v.get("sessionId").cloned().unwrap_or(Value::Null),
            "uuid": v.get("uuid").cloned().unwrap_or(Value::Null),
            "tool_use_result": v.get("toolUseResult").cloned().unwrap_or(Value::Null),
        });
        a.aplicar(&Mensaje::desde_valor(mensaje), ms);
    }
    a.cerrar_abiertas(ultimo_ms);
    a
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
