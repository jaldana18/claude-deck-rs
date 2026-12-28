//! Prueba contra el `claude` real: mensaje con streaming, permiso aprobado,
//! cambio de modo e interrupción. Usa Haiku y una carpeta temporal.
//!
//!   cargo run -p claude-protocol --example sonda

use std::time::Instant;

use claude_protocol::mensajes::Sistema;
use claude_protocol::{
    DecisionPermiso, FuentesConfig, Mensaje, ModoPermisos, OpcionesSesion, PeticionDelCli,
    ProcesoClaude,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    smol::block_on(async {
        let cwd = std::env::temp_dir().join(format!("sonda-rs-{}", std::process::id()));
        std::fs::create_dir_all(&cwd)?;
        let mut o = OpcionesSesion::nuevas(&cwd);
        o.modelo = Some("haiku".into());
        // Reproducible: sin la config del usuario ni sus MCP.
        o.fuentes_config = FuentesConfig::SoloProyecto;
        o.args_extra = vec!["--strict-mcp-config".into()];

        let t0 = Instant::now();
        let (proceso, lector) = ProcesoClaude::lanzar(&o)?;
        smol::spawn(lector).detach();
        let c = proceso.conexion.clone();
        let log = |s: String| println!("[{:>6} ms] {s}", t0.elapsed().as_millis());

        let init = c.inicializar().await?;
        log(format!(
            "initialize ok — claude {} — {} modelos",
            init["claude_code_version"].as_str().unwrap_or("?"),
            init["models"].as_array().map_or(0, Vec::len)
        ));

        c.enviar_texto("Usa la herramienta Write para crear hola.txt con el texto \"hola\". No hagas nada más.")
            .await?;
        let mut deltas = 0;
        let mut turno = 0;
        while let Ok(m) = proceso.mensajes.recv().await {
            match m {
                Mensaje::Stream(s) if s.delta_texto().is_some() => deltas += 1,
                Mensaje::Sistema(Sistema::Init(i)) => log(format!("init sesión {}", i.session_id)),
                Mensaje::PeticionControl(p) => {
                    if let PeticionDelCli::UsarHerramienta(perm) = &p.peticion {
                        log(format!("permiso pedido: {} {}", perm.tool_name, perm.input));
                        c.responder_permiso(&p.request_id, perm, &DecisionPermiso::permitir())
                            .await?;
                        log("permiso concedido".into());
                    }
                }
                Mensaje::Resultado(r) => {
                    turno += 1;
                    log(format!(
                        "resultado {}: {} — {} deltas de texto — {:.4} USD",
                        turno,
                        r.subtype,
                        deltas,
                        r.total_cost_usd.unwrap_or(0.0)
                    ));
                    if turno == 1 {
                        c.cambiar_modo(ModoPermisos::Plan).await?;
                        log("modo plan ok".into());
                        c.enviar_texto(
                            "Escribe los números del 1 al 300 en palabras, uno por línea.",
                        )
                        .await?;
                        let c2 = c.clone();
                        smol::spawn(async move {
                            smol::Timer::after(std::time::Duration::from_secs(3)).await;
                            let r = c2.interrumpir().await;
                            println!("interrupt enviado: {r:?}");
                        })
                        .detach();
                    } else {
                        break;
                    }
                }
                _ => {}
            }
        }
        let escrito = std::fs::read_to_string(cwd.join("hola.txt")).unwrap_or_default();
        log(format!("hola.txt contiene: {escrito:?}"));
        let estado = proceso.cerrar().await?;
        log(format!("claude terminó: {estado}"));
        Ok(())
    })
}
