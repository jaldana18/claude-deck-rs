//! Núcleo de Claude Deck: sesiones de Claude Code y el modelo de actividad de
//! agentes que pinta la UI.

pub mod actividad;
pub mod adjuntos;
pub mod diff;
pub mod gestor;
pub mod modelo;
pub mod sesion;
pub mod sesiones;
pub mod transcript;
pub mod uso;

pub use actividad::{Actividad, Cambio};
pub use adjuntos::Adjunto;
pub use gestor::{ErrorGestor, Gestor};
pub use modelo::*;
pub use sesion::{Comando, Decision, Evento, Lanzador, OpcionesDeck, RespuestaPregunta, Sesion};
pub use sesiones::{OrigenTitulo, SesionEnDisco, listar_sesiones};
