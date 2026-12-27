//! Estado de las pestañas de terminal a partir de los hooks de Claude Code.
//!
//! En una terminal `claude` corre con su propia interfaz y no hay protocolo
//! que escuchar. A cambio, cada proyecto puede llevar unos hooks que avisan a
//! este servidor local. Puerto y marca son distintos de los de la app
//! Electron (43117), así que las dos pueden estar instaladas a la vez.
//!
//! El acceso remoto de la app Electron usa por defecto el 43118. Por eso el
//! puerto no va escrito en los hooks: cada terminal lo lleva en `VAR_PUERTO`.

mod instalar;
mod servidor;

pub use instalar::{comando_hook, instalados, instalar, quitar};
pub use servidor::ServidorHooks;

use serde::Serialize;
use serde_json::Value;

/// Puerto preferido; si está ocupado, el servidor toma uno libre.
pub const PUERTO: u16 = 43118;
/// Va como comentario al final del comando de cada hook para reconocerlo.
pub const MARCA: &str = "claude-deck-rs";
/// Variable que `deck-pty` pone en cada terminal con el id de su pestaña.
pub const VAR_PESTANA: &str = "CLAUDE_DECK_RS_PESTANA";
/// Variable con el puerto real del servidor. Sin ella el hook no hace nada:
/// ese `claude` no corre en una terminal de esta app.
pub const VAR_PUERTO: &str = "CLAUDE_DECK_RS_PUERTO";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum EstadoTerminal {
    /// `claude` arrancó o cambió de sesión (`/clear`, `/resume`) y espera.
    Lista,
    Trabajando,
    /// Pide un permiso o lleva un rato esperando respuesta.
    Atencion,
    /// Terminó el turno.
    Terminada,
    /// `claude` se cerró; la consola sigue abierta.
    Cerrada,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventoHook {
    /// `None` si la terminal se abrió sin `de_pestana`.
    pub pestana: Option<String>,
    /// Sesión vigente: guardarla en la pestaña para retomarla con `--resume`.
    pub session_id: String,
    pub cwd: String,
    pub estado: EstadoTerminal,
    pub detalle: Option<String>,
}

/// Interpreta lo que Claude Code entrega a un hook. `None` si no es un evento
/// que cambie el estado.
pub fn interpretar(pestana: Option<&str>, v: &Value) -> Option<EventoHook> {
    let texto = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let estado = match v.get("hook_event_name")?.as_str()? {
        "SessionStart" => EstadoTerminal::Lista,
        "UserPromptSubmit" => EstadoTerminal::Trabajando,
        "Notification" => EstadoTerminal::Atencion,
        "Stop" => EstadoTerminal::Terminada,
        "SessionEnd" => EstadoTerminal::Cerrada,
        _ => return None,
    };
    Some(EventoHook {
        pestana: pestana.filter(|p| !p.is_empty()).map(str::to_owned),
        session_id: texto("session_id")?,
        cwd: texto("cwd").unwrap_or_default(),
        estado,
        detalle: (estado == EstadoTerminal::Atencion)
            .then(|| texto("message"))
            .flatten(),
    })
}
