//! Modelo de vista de la actividad de una sesión: lo que la UI pinta.
//! Todo es serializable para poder enviarlo más adelante a un cliente remoto.

use std::collections::BTreeMap;

use claude_protocol::ModoPermisos;
use serde::Serialize;
use serde_json::Value;

/// `PRINCIPAL` o el `tool_use_id` de la llamada `Agent`/`Task` que lanzó al
/// subagente.
pub type IdAgente = String;
pub const PRINCIPAL: &str = "principal";

/// Tiempo que algo estuvo parado esperando a que el usuario respondiera a un
/// permiso o a una pregunta.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Espera {
    pub acumulada_ms: u64,
    /// Inicio de la espera en curso.
    pub desde_ms: Option<u64>,
}

impl Espera {
    pub(crate) fn poner(&mut self, esperando: bool, ms: u64) {
        match (esperando, self.desde_ms) {
            (true, None) => self.desde_ms = Some(ms),
            (false, Some(desde)) => {
                self.acumulada_ms += ms.saturating_sub(desde);
                self.desde_ms = None;
            }
            _ => {}
        }
    }

    pub fn total_ms(&self, ahora_ms: u64) -> u64 {
        self.acumulada_ms + self.desde_ms.map_or(0, |d| ahora_ms.saturating_sub(d))
    }
}

/// Totales de una herramienta, incluidas las llamadas que ya salieron de
/// memoria.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TotalHerramienta {
    pub llamadas: u64,
    /// Llamadas que terminaron en error (no cuenta denegadas ni interrumpidas).
    pub errores: u64,
    /// Suma de las terminadas, sin la espera de permisos.
    pub duracion_ms: u64,
}

