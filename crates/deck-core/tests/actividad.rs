//! El reductor de actividad reproduciendo capturas reales de `claude`.

use claude_protocol::{DecisionPermiso, Mensaje};
use deck_core::diff::LineaDiff;
use deck_core::{
    Actividad, Desenlace, Entrada, EstadoAgente, EstadoTarjeta, PRINCIPAL, ResumenTurno,
};
use serde_json::Value;

/// Reproduce una captura: lo que salió del CLI se aplica tal cual y lo que
/// le enviamos se registra como lo haría la sesión.
fn reproducir(nombre: &str) -> Actividad {
    let ruta = format!(
        "{}/../claude-protocol/tests/fixtures/{nombre}",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut a = Actividad::new();
    for l in std::fs::read_to_string(ruta).unwrap().lines() {
        let v: Value = serde_json::from_str(l).unwrap();
        let ms = v["t"].as_u64().unwrap();
        let msg = &v["msg"];
        match (
            v["dir"].as_str().unwrap(),
            msg["type"].as_str().unwrap_or(""),
        ) {
            ("out", _) => {
                a.aplicar(&Mensaje::desde_valor(msg.clone()), ms);
            }
            ("in", "user") => {
                let texto = msg["message"]["content"][0]["text"].as_str().unwrap();
                a.registrar_envio(texto, ms);
            }
            ("in", "control_response") => {
                let r = &msg["response"];
                let decision = if r["response"]["behavior"] == "allow" {
                    DecisionPermiso::permitir()
                } else {
                    DecisionPermiso::denegar(r["response"]["message"].as_str().unwrap_or(""))
                };
                a.registrar_decision(r["request_id"].as_str().unwrap(), &decision, ms);
            }
            _ => {}
        }
    }
    a
}

fn turnos(a: &Actividad) -> Vec<&ResumenTurno> {
    a.linea
        .iter()
        .filter_map(|e| match e {
            Entrada::FinTurno { resumen, .. } => Some(resumen),
            _ => None,
        })
        .collect()
}

fn tarjeta_de<'a>(a: &'a Actividad, herramienta: &str) -> &'a deck_core::Tarjeta {
    a.tarjetas()
        .find(|t| t.herramienta == herramienta)
        .unwrap_or_else(|| panic!("no hay tarjeta de {herramienta}"))
}

#[test]
fn basico_tarjeta_aprobada_y_turno_interrumpido() {
    let a = reproducir("basico.jsonl");
    let w = tarjeta_de(&a, "Write");
    assert_eq!(w.estado, EstadoTarjeta::Completada);
    assert_eq!(w.agente, PRINCIPAL);
    assert!(w.fin_ms.unwrap() >= w.inicio_ms);
    assert!(a.permisos.is_empty());

    assert_eq!(a.salud.turnos, 2);
    assert!(a.salud.costo_usd > 0.0);
    assert!(a.salud.contexto_usado > 0);
    assert!(a.session_id.is_some());
    assert!(!a.ocupado);
    assert!(
        a.en_curso.is_empty(),
        "el texto a medias se descarta al cerrar el turno"
    );

    let fines: Vec<_> = a
        .linea
        .iter()
        .filter_map(|e| match e {
            Entrada::FinTurno { resumen, .. } => Some(resumen),
            _ => None,
        })
        .collect();
    assert!(fines[0].exito);
    assert_eq!(fines[1].subtipo, "error_during_execution");
    assert_eq!(a.agente(PRINCIPAL).unwrap().estado, EstadoAgente::EnReposo);
}

#[test]
fn denegar_deja_la_tarjeta_denegada() {
    let a = reproducir("denegar.jsonl");
    assert_eq!(tarjeta_de(&a, "Write").estado, EstadoTarjeta::Denegada);
    assert!(a.permisos.is_empty());
}

#[test]
fn editar_trae_el_diff() {
    let a = reproducir("editar.jsonl");
    assert_eq!(tarjeta_de(&a, "Read").estado, EstadoTarjeta::Completada);
    let e = tarjeta_de(&a, "Edit");
    assert_eq!(e.estado, EstadoTarjeta::Completada);
    let diff = e.diff().expect("Edit trae structuredPatch");
    assert!(diff[0].lineas.contains(&LineaDiff::Quitada("dos".into())));
    assert!(diff[0].lineas.contains(&LineaDiff::Agregada("DOS".into())));
}

