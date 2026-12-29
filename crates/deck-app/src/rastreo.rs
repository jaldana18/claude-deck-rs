//! Búsqueda en el contenido de todas las conversaciones guardadas en el PC.
//!
//! No hay índice: los transcripts suman varios GB y cambian mientras Claude
//! trabaja. Cada archivo se recorre del final al principio, por bloques, con
//! una expresión que descarta casi todo sin parsear JSON.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use deck_core::transcript::ruta_transcript;
use gpui::*;
use memchr::{memchr, memmem, memrchr};
use regex::bytes::Regex;
use serde_json::Value;

use crate::app::{Capa, Deck};
use crate::presentacion as pr;
use crate::registro::EnFondo;

pub const MINIMO: usize = 3;
const MAXIMO: usize = 40;
const BLOQUE: u64 = 4 * 1024 * 1024;
/// Una línea mayor es la salida de una herramienta, no algo que se dijo.
const LINEA_MAX: usize = 32 * 1024 * 1024;
const PAUSA: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq)]
pub struct Hallazgo {
    pub session_id: String,
    pub fragmento: String,
    pub marca: Range<usize>,
}

#[derive(Default)]
pub struct Rastreo {
    /// Lo que se está buscando, ya en `plano`.
    pub consulta: String,
    pub hallazgos: Vec<Hallazgo>,
    pub revisadas: usize,
    pub total: usize,
    pub buscando: bool,
    turno: Arc<AtomicU64>,
}

enum Aviso {
    Revisadas(usize),
    Hallado(Hallazgo),
}

