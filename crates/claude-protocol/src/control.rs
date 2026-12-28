//! Protocolo de control: peticiones con `request_id` en ambos sentidos.
//!
//! Nosotros → CLI: `initialize`, `interrupt`, `set_permission_mode`…
//! CLI → nosotros: `can_use_tool` (permisos) y otras que no usamos.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Petición que enviamos al CLI. Se serializa como el objeto `request` de un
/// `control_request`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub enum PeticionControl {
    /// Handshake inicial: la respuesta trae modelos, comandos, agentes y cuenta.
    Initialize {
        /// Reenviar también el texto y el pensamiento de los subagentes; sin
        /// esto solo llegan sus llamadas a herramientas.
        #[serde(rename = "forwardSubagentText")]
        reenviar_texto_subagentes: bool,
        /// Declarar que se puede detener cada subagente por separado: así
        /// `interrupt` no mata los que siguen en segundo plano.
        #[serde(rename = "perTaskStopAffordance")]
        detener_por_tarea: bool,
    },
    Interrupt,
    SetPermissionMode {
        mode: ModoPermisos,
    },
    /// `None` vuelve al modelo por defecto.
    SetModel {
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    SetMaxThinkingTokens {
        max_thinking_tokens: Option<u64>,
    },
    GetContextUsage {
        /// `summary` responde con estimaciones locales, sin llamar a la API.
        detail: &'static str,
    },
    /// Cambia ajustes en vivo, solo para esta sesión (no toca `settings.json`).
    ApplyFlagSettings {
        settings: Value,
    },
    StopTask {
        task_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModoPermisos {
    Default,
    AcceptEdits,
    Plan,
    Auto,
    BypassPermissions,
}

impl ModoPermisos {
    pub fn como_str(self) -> &'static str {
        match self {
            ModoPermisos::Default => "default",
            ModoPermisos::AcceptEdits => "acceptEdits",
            ModoPermisos::Plan => "plan",
            ModoPermisos::Auto => "auto",
            ModoPermisos::BypassPermissions => "bypassPermissions",
        }
    }
}

/// `control_request` que nos manda el CLI.
#[derive(Debug, Clone, PartialEq)]
pub struct PeticionEntrante {
    pub request_id: String,
    pub peticion: PeticionDelCli,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PeticionDelCli {
    UsarHerramienta(Box<PermisoSolicitado>),
    Otra { subtipo: String, valor: Value },
}

impl PeticionEntrante {
    pub(crate) fn desde_valor(valor: &Value) -> Result<Self, serde_json::Error> {
        let request_id = valor
            .get("request_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let request = valor.get("request").cloned().unwrap_or(Value::Null);
        let subtipo = request
            .get("subtype")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let peticion = match subtipo {
            "can_use_tool" => {
                PeticionDelCli::UsarHerramienta(Box::new(PermisoSolicitado::deserialize(&request)?))
            }
            otro => PeticionDelCli::Otra {
                subtipo: otro.to_owned(),
                valor: request.clone(),
            },
        };
        Ok(PeticionEntrante {
            request_id,
            peticion,
        })
    }
}

/// Petición de permiso para usar una herramienta (`can_use_tool`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PermisoSolicitado {
    pub tool_name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub input: Value,
    #[serde(default)]
    pub tool_use_id: String,
    /// Subagente que pide el permiso; ausente si es el agente principal.
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub decision_reason: Option<String>,
    #[serde(default)]
    pub blocked_path: Option<String>,
    /// Reglas que «Permitir siempre» añadiría.
    #[serde(default)]
    pub permission_suggestions: Option<Vec<Value>>,
    #[serde(default)]
    pub mcp_server: Option<Value>,
    /// No ofrecer «Permitir siempre»: la regla sería más amplia que la petición.
    #[serde(default)]
    pub suppress_always_allow_rule: bool,
    /// No preseleccionar «Permitir».
    #[serde(default)]
    pub default_to_no: bool,
    #[serde(default)]
    pub requires_user_interaction: bool,
}

impl PermisoSolicitado {
    pub fn puede_permitir_siempre(&self) -> bool {
        !self.suppress_always_allow_rule
            && self
                .permission_suggestions
                .as_ref()
                .is_some_and(|s| !s.is_empty())
    }
}

/// Divide `mcp__<servidor>__<herramienta>`; `None` si no es una herramienta MCP.
pub fn herramienta_mcp(nombre: &str) -> Option<(&str, &str)> {
    nombre.strip_prefix("mcp__")?.split_once("__")
}

#[derive(Debug, Clone, PartialEq)]
pub enum DecisionPermiso {
    Permitir {
        /// `None` reenvía la entrada original.
        entrada: Option<Value>,
        permisos: Option<Vec<Value>>,
    },
    Denegar {
        mensaje: String,
        /// Además de denegar, detiene el turno.
        interrumpir: bool,
    },
}

impl DecisionPermiso {
    pub fn permitir() -> Self {
        DecisionPermiso::Permitir {
            entrada: None,
            permisos: None,
        }
    }

    pub fn permitir_siempre(permiso: &PermisoSolicitado) -> Self {
        DecisionPermiso::Permitir {
            entrada: None,
            permisos: permiso.permission_suggestions.clone(),
        }
    }

    /// Respuesta a `AskUserQuestion`: pregunta (texto literal) → respuesta. El
    /// CLI la espera dentro de la entrada de la herramienta.
    pub fn responder_preguntas(
        permiso: &PermisoSolicitado,
        respuestas: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        let mut entrada = permiso.input.clone();
        entrada["answers"] = respuestas
            .into_iter()
            .map(|(p, r)| (p, Value::String(r)))
            .collect::<serde_json::Map<_, _>>()
            .into();
        DecisionPermiso::Permitir {
            entrada: Some(entrada),
            permisos: None,
        }
    }

    pub fn denegar(mensaje: impl Into<String>) -> Self {
        DecisionPermiso::Denegar {
            mensaje: mensaje.into(),
            interrumpir: false,
        }
    }

    /// Cuerpo de la respuesta a `can_use_tool`, con la forma que produce el SDK.
    pub fn a_json(&self, permiso: &PermisoSolicitado) -> Value {
        let mut v = match self {
            DecisionPermiso::Permitir { entrada, permisos } => {
                let mut v = json!({
                    "behavior": "allow",
                    "updatedInput": entrada.clone().unwrap_or_else(|| permiso.input.clone()),
                });
                if let Some(p) = permisos.as_ref().filter(|p| !p.is_empty()) {
                    v["updatedPermissions"] = json!(p);
                }
                v
            }
            DecisionPermiso::Denegar {
                mensaje,
                interrumpir,
            } => {
                let mut v = json!({ "behavior": "deny", "message": mensaje });
                if *interrumpir {
                    v["interrupt"] = json!(true);
                }
                v
            }
        };
        v["toolUseID"] = json!(permiso.tool_use_id);
        v
    }
}

/// `control_response` que nos manda el CLI a una petición nuestra.
#[derive(Debug, Clone, PartialEq)]
pub struct RespuestaControl {
    pub request_id: String,
    pub resultado: Result<Value, String>,
}

impl RespuestaControl {
    pub(crate) fn desde_valor(valor: &Value) -> Result<Self, serde_json::Error> {
        #[derive(Deserialize)]
        struct Cruda {
            subtype: String,
            request_id: String,
            #[serde(default)]
            response: Value,
            #[serde(default)]
            error: Option<String>,
        }
        let c = Cruda::deserialize(valor.get("response").unwrap_or(&Value::Null))?;
        let resultado = if c.subtype == "success" {
            Ok(c.response)
        } else {
            Err(c.error.unwrap_or(c.subtype))
        };
        Ok(RespuestaControl {
            request_id: c.request_id,
            resultado,
        })
    }
}

pub(crate) fn sobre_peticion(request_id: &str, peticion: &Value) -> Value {
    json!({ "type": "control_request", "request_id": request_id, "request": peticion })
}

pub(crate) fn sobre_exito(request_id: &str, respuesta: Value) -> Value {
    json!({
        "type": "control_response",
        "response": { "subtype": "success", "request_id": request_id, "response": respuesta }
    })
}

pub(crate) fn sobre_error(request_id: &str, error: &str) -> Value {
    json!({
        "type": "control_response",
        "response": { "subtype": "error", "request_id": request_id, "error": error }
    })
}

/// Mensaje de usuario para stdin. `contenido` es la lista de bloques de la API
/// (texto, imágenes…).
pub fn mensaje_usuario(contenido: Value) -> Value {
    json!({
        "type": "user",
        "session_id": "",
        "parent_tool_use_id": null,
        "message": { "role": "user", "content": contenido }
    })
}