#[test]
fn mcp_una_tarjeta_por_llamada_con_servidor_y_error() {
    let a = reproducir("mcp.jsonl");
    let eco = tarjeta_de(&a, "mcp__prueba__eco");
    let mcp = eco.mcp.as_ref().unwrap();
    assert_eq!(
        (mcp.servidor.as_str(), mcp.herramienta.as_str()),
        ("prueba", "eco")
    );
    assert_eq!(eco.estado, EstadoTarjeta::Completada);
    assert_eq!(eco.nombre_visible.as_deref(), Some("Eco"));
    assert!(
        eco.resultado
            .as_ref()
            .unwrap()
            .to_string()
            .contains("eco: hola")
    );

    let falla = tarjeta_de(&a, "mcp__prueba__falla");
    assert_eq!(falla.estado, EstadoTarjeta::Fallida);

    // Cada tarjeta aparece una sola vez en la línea de tiempo.
    let veces = a
        .linea
        .iter()
        .filter(|e| matches!(e, Entrada::Tarjeta { id } if *id == eco.id))
        .count();
    assert_eq!(veces, 1);
}

#[test]
fn subagente_arma_el_arbol() {
    let a = reproducir("subagente.jsonl");
    let hijos: Vec<_> = a.hijos(PRINCIPAL).collect();
    assert_eq!(hijos.len(), 1);
    let sub = hijos[0];
    assert_eq!(sub.tipo.as_deref(), Some("general-purpose"));
    assert!(sub.descripcion.is_some());
    assert_eq!(sub.estado, EstadoAgente::Completado);
    assert!(sub.tokens > 0);
    assert!(sub.usos_herramientas >= 1);
    assert!(sub.fin_ms.is_some());

    // La tarjeta que lanza al subagente y la del Glob que hizo el subagente.
    assert!(tarjeta_de(&a, "Agent").lanza_agente);
    let glob = tarjeta_de(&a, "Glob");
    assert_eq!(glob.agente, sub.id);
    assert_eq!(glob.estado, EstadoTarjeta::Completada);

    // El encargo que recibió el subagente queda en la línea de tiempo.
    assert!(
        a.linea
            .iter()
            .any(|e| matches!(e, Entrada::Encargo { agente, .. } if *agente == sub.id))
    );
}

#[test]
fn cada_agente_conserva_solo_sus_ultimas_llamadas() {
    use deck_core::actividad::LIMITE_LLAMADAS;
    use serde_json::json;
    let mut a = Actividad::new();
    let uso = |id: &str| {
        Mensaje::desde_valor(json!({"type":"assistant","parent_tool_use_id":null,
            "message":{"content":[{"type":"tool_use","id":id,"name":"Bash","input":{}}]}}))
    };
    let resultado = |id: &str| {
        Mensaje::desde_valor(json!({"type":"user","parent_tool_use_id":null,
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"ok"}]}}))
    };
    // Una llamada que queda en curso desde el principio no se suelta nunca.
    a.aplicar(&uso("en-curso"), 0);
    for i in 0..20 {
        let id = format!("t{i}");
        a.aplicar(&uso(&id), i);
        a.aplicar(&resultado(&id), i);
    }
    let ids: Vec<_> = a.llamadas(PRINCIPAL).map(|t| t.id.clone()).collect();
    assert_eq!(ids.len(), LIMITE_LLAMADAS);
    assert_eq!(ids[0], "en-curso");
    assert_eq!(ids.last().unwrap(), "t19");
    assert!(a.tarjeta("t0").is_none(), "la más vieja salió de memoria");
    assert_eq!(a.ultima_llamada(PRINCIPAL).unwrap().id, "t19");
    assert_eq!(a.agente(PRINCIPAL).unwrap().llamadas_totales, 21);
}

