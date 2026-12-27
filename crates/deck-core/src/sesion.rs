//! Una sesión de Claude Code por pestaña: el proceso de `claude`, su reductor
//! de actividad y la API de comandos y eventos que consume la UI.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use async_channel::{Receiver, Sender};
use claude_protocol::{
    Conexion, DecisionPermiso, Mensaje, ModoPermisos, OpcionesSesion, ProcesoClaude,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::actividad::{Actividad, Cambio};

/// Lanza un futuro en el executor de quien usa la sesión (GPUI en la app).
pub type Lanzador = Arc<dyn Fn(Pin<Box<dyn Future<Output = ()> + Send>>) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Decision {
    Permitir,
    PermitirSiempre,
    Denegar { motivo: Option<String> },
}

/// Lo que la UI (o, más adelante, un cliente remoto) puede pedir a una sesión.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Comando {
    Enviar {
        texto: String,
    },
    Interrumpir,
    ResponderPermiso {
        request_id: String,
        decision: Decision,
    },
    CambiarModo {
        modo: ModoPermisos,
    },
    CambiarModelo {
        modelo: Option<String>,
    },
    Cerrar,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Evento {
    /// El estado de la pestaña cambió; leer `Sesion::actividad` para los datos.
    Cambios {
        pestana: String,
        cambios: Vec<Cambio>,
    },
    /// Respuesta de `initialize`: modelos, comandos, agentes, cuenta.
    Catalogo {
        pestana: String,
        catalogo: Value,
    },
    Error {
        pestana: String,
        mensaje: String,
    },
    Terminada {
        pestana: String,
        codigo: Option<i32>,
        stderr: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct OpcionesDeck {
    /// Fracción de la ventana de contexto a partir de la cual se envía
    /// `/compact` al terminar un turno. `None` desactiva el autocompactado.
    pub autocompactar: Option<f64>,
}

/// Mango de una sesión en marcha.
#[derive(Clone)]
pub struct Sesion {
    pub pestana: String,
    comandos: Sender<Comando>,
    actividad: Arc<RwLock<Actividad>>,
}

impl Sesion {
    /// Lanza `claude` y las tareas de la sesión. Los eventos de todas las
    /// pestañas pueden compartir el mismo canal `eventos`.
    pub fn iniciar(
        pestana: impl Into<String>,
        opciones: &OpcionesSesion,
        deck: OpcionesDeck,
        lanzar: Lanzador,
        eventos: Sender<Evento>,
    ) -> Result<Sesion, claude_protocol::Error> {
        Sesion::iniciar_con(pestana, opciones, deck, Actividad::new(), lanzar, eventos)
    }

    /// Como `iniciar`, partiendo de una actividad ya reconstruida (p. ej. el
    /// historial repintado desde el transcript al retomar).
    pub fn iniciar_con(
        pestana: impl Into<String>,
        opciones: &OpcionesSesion,
        deck: OpcionesDeck,
        actividad: Actividad,
        lanzar: Lanzador,
        eventos: Sender<Evento>,
    ) -> Result<Sesion, claude_protocol::Error> {
        let pestana = pestana.into();
        let (proceso, lector) = ProcesoClaude::lanzar(opciones)?;
        lanzar(Box::pin(lector));

        let actividad = Arc::new(RwLock::new(actividad));
        let (tx_comandos, rx_comandos) = async_channel::unbounded();
        let ctx = Contexto {
            pestana: pestana.clone(),
            conexion: proceso.conexion.clone(),
            actividad: actividad.clone(),
            eventos,
            deck,
        };

        let c = ctx.clone();
        lanzar(Box::pin(async move {
            match c.conexion.inicializar().await {
                Ok(catalogo) => c.emitir(Evento::Catalogo {
                    pestana: c.pestana.clone(),
                    catalogo,
                }),
                Err(e) => c.error(format!("initialize falló: {e}")),
            }
        }));
        let c = ctx.clone();
        lanzar(Box::pin(async move { c.bucle_mensajes(proceso).await }));
        lanzar(Box::pin(
            async move { ctx.bucle_comandos(rx_comandos).await },
        ));

        Ok(Sesion {
            pestana,
            comandos: tx_comandos,
            actividad,
        })
    }

    pub fn enviar(&self, comando: Comando) {
        let _ = self.comandos.try_send(comando);
    }

    /// Estado actual. La UI lo lee al recibir `Evento::Cambios`; no conviene
    /// mantener el candado entre frames.
    pub fn actividad(&self) -> std::sync::RwLockReadGuard<'_, Actividad> {
        self.actividad.read().unwrap()
    }
}

#[derive(Clone)]
struct Contexto {
    pestana: String,
    conexion: Conexion,
    actividad: Arc<RwLock<Actividad>>,
    eventos: Sender<Evento>,
    deck: OpcionesDeck,
}

impl Contexto {
    fn ms(&self) -> u64 {
        ahora_ms()
    }

    fn emitir(&self, e: Evento) {
        let _ = self.eventos.try_send(e);
    }

    fn error(&self, mensaje: String) {
        self.emitir(Evento::Error {
            pestana: self.pestana.clone(),
            mensaje,
        });
    }

    fn cambios(&self, cambios: Vec<Cambio>) {
        if !cambios.is_empty() {
            self.emitir(Evento::Cambios {
                pestana: self.pestana.clone(),
                cambios,
            });
        }
    }

    async fn bucle_mensajes(&self, mut proceso: ProcesoClaude) {
        while let Ok(m) = proceso.mensajes.recv().await {
            let fin_de_turno = matches!(&m, Mensaje::Resultado(r) if r.es_exito());
            let (cambios, compactar) = {
                let mut a = self.actividad.write().unwrap();
                let cambios = a.aplicar(&m, self.ms());
                let compactar = fin_de_turno
                    && !a.salud.compactando
                    && matches!((self.deck.autocompactar, a.salud.fraccion_contexto()),
                        (Some(umbral), Some(f)) if f >= umbral);
                (cambios, compactar)
            };
            self.cambios(cambios);
            if compactar {
                self.enviar_texto("/compact").await;
            }
        }
        let cambios = self.actividad.write().unwrap().cerrar_abiertas(self.ms());
        self.cambios(cambios);
        let codigo = proceso.esperar().await.ok().and_then(|s| s.code());
        self.emitir(Evento::Terminada {
            pestana: self.pestana.clone(),
            codigo,
            stderr: proceso.stderr_reciente(),
        });
    }

    async fn enviar_texto(&self, texto: &str) {
        let cambios = self
            .actividad
            .write()
            .unwrap()
            .registrar_envio(texto, self.ms());
        self.cambios(cambios);
        if let Err(e) = self.conexion.enviar_texto(texto).await {
            self.error(format!("no se pudo enviar el mensaje: {e}"));
        }
    }

    async fn bucle_comandos(&self, comandos: Receiver<Comando>) {
        while let Ok(c) = comandos.recv().await {
            let r = match c {
                Comando::Enviar { texto } => {
                    self.enviar_texto(&texto).await;
                    Ok(())
                }
                Comando::Interrumpir => self.conexion.interrumpir().await,
                Comando::CambiarModo { modo } => self.conexion.cambiar_modo(modo).await,
                Comando::CambiarModelo { modelo } => self.conexion.cambiar_modelo(modelo).await,
                Comando::ResponderPermiso {
                    request_id,
                    decision,
                } => self.responder(&request_id, decision).await,
                Comando::Cerrar => {
                    self.conexion.cerrar_entrada().await;
                    break;
                }
            };
            if let Err(e) = r {
                self.error(e.to_string());
            }
        }
    }

    async fn responder(
        &self,
        request_id: &str,
        decision: Decision,
    ) -> Result<(), claude_protocol::Error> {
        let Some(solicitud) = self
            .actividad
            .read()
            .unwrap()
            .solicitud(request_id)
            .cloned()
        else {
            // Ya respondido o cancelado por el CLI.
            return Ok(());
        };
        let decision = match decision {
            Decision::Permitir => DecisionPermiso::permitir(),
            Decision::PermitirSiempre => DecisionPermiso::permitir_siempre(&solicitud),
            Decision::Denegar { motivo } => DecisionPermiso::denegar(
                motivo.unwrap_or_else(|| "El usuario denegó esta acción desde Claude Deck".into()),
            ),
        };
        self.conexion
            .responder_permiso(request_id, &solicitud, &decision)
            .await?;
        let cambios =
            self.actividad
                .write()
                .unwrap()
                .registrar_decision(request_id, &decision, self.ms());
        self.cambios(cambios);
        Ok(())
    }
}

pub(crate) fn ahora_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
