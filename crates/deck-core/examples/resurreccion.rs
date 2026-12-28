//! Simula un reinicio: abre una pestaña, conversa, cierra todo, vuelve a
//! arrancar desde el estado guardado y comprueba que la sesión continúa con su
//! historial. Usa Haiku y carpetas temporales.
//!
//!   cargo run -p deck-core --example resurreccion

use std::sync::Arc;

use async_channel::Receiver;
use deck_core::{Comando, Entrada, Evento, Gestor, Lanzador, Sesion};
use deck_store::{PestanaGuardada, Store};

type Resultado<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> Resultado<()> {
    smol::block_on(async {
        let base = std::env::temp_dir().join(format!("deck-resurreccion-{}", std::process::id()));
        let proyecto = base.join("proyecto");
        std::fs::create_dir_all(&proyecto)?;
        let lanzar: Lanzador = Arc::new(|f| smol::spawn(f).detach());

        // --- Primer arranque
        let (tx, eventos) = async_channel::unbounded();
        let (gestor, _) = Gestor::nuevo(Store::en(base.join("datos"))?, lanzar.clone(), tx)?;
        gestor.modificar(|e| e.prefs_mut(&proyecto).usa_config_global = false)?;
        let sesion = gestor.abrir(PestanaGuardada {
            id: "t1".into(),
            titulo: "Prueba".into(),
            cwd: proyecto.clone(),
            modelo: Some("haiku".into()),
            ..Default::default()
        })?;
        sesion.enviar(Comando::Enviar {
            texto: "Recuerda esta palabra clave: GIRASOL. Responde solo «anotado».".into(),
        });
        esperar_turno(&sesion, &eventos).await?;
        println!("1) respuesta: {}", ultimo_texto(&sesion));
        let guardado = gestor.estado().pestanas[0].claude_session_id.clone();
        println!("   session id guardado: {guardado:?}");

        sesion.enviar(Comando::Cerrar);
        while let Ok(e) = eventos.recv().await {
            if matches!(e, Evento::Terminada { .. }) {
                break;
            }
        }
        drop(gestor);
        println!("2) app cerrada");

        // --- Segundo arranque desde el mismo estado
        let (tx, eventos) = async_channel::unbounded();
        let (gestor, _) = Gestor::nuevo(Store::en(base.join("datos"))?, lanzar, tx)?;
        let mut restauradas = gestor.restaurar();
        let (id, r) = restauradas.remove(0);
        let sesion = r?;
        {
            let a = sesion.actividad();
            println!(
                "3) pestaña {id} restaurada con {} entradas repintadas",
                a.linea.len()
            );
            if let Some(Entrada::Usuario { texto, .. }) = a.linea.first() {
                println!("   primer mensaje repintado: {texto}");
            }
        }
        sesion.enviar(Comando::Enviar {
            texto: "¿Cuál era la palabra clave? Responde solo la palabra.".into(),
        });
        esperar_turno(&sesion, &eventos).await?;
        let respuesta = ultimo_texto(&sesion);
        println!("4) respuesta tras retomar: {respuesta}");
        println!(
            "   {}",
            if respuesta.to_uppercase().contains("GIRASOL") {
                "✔ la sesión continuó con su contexto"
            } else {
                "✘ la sesión NO recordó el contexto"
            }
        );
        sesion.enviar(Comando::Cerrar);
        Ok(())
    })
}

async fn esperar_turno(sesion: &Sesion, eventos: &Receiver<Evento>) -> Resultado<()> {
    let turnos = sesion.actividad().salud.turnos;
    while let Ok(e) = eventos.recv().await {
        match e {
            Evento::Error { mensaje, .. } => eprintln!("   error: {mensaje}"),
            Evento::Terminada { stderr, .. } => {
                return Err(format!("claude terminó: {stderr}").into());
            }
            Evento::Cambios { .. } if sesion.actividad().salud.turnos > turnos => return Ok(()),
            _ => {}
        }
    }
    Err("el canal de eventos se cerró".into())
}

fn ultimo_texto(sesion: &Sesion) -> String {
    sesion
        .actividad()
        .linea
        .iter()
        .rev()
        .find_map(|e| match e {
            Entrada::Texto { texto, .. } => Some(texto.clone()),
            _ => None,
        })
        .unwrap_or_default()
}
