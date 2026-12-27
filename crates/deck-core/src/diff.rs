//! Diff de las herramientas de edición, a partir del `structuredPatch` que el
//! CLI ya incluye en `tool_use_result`.

use serde::Serialize;
use serde_json::Value;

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
    fn sin_parche_no_hay_diff() {
        assert!(desde_detalle(&json!({"type":"text"})).is_none());
    }
}