pub type TotalesHerramientas = BTreeMap<String, TotalHerramienta>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum EstadoAgente {
    Trabajando,
    /// Solo el principal: terminó el turno y espera al usuario.
    EnReposo,
    Completado,
    Fallido,
    Interrumpido,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Agente {
    pub id: IdAgente,
    pub padre: Option<IdAgente>,
    /// `subagent_type`: `general-purpose`, `Explore`, uno propio…
    pub tipo: Option<String>,
    pub descripcion: Option<String>,
    pub modelo: Option<String>,
    pub estado: EstadoAgente,
    pub tokens: u64,
    pub usos_herramientas: u64,
    /// Llamadas hechas en la sesión, incluidas las que ya salieron de memoria.
    pub llamadas_totales: u64,
    pub ultima_herramienta: Option<String>,
    pub resumen: Option<String>,
    /// Tokens que ocupa ahora su conversación.
    pub contexto_usado: u64,
    /// Se conoce al terminar el primer turno que usa su modelo.
    pub ventana_contexto: Option<u64>,
    /// Costo acumulado, actualizado al terminar cada turno. Es un reparto: el
    /// CLI solo da el costo por modelo, y aquí se divide según los tokens de
    /// cada agente. La suma de todos es el costo de la sesión.
    pub costo_estimado_usd: Option<f64>,
    pub por_herramienta: TotalesHerramientas,
    /// Corre sin bloquear a quien lo lanzó: sobrevive a `Interrumpir`.
    pub segundo_plano: bool,
    pub espera: Espera,
    pub inicio_ms: u64,
    pub fin_ms: Option<u64>,
}

impl Agente {
    pub(crate) fn nuevo(id: IdAgente, padre: Option<IdAgente>, inicio_ms: u64) -> Self {
        Agente {
            id,
            padre,
            tipo: None,
            descripcion: None,
            modelo: None,
            estado: EstadoAgente::Trabajando,
            tokens: 0,
            usos_herramientas: 0,
            llamadas_totales: 0,
            ultima_herramienta: None,
            resumen: None,
            contexto_usado: 0,
            ventana_contexto: None,
            costo_estimado_usd: None,
            por_herramienta: BTreeMap::new(),
            segundo_plano: false,
            espera: Espera::default(),
            inicio_ms,
            fin_ms: None,
        }
    }

    /// Sin contar el tiempo esperando permisos.
    pub fn duracion_ms(&self, ahora_ms: u64) -> u64 {
        let fin = self.fin_ms.unwrap_or(ahora_ms);
        fin.saturating_sub(self.inicio_ms)
            .saturating_sub(self.espera.total_ms(fin))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum EstadoTarjeta {
    /// El modelo aún está escribiendo la entrada.
    Preparando,
    EsperandoPermiso,
    Ejecutando,
    Completada,
    Fallida,
    Denegada,
    Interrumpida,
}

impl EstadoTarjeta {
    pub fn terminada(self) -> bool {
        matches!(
            self,
            EstadoTarjeta::Completada
                | EstadoTarjeta::Fallida
                | EstadoTarjeta::Denegada
                | EstadoTarjeta::Interrumpida
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mcp {
    pub servidor: String,
    pub herramienta: String,
}

/// Una llamada a herramienta (incluidas las MCP).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tarjeta {
    /// `tool_use_id`.
    pub id: String,
    pub agente: IdAgente,
    pub herramienta: String,
    pub nombre_visible: Option<String>,
    pub mcp: Option<Mcp>,
    pub entrada: Value,
    /// Contenido del `tool_result` (texto o bloques).
    pub resultado: Option<Value>,
    /// `tool_use_result`: el resultado estructurado (diff, archivo leído…).
    pub detalle: Option<Value>,
    pub estado: EstadoTarjeta,
    /// `request_id` del permiso pendiente, si lo hay.
    pub permiso: Option<String>,
    /// La llamada lanza un subagente cuyo `IdAgente` es este `id`.
    pub lanza_agente: bool,
    pub espera: Espera,
    pub inicio_ms: u64,
    pub fin_ms: Option<u64>,
}

impl Tarjeta {
    /// Sin contar el tiempo esperando permisos.
    pub fn duracion_ms(&self, ahora_ms: u64) -> u64 {
        let fin = self.fin_ms.unwrap_or(ahora_ms);
        fin.saturating_sub(self.inicio_ms)
            .saturating_sub(self.espera.total_ms(fin))
    }

    /// Diff de `Edit`/`Write`/`MultiEdit` tal como lo calcula el CLI.
    pub fn diff(&self) -> Option<Vec<crate::diff::Fragmento>> {
        crate::diff::desde_detalle(self.detalle.as_ref()?)
    }
}

/// Permiso pendiente, tal como lo muestra la tarjeta.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Permiso {
    pub request_id: String,
    pub tool_use_id: String,
    pub agente: IdAgente,
    pub herramienta: String,
    pub nombre_visible: Option<String>,
    pub mcp: Option<Mcp>,
    pub entrada: Value,
    pub titulo: Option<String>,
    pub descripcion: Option<String>,
    pub motivo: Option<String>,
    pub puede_permitir_siempre: bool,
    /// No preseleccionar «Permitir».
    pub preseleccionar_denegar: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Desenlace {
    Completado,
    /// Lo cortó el usuario; el CLI lo reporta igual que un error.
    Interrumpido,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResumenTurno {
    pub exito: bool,
    pub desenlace: Desenlace,
    pub subtipo: String,
    /// Sin contar `espera_ms`.
    pub duracion_ms: Option<u64>,
    /// Tiempo parado esperando respuestas del usuario.
    pub espera_ms: u64,
    /// Acumulado de la sesión.
    pub costo_usd: Option<f64>,
    /// Lo que añadió este turno.
    pub costo_turno_usd: Option<f64>,
}

/// Una entrada de la línea de tiempo, en orden de llegada.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Entrada {
    Usuario {
        texto: String,
        /// Nombres de los archivos adjuntos.
        adjuntos: Vec<String>,
        ms: u64,
    },
    /// Instrucciones que un agente le pasa a un subagente.
    Encargo {
        agente: IdAgente,
        texto: String,
        ms: u64,
    },
    Texto {
        agente: IdAgente,
        texto: String,
        ms: u64,
    },
    Pensamiento {
        agente: IdAgente,
        texto: String,
        ms: u64,
    },
    Tarjeta {
        id: String,
    },
    Compactacion {
        ms: u64,
    },
    FinTurno {
        resumen: ResumenTurno,
        ms: u64,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Salud {
    /// Modelo que respondió el último mensaje.
    pub modelo: Option<String>,
    /// Modelo con el que está configurada la sesión. Puede no coincidir con
    /// `modelo`: Haiku pasa a Sonnet en modo plan, y los plugins del usuario
    /// pueden cambiar el modelo de cada turno o subagente.
    pub modelo_sesion: Option<String>,
    /// Modo de permisos vigente según el CLI.
    pub modo_permisos: Option<ModoPermisos>,
    /// Umbral vigente (fracción de la ventana) para enviar `/compact`.
    pub autocompactar: Option<f64>,
    pub version_cli: Option<String>,
    /// Tokens de contexto del último mensaje del agente principal.
    pub contexto_usado: u64,
    pub ventana_contexto: Option<u64>,
    pub turnos: u32,
    /// Acumulado de la sesión (el CLI lo reporta acumulado en cada `result`).
    pub costo_usd: f64,
    pub compactando: bool,
}

impl Salud {
    pub fn fraccion_contexto(&self) -> Option<f64> {
        let v = self.ventana_contexto.filter(|v| *v > 0)?;
        Some(self.contexto_usado as f64 / v as f64)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TareaPlan {
    pub contenido: String,
    /// `pending`, `in_progress`, `completed`.
    pub estado: String,
    pub forma_activa: Option<String>,
}
