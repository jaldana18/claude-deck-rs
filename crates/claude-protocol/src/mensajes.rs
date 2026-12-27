//! Mensajes que el CLI escribe en stdout en modo `--output-format stream-json`.
//!
//! El protocolo no está documentado y cambia entre versiones del CLI, así que el
//! parseo es tolerante: un tipo o subtipo desconocido, o uno conocido cuya forma
//! cambió, se conserva como JSON crudo en lugar de romper la sesión.

use std::collections::HashMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::control::{PeticionEntrante, RespuestaControl};

#[derive(Debug, Clone, PartialEq)]
pub enum Mensaje {
    Sistema(Sistema),
    Asistente(MensajeAsistente),
    Usuario(MensajeUsuario),
    Stream(EventoStream),
    Resultado(Resultado),
    LimiteUso(Value),
    PeticionControl(PeticionEntrante),
    RespuestaControl(RespuestaControl),
    /// El CLI retira una petición de control que nos hizo (p. ej. un permiso
    /// que dejó de hacer falta porque el turno se interrumpió).
    CancelarControl {
        request_id: String,
    },
    Otro(MensajeOtro),
}

/// Mensaje que no supimos interpretar. `motivo` es `None` si el tipo es
/// desconocido y trae el error de serde si el tipo es conocido pero su forma no.
#[derive(Debug, Clone, PartialEq)]
pub struct MensajeOtro {
    pub valor: Value,
    pub motivo: Option<String>,
}

/// Parsea una línea de stdout. Solo falla si la línea no es JSON.
pub fn parsear_linea(linea: &str) -> Result<Mensaje, serde_json::Error> {
    Ok(Mensaje::desde_valor(serde_json::from_str(linea)?))
}

fn convertir<T: DeserializeOwned>(valor: &Value) -> Result<T, serde_json::Error> {
    T::deserialize(valor)
}

fn cadena<'a>(valor: &'a Value, clave: &str) -> &'a str {
    valor.get(clave).and_then(Value::as_str).unwrap_or("")
}

impl Mensaje {
    pub fn desde_valor(valor: Value) -> Self {
        let resultado = match cadena(&valor, "type") {
            "system" => Sistema::desde_valor(&valor).map(Mensaje::Sistema),
            "assistant" => convertir(&valor).map(Mensaje::Asistente),
            "user" => convertir(&valor).map(Mensaje::Usuario),
            "stream_event" => convertir(&valor).map(Mensaje::Stream),
            "result" => convertir(&valor).map(Mensaje::Resultado),
            "rate_limit_event" => Ok(Mensaje::LimiteUso(valor.clone())),
            "control_request" => {
                PeticionEntrante::desde_valor(&valor).map(Mensaje::PeticionControl)
            }
            "control_response" => {
                RespuestaControl::desde_valor(&valor).map(Mensaje::RespuestaControl)
            }
            "control_cancel_request" => Ok(Mensaje::CancelarControl {
                request_id: cadena(&valor, "request_id").to_owned(),
            }),
            _ => {
                return Mensaje::Otro(MensajeOtro {
                    valor,
                    motivo: None,
                });
            }
        };
        resultado.unwrap_or_else(|e| {
            Mensaje::Otro(MensajeOtro {
                valor,
                motivo: Some(e.to_string()),
            })
        })
    }

