//! Prueba contra el CLI real lo que no cubren las capturas: adjuntos, responder
//! una pregunta, diff de un subagente, detenerlo, modo y retomar. Usa Haiku y
//! una carpeta temporal.
//!
//!   cargo run -p deck-core --example comandos
//!   cargo run -p deck-core --example comandos -- <transcript.jsonl>   (solo mide el repintado)

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_channel::Receiver;
use claude_protocol::{FuentesConfig, ModoPermisos, OpcionesSesion};
use deck_core::transcript::{repintar, ruta_transcript};
use deck_core::*;
use futures_lite::FutureExt;

fn main() {
    if let Some(ruta) = std::env::args().nth(1) {
        let t = Instant::now();
        let a = repintar(ruta.as_ref()).unwrap();
        println!(
            "{:?}: {} entradas, {} agentes, {} turnos, ${:.2}",
            t.elapsed(),
            a.linea.len(),
            a.agentes.len(),
            a.salud.turnos,
            a.salud.costo_usd
        );
        return;
    }
    smol::block_on(probar());
}

fn comprobar(que: &str, ok: bool, detalle: impl std::fmt::Debug) {
    println!("{} {que}: {detalle:?}", if ok { "✔" } else { "✘" });
}

async fn probar() {
    let dir = std::env::temp_dir().join(format!("deck-comandos-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("notas.txt"), "a\nb\nc\nd\nuno\ndos\ntres\n").unwrap();
    std::fs::write(dir.join("la clave.txt"), "MANDARINA").unwrap();

    let mut o = OpcionesSesion::nuevas(&dir);
    o.modelo = Some("haiku".into());
    o.fuentes_config = FuentesConfig::SoloProyecto;
    let lanzar: Lanzador = Arc::new(|f| smol::spawn(f).detach());
    let (tx, rx) = async_channel::unbounded();
    let s = Sesion::iniciar("t", &o, OpcionesDeck::default(), lanzar.clone(), tx).unwrap();

    hasta(&s, &rx, |a| a.salud.ventana_contexto.is_some()).await;
    comprobar(
        "contexto antes del primer turno",
        true,
        &s.actividad().salud,
    );

    s.enviar(Comando::EnviarConAdjuntos {
        texto: "¿Qué clave dice el archivo adjunto? Responde solo la clave.".into(),
        adjuntos: vec![Adjunto::Archivo {
            ruta: dir.join("la clave.txt"),
        }],
    });
    turno(&s, &rx).await;
    let t = ultimo_texto(&s);
    comprobar(
        "adjunto con espacios en la ruta",
        t.contains("MANDARINA"),
        t,
    );

    s.enviar(Comando::CambiarModo {
        modo: ModoPermisos::AcceptEdits,
    });
    hasta(&s, &rx, |a| {
        a.salud.modo_permisos == Some(ModoPermisos::AcceptEdits)
    })
    .await;
    comprobar("modo", true, s.actividad().salud.modo_permisos);

    s.enviar(Comando::Enviar {
        texto: "Pregúntame con AskUserQuestion mi color favorito (rojo o azul) y repite mi respuesta tal cual.".into(),
    });
    turno(&s, &rx).await;
    let t = ultimo_texto(&s);
    comprobar("pregunta respondida", t.contains("Turquesa"), t);

    s.enviar(Comando::Enviar {
        texto: "Lanza un subagente general-purpose que cambie «dos» por «DOS» en notas.txt con Edit. Responde «listo».".into(),
    });
    // El modelo decide si lo lanza en segundo plano: el turno puede acabar antes.
    hasta(&s, &rx, |a| {
        !a.ocupado
            && a.agentes
                .iter()
                .any(|g| g.estado == EstadoAgente::Completado)
    })
    .await;
    {
        let a = s.actividad();
        let diff = a
            .tarjetas()
            .find(|t| t.herramienta == "Edit")
            .and_then(|t| t.diff());
        comprobar("diff del subagente", diff.is_some(), diff);
    }

    s.enviar(Comando::Enviar {
        texto: "Lanza un subagente general-purpose que ejecute con Bash «sleep 40». Cuando acabe o se detenga responde «listo».".into(),
    });
    hasta(&s, &rx, |a| {
        a.tarjetas()
            .any(|t| t.herramienta == "Bash" && !t.estado.terminada())
    })
    .await;
    let id = s.actividad().agentes.last().unwrap().id.clone();
    let t0 = Instant::now();
    s.enviar(Comando::DetenerAgente { agente: id.clone() });
    hasta(&s, &rx, |a| {
        a.agente(&id).unwrap().estado == EstadoAgente::Interrumpido
    })
    .await;
    comprobar("subagente detenido", true, t0.elapsed());
    // Que el CLI procese la detención y cierre el turno que provoca.
    smol::Timer::after(Duration::from_secs(8)).await;
    hasta(&s, &rx, |a| !a.ocupado).await;

    s.enviar(Comando::CambiarAutocompactado { umbral: Some(0.01) });
    s.enviar(Comando::Enviar {
        texto: "Responde solo «ok».".into(),
    });
    let compactadas = |a: &Actividad| {
        a.linea
            .iter()
            .filter(|e| matches!(e, Entrada::Compactacion { .. }))
            .count()
    };
    hasta(&s, &rx, |a| compactadas(a) > 0 && !a.ocupado).await;
    smol::Timer::after(Duration::from_secs(6)).await;
    let n = compactadas(&s.actividad());
    comprobar("autocompactado cambiado en vivo, una sola vez", n == 1, n);

    let (sesion, vivos) = {
        let a = s.actividad();
        for g in &a.agentes {
            println!(
                "   {} {:?} ctx={} ${:?} {:?}",
                g.tipo.as_deref().unwrap_or("principal"),
                g.estado,
                g.contexto_usado,
                g.costo_estimado_usd,
                g.por_herramienta
            );
        }
        (a.session_id.clone().unwrap(), a.salud.clone())
    };
    s.enviar(Comando::Cerrar);
    while !matches!(rx.recv().await, Ok(Evento::Terminada { .. }) | Err(_)) {}

    let a = repintar(&ruta_transcript(&dir, &sesion).unwrap()).unwrap();
    for g in &a.agentes {
        println!(
            "   al retomar: {:?} {:?} ${:?}",
            g.tipo, g.estado, g.costo_estimado_usd
        );
    }
    comprobar(
        "costo y turnos al retomar",
        (a.salud.costo_usd - vivos.costo_usd).abs() < 1e-6,
        (
            a.salud.costo_usd,
            vivos.costo_usd,
            a.salud.turnos,
            vivos.turnos,
        ),
    );
}

/// Responde lo que haga falta mientras espera a que se cumpla `listo`.
async fn hasta(s: &Sesion, rx: &Receiver<Evento>, listo: impl Fn(&Actividad) -> bool) {
    while !listo(&s.actividad()) {
        let limite = async {
            smol::Timer::after(Duration::from_secs(120)).await;
            panic!("tiempo agotado");
        };
        match rx.recv().or(limite).await.unwrap() {
            Evento::Error { mensaje, .. } => println!("✘ error: {mensaje}"),
            Evento::Terminada { stderr, .. } => panic!("claude terminó: {stderr}"),
            Evento::Cambios { cambios, .. } if cambios.contains(&Cambio::Permisos) => {
                let pendientes = s.actividad().permisos.clone();
                for p in pendientes {
                    let decision = if p.herramienta == "AskUserQuestion" {
                        Decision::Responder {
                            respuestas: vec![RespuestaPregunta {
                                pregunta: p.entrada["questions"][0]["question"]
                                    .as_str()
                                    .unwrap()
                                    .into(),
                                respuestas: vec!["Turquesa".into()],
                            }],
                        }
                    } else {
                        Decision::Permitir
                    };
                    s.enviar(Comando::ResponderPermiso {
                        request_id: p.request_id,
                        decision,
                    });
                }
            }
            _ => {}
        }
    }
}

async fn turno(s: &Sesion, rx: &Receiver<Evento>) {
    let n = s.actividad().salud.turnos;
    hasta(s, rx, |a| a.salud.turnos > n && !a.ocupado).await;
}

fn ultimo_texto(s: &Sesion) -> String {
    let a = s.actividad();
    a.linea
        .iter()
        .rev()
        .find_map(|e| match e {
            Entrada::Texto { agente, texto, .. } if agente == PRINCIPAL => Some(texto.clone()),
            _ => None,
        })
        .unwrap_or_default()
}
