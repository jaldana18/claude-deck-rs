//! Lo que pasa en las sesiones contado en una línea: alimenta el registro del
//! Centro de mando y los avisos.

use std::collections::{HashSet, VecDeque};

use deck_core::{Actividad, Cambio, Desenlace, Entrada, PRINCIPAL};

use crate::presentacion::{self as pr, plural};
use crate::tema::Estado;

const REGISTRO_MAX: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clase {
    /// Lleva el `request_id` aparte, en `Suceso::permiso`.
    Permiso,
    Pregunta,
    TurnoTerminado,
    Fallo,
    Compactado,
    Agentes,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Suceso {
    pub ms: u64,
    pub pestana: String,
    pub clase: Clase,
    pub titulo: String,
    pub texto: String,
    pub permiso: Option<String>,
}

impl Suceso {
    pub fn estado(&self) -> Estado {
        match self.clase {
            Clase::Permiso | Clase::Pregunta => Estado::EsperaPermiso,
            Clase::TurnoTerminado | Clase::Compactado => Estado::Terminado,
            Clase::Fallo => Estado::Error,
            Clase::Agentes => Estado::Ejecutando,
        }
    }
}

/// Lo ya contado de una sesión, para no repetirlo con cada cambio.
#[derive(Default)]
pub struct Vistos {
    permisos: HashSet<String>,
    agentes: usize,
}

impl Vistos {
    /// Al conectar, lo que ya había no es una novedad.
    pub fn de(a: &Actividad) -> Vistos {
        Vistos {
            permisos: a.permisos.iter().map(|p| p.request_id.clone()).collect(),
            agentes: a.agentes.len(),
        }
    }

    pub fn novedades(
        &mut self,
        pestana: &str,
        nombre: &str,
        a: &Actividad,
        cambios: &[Cambio],
        ahora: u64,
    ) -> Vec<Suceso> {
        let mut r = Vec::new();
        let mut nuevo = |clase, titulo: String, texto: String, permiso| {
            r.push(Suceso {
                ms: ahora,
                pestana: pestana.to_owned(),
                clase,
                titulo,
                texto,
                permiso,
            })
        };
        for p in &a.permisos {
            if self.permisos.insert(p.request_id.clone()) {
                let clase = if p.herramienta == pr::PREGUNTA {
                    Clase::Pregunta
                } else {
                    Clase::Permiso
                };
                let titulo = if clase == Clase::Pregunta {
                    "Claude te pregunta".to_owned()
                } else {
                    pr::titulo_permiso(a, p)
                };
                nuevo(
                    clase,
                    titulo,
                    format!("{nombre}: {}", pr::objeto_permiso(p)),
                    Some(p.request_id.clone()),
                );
            }
        }
        self.permisos
            .retain(|id| a.permisos.iter().any(|p| p.request_id == *id));

        if a.agentes.len() > self.agentes {
            let n = a.agentes[self.agentes..]
                .iter()
                .filter(|g| g.id != PRINCIPAL)
                .count();
            if n > 0 {
                nuevo(
                    Clase::Agentes,
                    nombre.to_owned(),
                    format!("Lanza {}", plural(n, "subagente", "subagentes")),
                    None,
                );
            }
        }
        self.agentes = a.agentes.len();

        for c in cambios {
            let Cambio::Entrada(i) = c else { continue };
            match a.linea.get(*i) {
                Some(Entrada::FinTurno { resumen, .. }) => match resumen.desenlace {
                    Desenlace::Completado => {
                        let respuesta = pr::respuesta_desde(a, *i);
                        let ultima = respuesta.lines().rfind(|l| !l.trim().is_empty());
                        let dicho = pr::acortar(ultima.unwrap_or("Sin respuesta de texto"), 90);
                        let texto = match pr::cambios_de_turno(a, *i).len() {
                            0 => dicho,
                            n => format!(
                                "{}. {dicho}",
                                plural(n, "archivo cambiado", "archivos cambiados")
                            ),
                        };
                        nuevo(
                            Clase::TurnoTerminado,
                            format!("{nombre} terminó"),
                            texto,
                            None,
                        )
                    }
                    Desenlace::Error => nuevo(
                        Clase::Fallo,
                        format!("{nombre} se detuvo"),
                        "El turno terminó con un error".into(),
                        None,
                    ),
                    // Lo hizo el usuario: no hay nada que contarle.
                    Desenlace::Interrumpido => {}
                },
                Some(Entrada::Compactacion { .. }) => nuevo(
                    Clase::Compactado,
                    "Contexto compactado".into(),
                    nombre.to_owned(),
                    None,
                ),
                _ => {}
            }
        }
        r
    }
}

pub fn registrar(registro: &mut VecDeque<Suceso>, s: Suceso) {
    registro.push_front(s);
    registro.truncate(REGISTRO_MAX);
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_protocol::parsear_linea;

    #[test]
    fn el_fin_de_turno_se_cuenta_una_vez_y_la_interrupcion_no() {
        let mut a = Actividad::new();
        let mut v = Vistos::de(&a);
        let mut pasar = |l: &str| {
            let c = a.aplicar(&parsear_linea(l).unwrap(), 1);
            v.novedades("p", "tienda", &a, &c, 1)
        };
        assert!(
            pasar(r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Hecho.\n\nTodo pasa."}]},"parent_tool_use_id":null}"#)
                .is_empty()
        );
        let r = pasar(r#"{"type":"result","subtype":"success","is_error":false}"#);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].texto, "Todo pasa.");
        assert!(
            pasar(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"terminal_reason":"aborted_tools"}"#)
                .is_empty()
        );
    }
}
