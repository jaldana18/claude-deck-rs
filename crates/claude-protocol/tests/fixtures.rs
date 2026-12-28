//! Tests contra capturas reales de `claude` (ver tools/sonda/sonda.mjs).

use claude_protocol::control::mensaje_usuario;
use claude_protocol::mensajes::{Bloque, Mensaje, Sistema};
use claude_protocol::{DecisionPermiso, PermisoSolicitado, PeticionControl, PeticionDelCli};
use serde_json::{Value, json};

struct Linea {
    dir: String,
    msg: Value,
}

fn cargar(nombre: &str) -> Vec<Linea> {
    let ruta = format!("{}/tests/fixtures/{nombre}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(ruta)
        .unwrap()
        .lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            Linea {
                dir: v["dir"].as_str().unwrap().to_owned(),
                msg: v["msg"].clone(),
            }
        })
        .collect()
}

fn salida(nombre: &str) -> Vec<Mensaje> {
    cargar(nombre)
        .into_iter()
        .filter(|l| l.dir == "out")
        .map(|l| Mensaje::desde_valor(l.msg))
        .collect()
}

fn permiso(m: &[Mensaje]) -> (String, PermisoSolicitado) {
    m.iter()
        .find_map(|m| match m {
            Mensaje::PeticionControl(p) => match &p.peticion {
                PeticionDelCli::UsarHerramienta(s) => Some((p.request_id.clone(), (**s).clone())),
                _ => None,
            },
            _ => None,
        })
        .expect("la captura tiene un can_use_tool")
}

#[test]
fn todo_lo_capturado_se_interpreta() {
    for f in [
        "basico.jsonl",
        "denegar.jsonl",
        "subagente.jsonl",
        "modo.jsonl",
        "preguntar.jsonl",
        "detener.jsonl",
        "interrumpir_fondo.jsonl",
        "interrumpir_herramienta.jsonl",
        "editar_subagente.jsonl",
        "mensaje_subagente.jsonl",
        "autocompactar.jsonl",
    ] {
        for m in salida(f) {
            if let Mensaje::Otro(o) = &m {
                panic!("{f}: mensaje sin interpretar ({:?}): {}", o.motivo, o.valor);
            }
        }
    }
}

