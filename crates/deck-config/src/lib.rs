//! Configuración de Claude Code de un proyecto: agentes, comandos, skills,
//! hooks, MCP y CLAUDE.md, fusionando el nivel usuario (`~/.claude`) y el del
//! proyecto (`.claude/`), con activar/desactivar reversible.
//!
//! El formato en disco es el mismo que usa la app Electron (sufijo
//! `.deck-disabled`, `deck-disabled.json`, copias en `.deck-backups/`): las dos
//! apps conviven y deben ver el mismo estado.

mod escaner;
mod interruptor;
/// Edición segura de los JSON que comparten Claude Code y las apps.
pub mod json;

pub use escaner::*;
pub use interruptor::*;

use serde::Serialize;

pub const SUFIJO_DESACTIVADO: &str = ".deck-disabled";

/// Marcas de los hooks que instalan las apps de Claude Deck (la Electron y
/// esta), para mostrarlos como gestionados y no como del usuario.
pub const MARCAS_HOOK_DECK: [&str; 2] = ["claude-deck-notify", "claude-deck-rs"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Ambito {
    Usuario,
    Proyecto,
}

#[derive(Debug)]
pub struct ErrorConfig(pub String);

impl std::fmt::Display for ErrorConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ErrorConfig {}

impl From<std::io::Error> for ErrorConfig {
    fn from(e: std::io::Error) -> Self {
        ErrorConfig(e.to_string())
    }
}
