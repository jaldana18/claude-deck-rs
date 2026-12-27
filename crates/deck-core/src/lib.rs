//! Núcleo de Claude Deck: sesiones de Claude Code y el modelo de actividad de
//! agentes que pinta la UI.

pub mod actividad;
pub mod diff;
pub mod gestor;
pub mod modelo;
pub mod sesion;
pub mod transcript;

pub use actividad::{Actividad, Cambio};
pub use gestor::{ErrorGestor, Gestor};
pub use modelo::*;
pub use sesion::{Comando, Decision, Evento, Lanzador, OpcionesDeck, Sesion};
