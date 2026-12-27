//! Reparto del costo de la sesión entre agentes.
//!
//! El CLI da tokens y costo por modelo, no por agente. De cada agente se
//! conocen los tokens de sus mensajes: con ellos se calcula su parte del costo
//! de cada modelo, y lo que no es de ningún subagente es del principal.

use std::collections::HashMap;

use claude_protocol::mensajes::{Uso, UsoModelo};

use crate::modelo::{IdAgente, PRINCIPAL};

// Precio relativo a un token de entrada. La proporción es casi la misma en
// todos los modelos; al usarse solo para repartir un total conocido, una
// diferencia desplaza algo de costo entre agentes, pero no cambia la suma.
const SALIDA: f64 = 5.0;
const CACHE_LEIDA: f64 = 0.1;
const CACHE_5M: f64 = 1.25;
const CACHE_1H: f64 = 2.0;

fn peso_uso(u: &Uso) -> f64 {
    let una_hora = u
        .cache_creation
        .as_ref()
        .map_or(0, |c| c.ephemeral_1h_input_tokens);
    peso(
        u.input_tokens,
        u.output_tokens,
        u.cache_read_input_tokens,
        u.cache_creation_input_tokens,
        una_hora,
    )
}

fn peso(entrada: u64, salida: u64, leida: u64, creada: u64, creada_1h: u64) -> f64 {
    entrada as f64
        + salida as f64 * SALIDA
        + leida as f64 * CACHE_LEIDA
        + creada.saturating_sub(creada_1h) as f64 * CACHE_5M
        + creada_1h as f64 * CACHE_1H
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsoAgente {
    por_modelo: HashMap<String, f64>,
    /// El CLI repite el mismo mensaje por cada bloque de contenido, con el uso
    /// actualizado: solo cuenta la última versión.
    ultimo: Option<(String, String, f64)>,
    /// Viene del transcript, con los tokens de salida completos.
    pub exacto: bool,
}

impl UsoAgente {
    pub fn anotar(&mut self, id: Option<&str>, modelo: &str, uso: &Uso) {
        self.exacto = false;
        let nuevo = peso_uso(uso);
        if let (Some(id), Some((previo, m, p))) = (id, &self.ultimo)
            && id == previo
            && let Some(t) = self.por_modelo.get_mut(m)
        {
            *t -= p;
        }
        *self.por_modelo.entry(modelo.to_owned()).or_default() += nuevo;
        self.ultimo = id.map(|id| (id.to_owned(), modelo.to_owned(), nuevo));
    }
}

pub fn repartir_costo(
    total_usd: f64,
    por_modelo: &HashMap<String, UsoModelo>,
    usos: &HashMap<IdAgente, UsoAgente>,
) -> HashMap<IdAgente, f64> {
    let mut costos: HashMap<IdAgente, f64> = HashMap::new();
    for (agente, uso) in usos
        .iter()
        .filter(|(a, u)| *a != PRINCIPAL && !u.por_modelo.is_empty())
    {
        let costo: f64 = uso
            .por_modelo
            .iter()
            .filter_map(|(modelo, peso_agente)| {
                let u = por_modelo.get(modelo)?;
                let total = peso(
                    u.input_tokens,
                    u.output_tokens,
                    u.cache_read_input_tokens,
                    u.cache_creation_input_tokens,
                    u.cache_creation_1h,
                );
                (total > 0.0).then(|| u.cost_usd * (peso_agente / total).min(1.0))
            })
            .sum();
        // La suma de un iterador vacío es -0.0.
        costos.insert(agente.clone(), costo.max(0.0));
    }
    let subagentes: f64 = costos.values().sum();
    costos.insert(PRINCIPAL.into(), (total_usd - subagentes).max(0.0));
    costos
}
