//! Núcleo de Claude Deck: sesiones de Claude Code y el modelo de actividad de
//! agentes que pinta la UI.

pub mod actividad;
pub mod diff;
pub mod modelo;
pub mod sesion;

pub use actividad::{Actividad, Cambio};
pub use modelo::*;
pub use sesion::{Comando, Decision, Evento, Lanzador, OpcionesDeck, Sesion};