#[test]
fn el_modo_sigue_al_cli_aunque_lo_cambie_el() {
    let ruta = format!(
        "{}/../claude-protocol/tests/fixtures/modo.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut a = Actividad::new();
    let mut modos = Vec::new();
    for l in std::fs::read_to_string(ruta).unwrap().lines() {
        let v: Value = serde_json::from_str(l).unwrap();
        if v["dir"] == "out" {
            let c = a.aplicar(&Mensaje::desde_valor(v["msg"].clone()), 0);
            if c.contains(&deck_core::Cambio::Modo) {
                modos.push(a.salud.modo_permisos.unwrap().como_str());
            }
        }
    }
    // De plan a default pasa el CLI solo, al aprobarse ExitPlanMode.
    assert_eq!(modos, ["plan", "default", "acceptEdits"]);
    // En modo plan, una sesión Haiku responde con Sonnet.
    assert_eq!(a.salud.modelo_sesion.as_deref(), Some("claude-haiku-5-5"));
}

#[test]
fn detener_un_subagente_no_es_un_fallo() {
    let a = reproducir("detener.jsonl");
    let sub = a.hijos(PRINCIPAL).next().unwrap();
    assert_eq!(sub.estado, EstadoAgente::Interrumpido);
    assert_eq!(tarjeta_de(&a, "Agent").estado, EstadoTarjeta::Interrumpida);
    assert_eq!(tarjeta_de(&a, "Bash").estado, EstadoTarjeta::Interrumpida);
    assert_eq!(turnos(&a)[0].desenlace, Desenlace::Completado);
    assert_eq!(a.tarea_de(&sub.id), None, "ya no se puede detener");
}

#[test]
fn interrumpir_deja_vivo_al_subagente_en_segundo_plano() {
    let a = reproducir("interrumpir_fondo.jsonl");
    // El Bash largo del subagente también es una tarea, pero no un agente.
    assert_eq!(a.hijos(PRINCIPAL).count(), 1);
    let sub = a.hijos(PRINCIPAL).next().unwrap();
    assert!(sub.segundo_plano);
    assert_eq!(sub.estado, EstadoAgente::Completado);
    assert!(sub.fin_ms.unwrap() - sub.inicio_ms > 12_000);
    assert_eq!(tarjeta_de(&a, "Bash").estado, EstadoTarjeta::Completada);
    let t = turnos(&a);
    assert_eq!(t[0].desenlace, Desenlace::Interrumpido);
    assert_eq!(t[1].desenlace, Desenlace::Completado);
}

#[test]
fn interrumpir_una_herramienta_la_deja_interrumpida() {
    let a = reproducir("interrumpir_herramienta.jsonl");
    assert_eq!(tarjeta_de(&a, "Bash").estado, EstadoTarjeta::Interrumpida);
    assert_eq!(turnos(&a)[0].desenlace, Desenlace::Interrumpido);
    assert_eq!(
        a.agente(PRINCIPAL).unwrap().por_herramienta["Bash"].errores,
        0
    );
}

#[test]
fn contexto_costo_y_totales_por_agente() {
    let a = reproducir("editar_subagente.jsonl");
    let principal = a.agente(PRINCIPAL).unwrap();
    let sub = a.hijos(PRINCIPAL).next().unwrap();
    assert!(sub.contexto_usado > 0 && principal.contexto_usado > 0);
    assert_eq!(principal.ventana_contexto, Some(1_000_000));
    let (cp, cs) = (
        principal.costo_estimado_usd.unwrap(),
        sub.costo_estimado_usd.unwrap(),
    );
    assert!(cp > 0.0 && cs > 0.0);
    assert!((cp + cs - a.salud.costo_usd).abs() < 1e-9);
    assert_eq!(sub.por_herramienta["Edit"].llamadas, 1);
    let totales = a.totales_herramientas();
    assert_eq!(
        (totales["Agent"].llamadas, totales["Write"].llamadas),
        (1, 1)
    );
}

#[test]
fn la_espera_del_permiso_no_cuenta_en_las_duraciones() {
    use serde_json::json;
    let mut a = Actividad::new();
    let m = |v: Value| Mensaje::desde_valor(v);
    a.registrar_envio("hola", 0);
    a.aplicar(
        &m(json!({"type":"assistant","parent_tool_use_id":null,
            "message":{"content":[{"type":"tool_use","id":"t","name":"Bash","input":{}}]}})),
        1_000,
    );
    a.aplicar(
        &m(json!({"type":"control_request","request_id":"r",
            "request":{"subtype":"can_use_tool","tool_name":"Bash","input":{},"tool_use_id":"t"}})),
        1_000,
    );
    assert_eq!(a.tarjeta("t").unwrap().duracion_ms(31_000), 0);
    a.registrar_decision("r", &DecisionPermiso::permitir(), 61_000);
    a.aplicar(
        &m(json!({"type":"user","parent_tool_use_id":null,
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"ok"}]}})),
        63_000,
    );
    a.aplicar(
        &m(json!({"type":"result","subtype":"success","duration_ms":64_000,"total_cost_usd":0.5})),
        64_000,
    );
    assert_eq!(a.tarjeta("t").unwrap().duracion_ms(0), 2_000);
    assert_eq!(a.totales_herramientas()["Bash"].duracion_ms, 2_000);
    let t = turnos(&a)[0];
    assert_eq!((t.duracion_ms, t.espera_ms), (Some(4_000), 60_000));
    assert_eq!(t.costo_turno_usd, Some(0.5));
}

#[test]
fn al_retomar_vuelven_subagentes_costo_y_turnos() {
    let ruta = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/transcripts/7fe4d858-813c-44d0-a29f-db05379c8a98.jsonl");
    let mut a = deck_core::transcript::repintar(&ruta).unwrap();
    assert_eq!(a.salud.turnos, 2);
    assert!((a.salud.costo_usd - 0.005215).abs() < 1e-5);
    let sub = a.hijos(PRINCIPAL).next().expect("hay subagente").clone();
    assert_eq!(sub.estado, EstadoAgente::Completado);
    assert_eq!(sub.tipo.as_deref(), Some("general-purpose"));
    assert!(sub.costo_estimado_usd.unwrap() > 0.0);
    let hechas: Vec<_> = a.llamadas(&sub.id).map(|t| t.herramienta.clone()).collect();
    assert!(hechas.contains(&"Edit".into()) && hechas.contains(&"Write".into()));

    a.fijar_contexto(&serde_json::json!({"totalTokens": 30129, "rawMaxTokens": 1_000_000}));
    assert_eq!(a.salud.fraccion_contexto(), Some(0.030129));
}