#[test]
fn basico_permiso_resultado_e_interrupcion() {
    let m = salida("basico.jsonl");

    let init = m.iter().find_map(|m| match m {
        Mensaje::Sistema(Sistema::Init(i)) => Some(i),
        _ => None,
    });
    let init = init.expect("hay init");
    assert!(!init.session_id.is_empty());
    assert!(init.tools.iter().any(|t| t == "Write"));

    // El permiso corresponde al tool_use que el asistente acababa de emitir.
    let (_, p) = permiso(&m);
    assert_eq!(p.tool_name, "Write");
    let tool_use = m.iter().find_map(|m| match m {
        Mensaje::Asistente(a) => a.message.content.iter().find_map(|b| match b {
            Bloque::UsoHerramienta { id, nombre, .. } if nombre == "Write" => Some(id.clone()),
            _ => None,
        }),
        _ => None,
    });
    assert_eq!(tool_use.as_deref(), Some(p.tool_use_id.as_str()));
    assert!(p.puede_permitir_siempre());

    let resultados: Vec<_> = m
        .iter()
        .filter_map(|m| match m {
            Mensaje::Resultado(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(resultados.len(), 2);
    assert!(resultados[0].es_exito());
    assert!(resultados[0].total_cost_usd.unwrap() > 0.0);
    // Tras `interrupt` el turno se cierra como error_during_execution.
    assert_eq!(resultados[1].subtype, "error_during_execution");
    assert!(!resultados[1].model_usage.is_empty());

    // Las tres peticiones de control nuestras recibieron éxito.
    let exitos = m
        .iter()
        .filter(|m| matches!(m, Mensaje::RespuestaControl(r) if r.resultado.is_ok()))
        .count();
    assert_eq!(exitos, 3);

    assert!(
        m.iter()
            .any(|m| matches!(m, Mensaje::Stream(s) if s.tipo() == "content_block_delta"))
    );
}

#[test]
fn las_peticiones_que_escribimos_coinciden_con_las_de_la_sonda() {
    let lineas = cargar("basico.jsonl");
    let entradas: Vec<&Value> = lineas
        .iter()
        .filter(|l| l.dir == "in")
        .map(|l| &l.msg)
        .collect();
    let peticiones: Vec<&Value> = entradas
        .iter()
        .filter(|v| v["type"] == "control_request")
        .map(|v| &v["request"])
        .collect();
    assert_eq!(peticiones[0]["subtype"], "initialize");
    assert_eq!(
        serde_json::to_value(PeticionControl::Initialize {
            reenviar_texto_subagentes: true,
            detener_por_tarea: true
        })
        .unwrap(),
        serde_json::json!({"subtype": "initialize", "forwardSubagentText": true,
            "perTaskStopAffordance": true})
    );
    assert_eq!(
        *peticiones[1],
        serde_json::to_value(PeticionControl::SetPermissionMode {
            mode: claude_protocol::ModoPermisos::Plan
        })
        .unwrap()
    );
    assert_eq!(
        *peticiones[2],
        serde_json::to_value(PeticionControl::Interrupt).unwrap()
    );

    let usuario = entradas.iter().find(|v| v["type"] == "user").unwrap();
    assert_eq!(
        **usuario,
        mensaje_usuario(usuario["message"]["content"].clone())
    );

    // La respuesta de permiso que generamos es idéntica a la que aceptó el CLI.
    let (_, p) = permiso(&salida("basico.jsonl"));
    let respuesta = entradas
        .iter()
        .find(|v| v["type"] == "control_response")
        .unwrap();
    assert_eq!(
        respuesta["response"]["response"],
        DecisionPermiso::permitir().a_json(&p)
    );
}

#[test]
fn denegar_genera_la_respuesta_que_acepto_el_cli() {
    let lineas = cargar("denegar.jsonl");
    let m = salida("denegar.jsonl");
    let (_, p) = permiso(&m);
    let enviada = lineas
        .iter()
        .find(|l| l.dir == "in" && l.msg["type"] == "control_response")
        .unwrap();
    assert_eq!(
        enviada.msg["response"]["response"],
        DecisionPermiso::denegar("Denegado por la sonda").a_json(&p)
    );
    // El modelo recibió el rechazo como tool_result con error.
    let rechazo = m.iter().any(|m| match m {
        Mensaje::Usuario(u) => u.message.content.bloques().iter().any(|b| {
            matches!(b, Bloque::ResultadoHerramienta { tool_use_id, es_error: true, .. } if *tool_use_id == p.tool_use_id)
        }),
        _ => false,
    });
    assert!(rechazo);
}

#[test]
fn subagente_se_enlaza_por_parent_tool_use_id() {
    let m = salida("subagente.jsonl");
    let id_agente = m
        .iter()
        .find_map(|m| match m {
            Mensaje::Asistente(a) if a.parent_tool_use_id.is_none() => {
                a.message.content.iter().find_map(|b| match b {
                    Bloque::UsoHerramienta { id, nombre, .. }
                        if nombre == "Agent" || nombre == "Task" =>
                    {
                        Some(id.clone())
                    }
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("el agente principal lanza un subagente");

    let iniciada = m.iter().find_map(|m| match m {
        Mensaje::Sistema(Sistema::TareaIniciada(t)) => Some(t),
        _ => None,
    });
    let iniciada = iniciada.expect("task_started");
    assert_eq!(iniciada.tool_use_id.as_deref(), Some(id_agente.as_str()));
    assert_eq!(iniciada.subagent_type.as_deref(), Some("general-purpose"));

    // El subagente usa Glob y su mensaje cuelga del tool_use del Agent.
    let glob_del_hijo = m.iter().any(|m| match m {
        Mensaje::Asistente(a) => {
            a.parent_tool_use_id.as_deref() == Some(id_agente.as_str())
                && a.message
                    .content
                    .iter()
                    .any(|b| matches!(b, Bloque::UsoHerramienta { nombre, .. } if nombre == "Glob"))
        }
        _ => false,
    });
    assert!(glob_del_hijo);

    let notificacion = m.iter().find_map(|m| match m {
        Mensaje::Sistema(Sistema::TareaNotificacion(t)) => Some(t),
        _ => None,
    });
    let n = notificacion.expect("task_notification");
    assert_eq!(n.status.as_deref(), Some("completed"));
    assert!(n.usage.as_ref().unwrap().total_tokens > 0);
}

#[test]
fn tipos_desconocidos_no_rompen() {
    let m = Mensaje::desde_valor(json!({"type": "algo_nuevo", "x": 1}));
    assert!(matches!(m, Mensaje::Otro(o) if o.motivo.is_none()));
    let m = Mensaje::desde_valor(json!({"type": "system", "subtype": "nuevo_subtipo"}));
    assert!(matches!(m, Mensaje::Sistema(Sistema::Otro { .. })));
    // Tipo conocido con forma rota: se conserva con el motivo.
    let m = Mensaje::desde_valor(json!({"type": "result"}));
    assert!(matches!(m, Mensaje::Otro(o) if o.motivo.is_some()));
}

#[test]
fn nombres_mcp() {
    assert_eq!(
        claude_protocol::herramienta_mcp("mcp__azure-devops__wit_query"),
        Some(("azure-devops", "wit_query"))
    );
    assert_eq!(claude_protocol::herramienta_mcp("Bash"), None);
}

#[test]
fn la_respuesta_a_una_pregunta_es_la_que_acepta_el_cli() {
    let (request_id, p) = permiso(&salida("preguntar.jsonl"));
    assert_eq!(p.tool_name, "AskUserQuestion");
    let enviada = cargar("preguntar.jsonl")
        .into_iter()
        .find(|l| l.dir == "in" && l.msg["type"] == "control_response")
        .unwrap()
        .msg;
    assert_eq!(enviada["response"]["request_id"], request_id.as_str());
    let respuesta = &enviada["response"]["response"];
    let respuestas = respuesta["updatedInput"]["answers"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(p, r)| (p.clone(), r.as_str().unwrap().to_owned()));
    let decision = DecisionPermiso::responder_preguntas(&p, respuestas);
    assert_eq!(decision.a_json(&p), *respuesta);
}

/// El CLI 2.1.358 no deja escribir a un subagente por el protocolo: si esta
/// captura cambia al actualizarlo, se puede ofrecer el comando.
#[test]
fn enviar_un_mensaje_a_un_subagente_no_esta_soportado() {
    let rechazos: Vec<String> = salida("mensaje_subagente.jsonl")
        .into_iter()
        .filter_map(|m| match m {
            Mensaje::RespuestaControl(r) => r.resultado.err(),
            _ => None,
        })
        .collect();
    assert_eq!(rechazos.len(), 4);
    assert!(
        rechazos
            .iter()
            .any(|e| e == "Unsupported control request subtype: send_task_message")
    );
}
