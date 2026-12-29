//! Una sesión de Claude Code por pestaña: el proceso de `claude`, su reductor
//! de actividad y la API de comandos y eventos que consume la UI.

use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use async_channel::{Receiver, Sender};
use claude_protocol::mensajes::Bloque;
use claude_protocol::{
    Conexion, DecisionPermiso, Mensaje, ModoPermisos, OpcionesSesion, ProcesoClaude,
};
use futures_lite::FutureExt as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::actividad::{Actividad, Cambio};
use crate::adjuntos::{self, Adjunto};
use crate::modelo::IdAgente;
use crate::{diff, transcript};

/// Lanza un futuro en el executor de quien usa la sesión (GPUI en la app).
pub type Lanzador = Arc<dyn Fn(Pin<Box<dyn Future<Output = ()> + Send>>) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Decision {
    Permitir,
    PermitirSiempre,
    Denegar {
        motivo: Option<String>,
    },
    /// Solo para `AskUserQuestion`. Para no contestar, `Denegar`.
    Responder {
        respuestas: Vec<RespuestaPregunta>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RespuestaPregunta {
    /// El campo `question` tal como llegó: identifica la pregunta.
    pub pregunta: String,
    /// `label` de cada opción elegida, o el texto libre del usuario.
    pub respuestas: Vec<String>,
}

/// Lo que la UI (o, más adelante, un cliente remoto) puede pedir a una sesión.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Comando {
    Enviar {
        texto: String,
    },
    EnviarConAdjuntos {
        texto: String,
        adjuntos: Vec<Adjunto>,
    },
    /// Corta el turno. Los subagentes en segundo plano siguen: se paran con
    /// `DetenerAgente`.
    Interrumpir,
    DetenerAgente {
        agente: IdAgente,
    },
    /// Umbral de la ventana de contexto para compactar al terminar un turno;
    /// `None` lo desactiva. Vale para esta sesión: guardarlo en
    /// `PrefsProyecto` es cosa de quien lo pide.
    CambiarAutocompactado {
        umbral: Option<f64>,
    },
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

        let mut actividad = actividad;
        actividad.salud.autocompactar = deck.autocompactar;
        let actividad = Arc::new(RwLock::new(actividad));
        let (tx_comandos, rx_comandos) = async_channel::unbounded();
        let ctx = Contexto {
            pestana: pestana.clone(),
            conexion: proceso.conexion.clone(),
            actividad: actividad.clone(),
            eventos,
            cwd: opciones.cwd.clone(),
        };

        let c = ctx.clone();
        lanzar(Box::pin(async move {
            match c.conexion.inicializar().await {
                Ok(catalogo) => {
                    if let Some(m) = catalogo
                        .get("current_permission_mode")
                        .and_then(Value::as_str)
                    {
                        let cambios = c
                            .actividad
                            .write()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .fijar_modo(m);
                        c.cambios(cambios);
                    }
                    c.emitir(Evento::Catalogo {
                        pestana: c.pestana.clone(),
                        catalogo,
                    });
                    if let Ok(uso) = c.conexion.uso_contexto().await {
                        let cambios = c
                            .actividad
                            .write()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .fijar_contexto(&uso);
                        c.cambios(cambios);
                    }
                }
                Err(e) => c.error(format!("initialize falló: {e}")),
            }
        }));
        let c = ctx.clone();
        lanzar(Box::pin(async move {
            let bucle = AssertUnwindSafe(c.bucle_mensajes(proceso)).catch_unwind();
            if bucle.await.is_err() {
                c.emitir(Evento::Terminada {
                    pestana: c.pestana.clone(),
                    codigo: None,
                    stderr: "fallo interno al leer la respuesta".into(),
                });
            }
        }));
        lanzar(Box::pin(
            async move { ctx.bucle_comandos(rx_comandos).await },
        ));

        Ok(Sesion {
            pestana,
            comandos: tx_comandos,
            actividad,
        })
    }

    /// Una conversación guardada, sin proceso detrás: lo que se le envíe se
    /// ignora.
    pub fn de_lectura(pestana: impl Into<String>, actividad: Actividad) -> Sesion {
        Sesion {
            pestana: pestana.into(),
            comandos: async_channel::unbounded().0,
            actividad: Arc::new(RwLock::new(actividad)),
        }
    }

    pub fn enviar(&self, comando: Comando) {
        let _ = self.comandos.try_send(comando);
    }

    /// Estado actual. La UI lo lee al recibir `Evento::Cambios`; no conviene
    /// mantener el candado entre frames.
    pub fn actividad(&self) -> std::sync::RwLockReadGuard<'_, Actividad> {
        self.actividad
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[derive(Clone)]
struct Contexto {
    pestana: String,
    conexion: Conexion,
    actividad: Arc<RwLock<Actividad>>,
    eventos: Sender<Evento>,
    cwd: PathBuf,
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
        // Si tras compactar se sigue por encima del umbral, repetirlo no ayuda.
        let mut recien_compactado = false;
        while let Ok(mut m) = proceso.mensajes.recv().await {
            self.completar(&mut m);
            let fin_de_turno = matches!(&m, Mensaje::Resultado(r) if r.es_exito());
            let (cambios, compactar) = {
                let mut a = self
                    .actividad
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let cambios = a.aplicar(&m, self.ms());
                let compactar = fin_de_turno
                    && !a.salud.compactando
                    && matches!((a.salud.autocompactar, a.salud.fraccion_contexto()),
                        (Some(umbral), Some(f)) if f >= umbral);
                (cambios, compactar)
            };
            self.cambios(cambios);
            if fin_de_turno && !(compactar && !recien_compactado) {
                recien_compactado = false;
            } else if compactar {
                recien_compactado = true;
                self.enviar_texto("/compact").await;
            }
        }
        let cambios = self
            .actividad
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cerrar_abiertas(self.ms());
        self.cambios(cambios);
        let codigo = proceso.esperar().await.ok().and_then(|s| s.code());
        self.emitir(Evento::Terminada {
            pestana: self.pestana.clone(),
            codigo,
            stderr: proceso.stderr_reciente(),
        });
    }

    /// Añade a un mensaje lo que el CLI no manda por stdout.
    fn completar(&self, m: &mut Mensaje) {
        match m {
            // El resultado de una edición hecha por un subagente llega sin
            // `structuredPatch`, así que no habría diff con números de línea.
            Mensaje::Usuario(u) if u.tool_use_result.is_none() => {
                let entrada = {
                    let a = self
                        .actividad
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let mut editadas = u.message.content.bloques().iter().filter_map(|b| match b {
                        Bloque::ResultadoHerramienta {
                            tool_use_id,
                            es_error: false,
                            ..
                        } => a
                            .tarjeta(tool_use_id)
                            .filter(|t| t.herramienta == "Edit")
                            .map(|t| t.entrada.clone()),
                        _ => None,
                    });
                    editadas.next()
                };
                u.tool_use_result = entrada.and_then(|e| diff::detalle_de_edicion(&e, &self.cwd));
            }
            Mensaje::Resultado(_) => {
                let (sesion, pendientes) = {
                    let a = self
                        .actividad
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    (a.session_id.clone(), a.agentes_por_medir())
                };
                let Some(ruta) = sesion.and_then(|s| transcript::ruta_transcript(&self.cwd, &s))
                else {
                    return;
                };
                for (agente, tarea) in pendientes {
                    if let Some(uso) = transcript::uso_de_subagente(&ruta, &tarea) {
                        self.actividad
                            .write()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .fijar_uso(&agente, uso);
                    }
                }
            }
            _ => {}
        }
    }

    async fn enviar_con_adjuntos(&self, texto: &str, adjuntos: &[Adjunto]) {
        let contenido = match adjuntos::contenido(texto, adjuntos) {
            Ok(c) => c,
            Err(e) => return self.error(format!("no se pudo adjuntar {e}")),
        };
        let nombres = adjuntos.iter().map(Adjunto::nombre).collect();
        let cambios = self
            .actividad
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .registrar_envio_con(texto, nombres, self.ms());
        self.cambios(cambios);
        if let Err(e) = self.conexion.enviar_contenido(contenido).await {
            self.error(format!("no se pudo enviar el mensaje: {e}"));
        }
    }

    async fn detener_agente(&self, agente: &str) -> Result<(), claude_protocol::Error> {
        let tarea = self
            .actividad
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .tarea_de(agente)
            .map(str::to_owned);
        match tarea {
            Some(t) => self.conexion.detener_tarea(&t).await,
            None => {
                self.error("ese agente ya no está en marcha".into());
                Ok(())
            }
        }
    }

    async fn enviar_texto(&self, texto: &str) {
        let cambios = self
            .actividad
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
                Comando::EnviarConAdjuntos { texto, adjuntos } => {
                    self.enviar_con_adjuntos(&texto, &adjuntos).await;
                    Ok(())
                }
                Comando::DetenerAgente { agente } => self.detener_agente(&agente).await,
                Comando::CambiarAutocompactado { umbral } => {
                    self.actividad
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .salud
                        .autocompactar = umbral.filter(|u| *u > 0.0 && *u <= 1.0);
                    self.cambios(vec![Cambio::Salud]);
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
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .solicitud(request_id)
            .cloned()
        else {
            // Ya respondido o cancelado por el CLI.
            return Ok(());
        };
        let decision = match decision {
            Decision::Permitir => DecisionPermiso::permitir(),
            Decision::PermitirSiempre => DecisionPermiso::permitir_siempre(&solicitud),
            Decision::Responder { respuestas } => {
                if solicitud.tool_name != "AskUserQuestion" {
                    self.error(format!("{} no es una pregunta", solicitud.tool_name));
                    return Ok(());
                }
                DecisionPermiso::responder_preguntas(
                    &solicitud,
                    respuestas
                        .into_iter()
                        .filter(|r| !r.respuestas.is_empty())
                        .map(|r| (r.pregunta, r.respuestas.join(", "))),
                )
            }
            Decision::Denegar { motivo } => DecisionPermiso::denegar(
                motivo.unwrap_or_else(|| "El usuario denegó esta acción desde Claude Deck".into()),
            ),
        };
        self.conexion
            .responder_permiso(request_id, &solicitud, &decision)
            .await?;
        let cambios = self
            .actividad
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn una_de_lectura_no_reacciona_a_comandos() {
        let s = Sesion::de_lectura("t", Actividad::new());
        s.enviar(Comando::Enviar {
            texto: "hola".into(),
        });
        s.enviar(Comando::Cerrar);
        assert!(s.actividad().linea.is_empty());
        assert!(!s.actividad().ocupado);
    }
}
