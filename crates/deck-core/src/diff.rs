//! Diff de las herramientas de edición, a partir del `structuredPatch` que el
//! CLI ya incluye en `tool_use_result`.

use serde::Serialize;
use std::path::Path;

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fragmento {
    pub inicio_viejo: u64,
    pub inicio_nuevo: u64,
    pub lineas: Vec<LineaDiff>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum LineaDiff {
    Contexto(String),
    Quitada(String),
    Agregada(String),
}

pub fn desde_detalle(detalle: &Value) -> Option<Vec<Fragmento>> {
    let parches = detalle.get("structuredPatch")?.as_array()?;
    Some(
        parches
            .iter()
            .map(|p| Fragmento {
                inicio_viejo: p.get("oldStart").and_then(Value::as_u64).unwrap_or(0),
                inicio_nuevo: p.get("newStart").and_then(Value::as_u64).unwrap_or(0),
                lineas: p
                    .get("lines")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(linea)
                    .collect(),
            })
            .collect(),
    )
}

const CONTEXTO: usize = 3;
const MAX_ARCHIVO: u64 = 8 * 1024 * 1024;

/// Reconstruye el `structuredPatch` de un `Edit` ya aplicado mirando dónde
/// quedó el texto nuevo. `None` si no se puede saber con certeza.
pub fn detalle_de_edicion(entrada: &Value, cwd: &Path) -> Option<Value> {
    let ruta = cwd.join(entrada.get("file_path")?.as_str()?);
    if std::fs::metadata(&ruta).ok()?.len() > MAX_ARCHIVO {
        return None;
    }
    let actual = std::fs::read_to_string(&ruta).ok()?;
    parche_de_edicion(entrada, &actual)
}

fn parche_de_edicion(entrada: &Value, actual: &str) -> Option<Value> {
    let texto = |k: &str| Some(entrada.get(k)?.as_str()?.replace("\r\n", "\n"));
    let (vieja, nueva) = (texto("old_string")?, texto("new_string")?);
    let actual = actual.replace("\r\n", "\n");
    if vieja.is_empty() || nueva.is_empty() {
        return None;
    }
    let sitios: Vec<usize> = actual.match_indices(&nueva).map(|(i, _)| i).collect();
    // Si el texto nuevo ya estaba en otra parte, no se sabe cuál es el editado.
    if sitios.len() != 1 {
        return None;
    }
    let (desde, hasta) = (sitios[0], sitios[0] + nueva.len());
    let inicio = actual[..desde].rfind('\n').map_or(0, |i| i + 1);
    let fin = actual[hasta..]
        .find('\n')
        .map_or(actual.len(), |i| hasta + i);
    let bloque_viejo = format!("{}{vieja}{}", &actual[inicio..desde], &actual[hasta..fin]);
    let viejas: Vec<&str> = bloque_viejo.split('\n').collect();
    let nuevas: Vec<&str> = actual[inicio..fin].split('\n').collect();

    let comun = |a: &mut dyn Iterator<Item = (&&str, &&str)>| a.take_while(|(x, y)| x == y).count();
    let antes = comun(&mut viejas.iter().zip(&nuevas));
    let tope = viejas.len().min(nuevas.len()) - antes;
    let despues = comun(&mut viejas.iter().rev().zip(nuevas.iter().rev())).min(tope);

    let todas: Vec<&str> = actual.lines().collect();
    let primera = actual[..inicio].matches('\n').count() + antes;
    let ultima = primera + nuevas.len() - antes - despues;
    let ini_ctx = primera.saturating_sub(CONTEXTO);
    let fin_ctx = (ultima + CONTEXTO).min(todas.len());
    let previas = todas.get(ini_ctx..primera)?;
    let siguientes = todas.get(ultima.min(fin_ctx)..fin_ctx)?;
    let quitadas = &viejas[antes..viejas.len() - despues];
    let agregadas = &nuevas[antes..nuevas.len() - despues];
    let con = |s: &str, l: &[&str]| l.iter().map(|x| format!("{s}{x}")).collect::<Vec<_>>();
    let ctx = previas.len() + siguientes.len();
    let lineas = [
        con(" ", previas),
        con("-", quitadas),
        con("+", agregadas),
        con(" ", siguientes),
    ]
    .concat();
    Some(json!({ "structuredPatch": [{
        "oldStart": ini_ctx + 1,
        "oldLines": ctx + quitadas.len(),
        "newStart": ini_ctx + 1,
        "newLines": ctx + agregadas.len(),
        "lines": lineas,
    }] }))
}

fn linea(s: &str) -> LineaDiff {
    match s.split_at_checked(1) {
        Some(("-", resto)) => LineaDiff::Quitada(resto.to_owned()),
        Some(("+", resto)) => LineaDiff::Agregada(resto.to_owned()),
        Some((" ", resto)) => LineaDiff::Contexto(resto.to_owned()),
        _ => LineaDiff::Contexto(s.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn interpreta_structured_patch() {
        let d = json!({"structuredPatch":[{"oldStart":1,"oldLines":3,"newStart":1,"newLines":3,
            "lines":[" uno","-dos","+DOS"," tres"]}]});
        let f = desde_detalle(&d).unwrap();
        assert_eq!(
            f[0].lineas,
            vec![
                LineaDiff::Contexto("uno".into()),
                LineaDiff::Quitada("dos".into()),
                LineaDiff::Agregada("DOS".into()),
                LineaDiff::Contexto("tres".into()),
            ]
        );
    }

    #[test]
    fn reconstruye_el_parche_de_una_edicion() {
        let e = json!({"old_string":"dos","new_string":"DOS\nmás"});
        let p = parche_de_edicion(&e, "a\r\nb\r\nc\r\nuno DOS\r\nmás fin\r\nz\r\n").unwrap();
        let h = &p["structuredPatch"][0];
        assert_eq!(
            (h["oldStart"].as_u64(), h["oldLines"].as_u64()),
            (Some(1), Some(5))
        );
        assert_eq!(h["newLines"], 6);
        assert_eq!(
            h["lines"],
            json!([
                " a",
                " b",
                " c",
                "-uno dos fin",
                "+uno DOS",
                "+más fin",
                " z"
            ])
        );

        // Insertar un comentario encima solo marca la línea nueva.
        let e = json!({"old_string":"fn x()","new_string":"/// Doc\nfn x()"});
        let p = parche_de_edicion(&e, "1\n2\n3\n4\n/// Doc\nfn x()\n").unwrap();
        let h = &p["structuredPatch"][0];
        assert_eq!(h["newStart"], 2);
        assert_eq!(h["lines"], json!([" 2", " 3", " 4", "+/// Doc", " fn x()"]));
    }

    #[test]
    fn una_edicion_ambigua_no_inventa_lineas() {
        let e = json!({"old_string":"a","new_string":"b"});
        assert!(parche_de_edicion(&e, "b\nb\n").is_none());
        assert!(parche_de_edicion(&e, "zzz\n").is_none());
        let borrado = json!({"old_string":"a","new_string":""});
        assert!(parche_de_edicion(&borrado, "x").is_none());
    }

    #[test]
    fn sin_parche_no_hay_diff() {
        assert!(desde_detalle(&json!({"type":"text"})).is_none());
    }
}
