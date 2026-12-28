//! Protocolo stream-json del CLI de Claude Code.
//!
//! Reimplementa en Rust lo que hace el Agent SDK de TypeScript: lanzar `claude`
//! con `--input-format stream-json --output-format stream-json`, leer sus
//! mensajes y hablar el protocolo de control (permisos, interrupción, modo).

pub mod conexion;
pub mod control;
pub mod mensajes;
pub mod proceso;

pub use conexion::{Conexion, conectar};
pub use control::{
    DecisionPermiso, ModoPermisos, PermisoSolicitado, PeticionControl, PeticionDelCli,
    PeticionEntrante, RespuestaControl, herramienta_mcp,
};
pub use mensajes::{Bloque, Mensaje, Resultado, Sistema, parsear_linea};
pub use proceso::{FuentesConfig, OpcionesSesion, ProcesoClaude, localizar_claude};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no se encontró claude.exe (npm global ni ~/.local/bin)")]
    ClaudeNoEncontrado,
    #[error("la conexión con claude está cerrada")]
    Cerrada,
    #[error("claude rechazó la petición de control: {0}")]
    Control(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