    /// Id de sesión de Claude Code, si el mensaje lo trae.
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Mensaje::Sistema(Sistema::Init(i)) => Some(i.session_id.as_str()),
            Mensaje::Asistente(m) => m.session_id.as_deref(),
            Mensaje::Usuario(m) => m.session_id.as_deref(),
            Mensaje::Stream(m) => m.session_id.as_deref(),
            Mensaje::Resultado(r) => r.session_id.as_deref(),
            _ => None,
        }
        .filter(|s| !s.is_empty())
    }

    /// `tool_use_id` del subagente que produjo el mensaje; `None` si es del
    /// agente principal. Es la arista del árbol de agentes.
    pub fn parent_tool_use_id(&self) -> Option<&str> {
        match self {
            Mensaje::Asistente(m) => m.parent_tool_use_id.as_deref(),
            Mensaje::Usuario(m) => m.parent_tool_use_id.as_deref(),
            Mensaje::Stream(m) => m.parent_tool_use_id.as_deref(),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- system

#[derive(Debug, Clone, PartialEq)]
pub enum Sistema {
    Init(Init),
    Estado(Estado),
    TareaIniciada(TareaIniciada),
    TareaProgreso(TareaProgreso),
    TareaActualizada(TareaActualizada),
    TareaNotificacion(TareaNotificacion),
    LimiteCompactacion(LimiteCompactacion),
    ReintentoApi(ReintentoApi),
    Otro { subtipo: String, valor: Value },
}

impl Sistema {
    fn desde_valor(valor: &Value) -> Result<Self, serde_json::Error> {
        Ok(match cadena(valor, "subtype") {
            "init" => Sistema::Init(convertir(valor)?),
            "status" => Sistema::Estado(convertir(valor)?),
            "task_started" => Sistema::TareaIniciada(convertir(valor)?),
            "task_progress" => Sistema::TareaProgreso(convertir(valor)?),
            "task_updated" => Sistema::TareaActualizada(convertir(valor)?),
            "task_notification" => Sistema::TareaNotificacion(convertir(valor)?),
            "compact_boundary" => Sistema::LimiteCompactacion(convertir(valor)?),
            "api_retry" => Sistema::ReintentoApi(convertir(valor)?),
            otro => Sistema::Otro {
                subtipo: otro.to_owned(),
                valor: valor.clone(),
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Init {
    pub session_id: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default, rename = "permissionMode")]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub mcp_servers: Vec<ServidorMcp>,
    #[serde(default)]
    pub slash_commands: Vec<String>,
    #[serde(default)]
    pub agents: Vec<Value>,
    #[serde(default)]
    pub skills: Vec<Value>,
    #[serde(default)]
    pub claude_code_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ServidorMcp {
    pub name: String,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Estado {
    /// `requesting`, `compacting`… o `null` cuando vuelve a reposo.
    #[serde(default)]
    pub status: Option<String>,
    /// Presente cuando el mensaje anuncia un cambio de modo (también los que
    /// hace el CLI por su cuenta, como al salir del modo plan).
    #[serde(default, rename = "permissionMode")]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct UsoTarea {
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default)]
    pub tool_uses: u64,
    #[serde(default)]
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TareaIniciada {
    pub task_id: String,
    /// Id del `tool_use` de `Agent`/`Task` que lanzó la tarea.
    #[serde(default)]
    pub tool_use_id: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub subagent_type: Option<String>,
    #[serde(default)]
    pub task_type: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub spawn_depth: Option<u32>,
    #[serde(default)]
    pub is_backgrounded: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TareaProgreso {
    pub task_id: String,
    #[serde(default)]
    pub tool_use_id: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub usage: Option<UsoTarea>,
    #[serde(default)]
    pub last_tool_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TareaActualizada {
    pub task_id: String,
    /// Campos cambiados (`status`, `end_time`…); el conjunto varía por versión.
    #[serde(default)]
    pub patch: Value,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TareaNotificacion {
    pub task_id: String,
    #[serde(default)]
    pub tool_use_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub output_file: Option<String>,
    #[serde(default)]
    pub usage: Option<UsoTarea>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LimiteCompactacion {
    #[serde(default)]
    pub compact_metadata: Option<Value>,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ReintentoApi {
    #[serde(default)]
    pub attempt: Option<u32>,
    #[serde(default)]
    pub max_retries: Option<u32>,
    #[serde(default)]
    pub retry_delay_ms: Option<u64>,
    #[serde(default)]
    pub error_status: Option<u16>,
    #[serde(default)]
    pub error: Option<Value>,
}

// ---------------------------------------------------------------- assistant / user

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MensajeAsistente {
    pub message: MensajeApi,
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub uuid: Option<String>,
    #[serde(default)]
    pub error: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MensajeApi {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub content: Vec<Bloque>,
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub usage: Option<Uso>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MensajeUsuario {
    pub message: MensajeUsuarioApi,
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub uuid: Option<String>,
    #[serde(default)]
    pub timestamp: Option<String>,
    /// Resultado estructurado de la herramienta (diff de `Edit`, archivo de
    /// `Write`…); más rico que el texto del bloque `tool_result`.
    #[serde(default)]
    pub tool_use_result: Option<Value>,
    /// Ver `meta_resultado`. Crudo para que un cambio de forma no haga perder
    /// el mensaje entero.
    #[serde(default)]
    pub tool_result_meta: Value,
}

impl MensajeUsuario {
    /// Si la llamada no llegó a ejecutarse o se cortó, y por qué.
    pub fn meta_resultado(&self, tool_use_id: &str) -> Option<MetaResultado> {
        self.tool_result_meta
            .as_array()?
            .iter()
            .filter_map(|m| MetaResultado::deserialize(m).ok())
            .find(|m| m.id == tool_use_id)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MetaResultado {
    pub id: String,
    /// `interrupted`, `user-rejected`…
    #[serde(default)]
    pub non_execution_kind: Option<String>,
    /// `task_stopped`, `stopped_during_run`…
    #[serde(default)]
    pub call_ended: Option<String>,
    #[serde(default)]
    pub stop_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MensajeUsuarioApi {
    #[serde(default)]
    pub content: Contenido,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Contenido {
    Texto(String),
    Bloques(Vec<Bloque>),
}

impl Default for Contenido {
    fn default() -> Self {
        Contenido::Bloques(Vec::new())
    }
}

impl Contenido {
    pub fn bloques(&self) -> &[Bloque] {
        match self {
            Contenido::Bloques(b) => b,
            Contenido::Texto(_) => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Bloque {
    Texto {
        texto: String,
    },
    Pensamiento {
        texto: String,
    },
    UsoHerramienta {
        id: String,
        nombre: String,
        entrada: Value,
    },
    ResultadoHerramienta {
        tool_use_id: String,
        /// Texto o lista de bloques, según la herramienta.
        contenido: Value,
        es_error: bool,
    },
    Otro(Value),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum BloqueCrudo {
    Text {
        text: String,
    },
    Thinking {
        #[serde(default)]
        thinking: String,
    },
    ToolUse {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        #[serde(default)]
        content: Value,
        #[serde(default)]
        is_error: bool,
    },
}

impl<'de> Deserialize<'de> for Bloque {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let valor = Value::deserialize(d)?;
        Ok(match BloqueCrudo::deserialize(&valor) {
            Ok(BloqueCrudo::Text { text }) => Bloque::Texto { texto: text },
            Ok(BloqueCrudo::Thinking { thinking }) => Bloque::Pensamiento { texto: thinking },
            Ok(BloqueCrudo::ToolUse { id, name, input }) => Bloque::UsoHerramienta {
                id,
                nombre: name,
                entrada: input,
            },
            Ok(BloqueCrudo::ToolResult {
                tool_use_id,
                content,
                is_error,
            }) => Bloque::ResultadoHerramienta {
                tool_use_id,
                contenido: content,
                es_error: is_error,
            },
            Err(_) => Bloque::Otro(valor),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Uso {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_creation_input_tokens: u64,
    #[serde(default)]
    pub cache_read_input_tokens: u64,
    #[serde(default)]
    pub cache_creation: Option<CreacionCache>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CreacionCache {
    pub ephemeral_5m_input_tokens: u64,
    pub ephemeral_1h_input_tokens: u64,
}

impl Uso {
    /// Tokens de entrada que ocupan contexto, contando la caché.
    pub fn entrada_total(&self) -> u64 {
        self.input_tokens + self.cache_creation_input_tokens + self.cache_read_input_tokens
    }
}

// ---------------------------------------------------------------- stream_event

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct EventoStream {
    /// Evento de streaming de la API de Anthropic, sin interpretar.
    pub event: Value,
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
}

impl EventoStream {
    pub fn tipo(&self) -> &str {
        cadena(&self.event, "type")
    }

    /// Fragmento de texto de un `content_block_delta` de tipo `text_delta`.
    pub fn delta_texto(&self) -> Option<&str> {
        self.delta("text_delta", "text")
    }

    pub fn delta_pensamiento(&self) -> Option<&str> {
        self.delta("thinking_delta", "thinking")
    }

    fn delta(&self, tipo: &str, campo: &str) -> Option<&str> {
        if self.tipo() != "content_block_delta" {
            return None;
        }
        let delta = self.event.get("delta")?;
        (cadena(delta, "type") == tipo)
            .then(|| delta.get(campo).and_then(Value::as_str))
            .flatten()
    }
}

// ---------------------------------------------------------------- result

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Resultado {
    /// `success`, `error_during_execution` (también tras `interrupt`),
    /// `error_max_turns`, `error_max_budget_usd`…
    pub subtype: String,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub duration_api_ms: Option<u64>,
    #[serde(default)]
    pub num_turns: Option<u32>,
    #[serde(default)]
    pub total_cost_usd: Option<f64>,
    #[serde(default)]
    pub stop_reason: Option<String>,
    /// `completed`, `aborted_streaming`, `aborted_tools`, `max_turns`…
    #[serde(default)]
    pub terminal_reason: Option<String>,
    #[serde(default)]
    pub usage: Option<Uso>,
    #[serde(default, rename = "modelUsage")]
    pub model_usage: HashMap<String, UsoModelo>,
    #[serde(default)]
    pub permission_denials: Vec<Value>,
}

impl Resultado {
    /// El turno lo cortó el usuario, no un fallo: el `subtype` es
    /// `error_during_execution` en los dos casos.
    pub fn es_interrupcion(&self) -> bool {
        self.terminal_reason
            .as_deref()
            .is_some_and(|r| r.starts_with("aborted_"))
    }

    pub fn es_exito(&self) -> bool {
        self.subtype == "success" && !self.is_error
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UsoModelo {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub cache_creation_input_tokens: u64,
    #[serde(rename = "cacheCreationEphemeral1hInputTokens")]
    pub cache_creation_1h: u64,
    #[serde(rename = "costUSD")]
    pub cost_usd: f64,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
}