impl Deck {
    /// Relanza la búsqueda si cambió lo escrito; la anterior se abandona.
    pub fn rastrear(&mut self, cx: &mut Context<Self>) {
        let q = match self.capa {
            Some(Capa::Paleta | Capa::Sesiones) => pr::plano(self.buscador.read(cx).texto().trim()),
            _ => String::new(),
        };
        let q = if q.chars().count() < MINIMO {
            String::new()
        } else {
            q
        };
        if q == self.rastreo.consulta && (self.rastreo.total > 0 || q.is_empty()) {
            return;
        }
        let turno = self.rastreo.turno.clone();
        let mio = turno.fetch_add(1, Ordering::Relaxed) + 1;
        self.rastreo = Rastreo {
            consulta: q.clone(),
            turno: turno.clone(),
            ..Default::default()
        };
        let Some(patron) = patron(&q) else { return };
        if self.sesiones.is_empty() {
            return;
        }
        self.rastreo.total = self.sesiones.len();
        self.rastreo.buscando = true;
        let sesiones: Vec<_> = self
            .sesiones
            .iter()
            .map(|s| (s.session_id.clone(), s.cwd.clone()))
            .collect();
        let (tx, rx) = async_channel::unbounded();
        let espera = cx.background_executor().timer(PAUSA);
        cx.background_executor()
            .en_fondo(async move {
                espera.await;
                let sigue = || turno.load(Ordering::Relaxed) == mio;
                let mut hallados = 0;
                for (n, (id, cwd)) in sesiones.into_iter().enumerate() {
                    if !sigue() || hallados == MAXIMO {
                        break;
                    }
                    let r = ruta_transcript(&cwd, &id)
                        .and_then(|r| buscar_en(&r, &q, &patron, &sigue).ok().flatten());
                    if let Some((fragmento, marca)) = r {
                        hallados += 1;
                        let h = Hallazgo {
                            session_id: id,
                            fragmento,
                            marca,
                        };
                        tx.try_send(Aviso::Hallado(h)).ok();
                    }
                    tx.try_send(Aviso::Revisadas(n + 1)).ok();
                }
            })
            .detach();
        cx.spawn(async move |this, cx| {
            let mut abierto = true;
            while abierto {
                let mut lote = Vec::new();
                match rx.recv().await {
                    Ok(a) => lote.push(a),
                    Err(_) => abierto = false,
                }
                while let Ok(a) = rx.try_recv() {
                    lote.push(a);
                }
                let sigue = this
                    .update(cx, |d, cx| {
                        if d.rastreo.turno.load(Ordering::Relaxed) != mio {
                            return false;
                        }
                        if !matches!(d.capa, Some(Capa::Paleta | Capa::Sesiones)) {
                            d.abandonar_rastreo();
                            return false;
                        }
                        let antes = d.rastreo.hallazgos.len();
                        for a in lote {
                            match a {
                                Aviso::Revisadas(n) => d.rastreo.revisadas = n,
                                Aviso::Hallado(h) => d.rastreo.hallazgos.push(h),
                            }
                        }
                        d.rastreo.buscando = abierto;
                        if d.rastreo.hallazgos.len() != antes {
                            d.rehacer_capa_en_su_sitio(cx);
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !sigue {
                    break;
                }
                // Sin esta pausa, miles de archivos pequeños repintan sin parar.
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
        })
        .detach();
    }

    pub fn abandonar_rastreo(&mut self) {
        self.rastreo.turno.fetch_add(1, Ordering::Relaxed);
        self.rastreo.buscando = false;
        self.rastreo.consulta.clear();
        self.rastreo.hallazgos.clear();
    }
}

/// Expresión para la palabra más larga, sin distinguir mayúsculas ni tildes.
fn patron(q: &str) -> Option<Regex> {
    let clave = q
        .split(|c: char| !c.is_alphanumeric())
        .max_by_key(|p| p.len())
        .filter(|p| !p.is_empty())?;
    let mut e = String::from("(?i)");
    for c in clave.chars() {
        match c {
            'a' => e.push_str("[aáàäâ]"),
            'e' => e.push_str("[eéèëê]"),
            'i' => e.push_str("[iíìïî]"),
            'o' => e.push_str("[oóòöô]"),
            'u' => e.push_str("[uúùüû]"),
            c => e.push(c),
        }
    }
    Regex::new(&e).ok()
}

/// La coincidencia más reciente de una conversación.
fn buscar_en(
    ruta: &Path,
    q: &str,
    patron: &Regex,
    sigue: &dyn Fn() -> bool,
) -> io::Result<Option<(String, Range<usize>)>> {
    let mut f = File::open(ruta)?;
    let mut fin = f.metadata()?.len();
    // Principio de una línea que empieza en un bloque anterior.
    let mut resto: Vec<u8> = Vec::new();
    while fin > 0 {
        if !sigue() {
            return Ok(None);
        }
        let ini = fin.saturating_sub(BLOQUE);
        let mut b = vec![0; (fin - ini) as usize];
        f.seek(SeekFrom::Start(ini))?;
        f.read_exact(&mut b)?;
        b.append(&mut resto);
        fin = ini;
        let desde = match (ini, memchr(b'\n', &b)) {
            (0, _) => 0,
            (_, Some(n)) => n + 1,
            (_, None) => b.len(),
        };
        let mut hasta = usize::MAX;
        let golpes: Vec<usize> = patron.find_iter(&b[desde..]).map(|m| m.start()).collect();
        for g in golpes.into_iter().rev().map(|g| g + desde) {
            if g >= hasta {
                continue;
            }
            hasta = memrchr(b'\n', &b[..g]).map_or(desde, |n| (n + 1).max(desde));
            let final_ = memchr(b'\n', &b[g..]).map_or(b.len(), |n| g + n);
            if let Some(r) = dicho(&b[hasta..final_]).and_then(|t| fragmento(&t, q)) {
                return Ok(Some(r));
            }
        }
        b.truncate(desde);
        if b.len() < LINEA_MAX {
            resto = b;
        }
    }
    Ok(None)
}

/// Texto del usuario o de Claude en una línea del transcript.
fn dicho(linea: &[u8]) -> Option<String> {
    let hay = |x: &[u8]| memmem::find(linea, x).is_some();
    if linea.len() > LINEA_MAX || !(hay(br#""type":"text""#) || hay(br#""content":""#)) {
        return None;
    }
    let v: Value = serde_json::from_slice(linea).ok()?;
    let interna = ["isMeta", "isSidechain"]
        .iter()
        .any(|k| v.get(k).and_then(Value::as_bool) == Some(true));
    if interna || !matches!(v.get("type")?.as_str()?, "user" | "assistant") {
        return None;
    }
    let t = match v.pointer("/message/content")? {
        Value::String(s) => s.clone(),
        Value::Array(b) => b
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" "),
        _ => return None,
    };
    pr::es_mensaje(&t).then_some(t)
}

/// Un renglón alrededor de lo encontrado, con el tramo que hay que resaltar.
fn fragmento(texto: &str, q: &str) -> Option<(String, Range<usize>)> {
    const ANTES: usize = 32;
    const LARGO: usize = 150;
    if !pr::coincide(texto, q) {
        return None;
    }
    let texto = texto.split_whitespace().collect::<Vec<_>>().join(" ");
    let plano = pr::plano(&texto);
    let (byte, marca) = plano.find(q).map(|b| (b, q)).or_else(|| {
        let p = q.split_whitespace().max_by_key(|p| p.len())?;
        Some((plano.find(p)?, p))
    })?;
    let i = plano[..byte].chars().count();
    let ini = i.saturating_sub(ANTES);
    let mut r = String::from(if ini > 0 { "…" } else { "" });
    let mut tramo = 0..0;
    for (n, c) in texto.chars().enumerate().skip(ini).take(LARGO) {
        if n == i {
            tramo.start = r.len();
        }
        r.push(c);
        if n + 1 == i + marca.chars().count() {
            tramo.end = r.len();
        }
    }
    tramo.end = tramo.end.max(tramo.start);
    Some((r, tramo))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn linea(tipo: &str, texto: &str) -> String {
        serde_json::json!({"type": tipo, "message": {"content": [{"type": "text", "text": texto}]}})
            .to_string()
            + "\n"
    }

    #[test]
    fn encuentra_lo_mas_reciente_sin_tildes_y_cruzando_bloques() {
        let ruta = std::env::temp_dir().join(format!("rastreo-{}.jsonl", std::process::id()));
        let relleno = linea("assistant", &"x".repeat(BLOQUE as usize + 7));
        let herramienta = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"MIGRACION"}]}}"#;
        std::fs::write(
            &ruta,
            linea("user", "la migración vieja")
                + &relleno
                + &linea("user", "Prepara la\n\nMIGRACIÓN de pagos")
                + &relleno
                + herramienta,
        )
        .unwrap();
        let q = "pagos migracion";
        let r = buscar_en(&ruta, q, &patron(q).unwrap(), &|| true).unwrap();
        let q2 = "vieja";
        let r2 = buscar_en(&ruta, q2, &patron(q2).unwrap(), &|| true).unwrap();
        std::fs::remove_file(&ruta).ok();
        let (f, m) = r.unwrap();
        assert_eq!(f, "Prepara la MIGRACIÓN de pagos");
        assert_eq!(&f[m], "MIGRACIÓN");
        assert_eq!(r2.unwrap().0, "la migración vieja");
    }
}
