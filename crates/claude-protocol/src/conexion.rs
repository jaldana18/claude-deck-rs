//! Conexión con un CLI de `claude` sobre cualquier par lectura/escritura.
//!
//! Es independiente del proceso y del executor: `conectar` devuelve el lector
//! como un futuro que el llamador lanza en su executor (el de GPUI en la app,
//! `smol` en los tests).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use async_channel::{Receiver, Sender};
use futures_lite::io::BufReader;
use futures_lite::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, StreamExt};
use serde_json::{Value, json};

use crate::Error;
use crate::control::{
    DecisionPermiso, ModoPermisos, PermisoSolicitado, PeticionControl, PeticionDelCli,
    mensaje_usuario, sobre_error, sobre_exito, sobre_peticion,
};
use crate::mensajes::{Mensaje, MensajeOtro, parsear_linea};

type Escritor = Pin<Box<dyn AsyncWrite + Send>>;
type Pendiente = Sender<Result<Value, String>>;

/// Mango para hablar con el CLI. Se puede clonar y usar desde varias tareas.
#[derive(Clone)]
pub struct Conexion {
    interno: Arc<Interno>,
}

struct Interno {
    escritor: async_lock::Mutex<Option<Escritor>>,
    pendientes: Mutex<HashMap<String, Pendiente>>,
    contador: AtomicU64,
    cerrada: AtomicBool,
}

/// Conecta sobre `lectura` (stdout del CLI) y `escritura` (su stdin).
///
/// Devuelve el mango, el canal de mensajes y el futuro lector, que hay que
/// lanzar en un executor: sin él no llegan mensajes ni respuestas de control.
/// El canal se cierra cuando el CLI cierra su salida.
pub fn conectar<R, W>(
    lectura: R,
    escritura: W,
) -> (
    Conexion,
    Receiver<Mensaje>,
    impl Future<Output = ()> + Send + 'static,
)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Send + 'static,
{
    let conexion = Conexion {
        interno: Arc::new(Interno {
            escritor: async_lock::Mutex::new(Some(Box::pin(escritura))),
            pendientes: Mutex::new(HashMap::new()),
            contador: AtomicU64::new(0),
            cerrada: AtomicBool::new(false),
        }),
    };
    let (tx, rx) = async_channel::unbounded();
    let lector = leer(conexion.clone(), lectura, tx);
    (conexion, rx, lector)
}

async fn leer<R: AsyncRead + Unpin>(conexion: Conexion, lectura: R, tx: Sender<Mensaje>) {
    let mut lineas = BufReader::new(lectura).lines();
    while let Some(linea) = lineas.next().await {
        let Ok(linea) = linea else { break };
        if linea.trim().is_empty() {
            continue;
        }
        let mensaje = parsear_linea(&linea).unwrap_or_else(|e| {
            Mensaje::Otro(MensajeOtro {
                valor: Value::String(linea),
                motivo: Some(e.to_string()),
            })
        });
        match mensaje {
            Mensaje::RespuestaControl(r) => {
                let pendiente = conexion
                    .interno
                    .pendientes
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&r.request_id);
                if let Some(p) = pendiente {
                    let _ = p.try_send(r.resultado);
                }
            }
            Mensaje::PeticionControl(p)
                if !matches!(p.peticion, PeticionDelCli::UsarHerramienta(_)) =>
            {
                // El CLI espera respuesta a toda petición; una que no
                // manejamos se rechaza para que no se quede bloqueado.
                if let PeticionDelCli::Otra { subtipo, .. } = &p.peticion {
                    let error = format!("Claude Deck no soporta «{subtipo}»");
                    let _ = conexion.escribir(&sobre_error(&p.request_id, &error)).await;
                }
            }
            // Si nadie escucha el canal hay que seguir leyendo igualmente: las
            // respuestas de control llegan por aquí.
            otro => {
                let _ = tx.send(otro).await;
            }
        }
    }
    conexion.interno.cerrada.store(true, Ordering::SeqCst);
    // Soltar los emisores despierta a quien espera una respuesta con error.
    conexion
        .interno
        .pendientes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
}

impl Conexion {
    pub fn esta_cerrada(&self) -> bool {
        self.interno.cerrada.load(Ordering::SeqCst)
    }

    async fn escribir(&self, valor: &Value) -> Result<(), Error> {
        let mut linea = serde_json::to_vec(valor)?;
        linea.push(b'\n');
        let mut escritor = self.interno.escritor.lock().await;
        let escritor = escritor.as_mut().ok_or(Error::Cerrada)?;
        escritor.write_all(&linea).await?;
        escritor.flush().await?;
        Ok(())
    }

    /// Envía una petición de control y espera su respuesta.
    pub async fn control(&self, peticion: &PeticionControl) -> Result<Value, Error> {
        self.control_crudo(serde_json::to_value(peticion)?).await
    }

    /// Como `control`, para subtipos que aún no tienen variante tipada.
    pub async fn control_crudo(&self, peticion: Value) -> Result<Value, Error> {
        if self.esta_cerrada() {
            return Err(Error::Cerrada);
        }
        let n = self.interno.contador.fetch_add(1, Ordering::SeqCst) + 1;
        let request_id = format!("deck-{n}");
        let (tx, rx) = async_channel::bounded(1);
        self.interno
            .pendientes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(request_id.clone(), tx);
        // El lector marca `cerrada` antes de vaciar los pendientes: si se cerró
        // justo después de la comprobación de arriba, nadie soltaría este.
        if self.esta_cerrada() {
            self.interno
                .pendientes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&request_id);
            return Err(Error::Cerrada);
        }
        if let Err(e) = self.escribir(&sobre_peticion(&request_id, &peticion)).await {
            self.interno
                .pendientes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&request_id);
            return Err(e);
        }
        match rx.recv().await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(Error::Control(e)),
            Err(_) => Err(Error::Cerrada),
        }
    }

    pub async fn inicializar(&self) -> Result<Value, Error> {
        self.control(&PeticionControl::Initialize {
            reenviar_texto_subagentes: true,
            detener_por_tarea: true,
        })
        .await
    }

    pub async fn interrumpir(&self) -> Result<(), Error> {
        self.control(&PeticionControl::Interrupt).await.map(drop)
    }

    pub async fn cambiar_modo(&self, modo: ModoPermisos) -> Result<(), Error> {
        self.control(&PeticionControl::SetPermissionMode { mode: modo })
            .await
            .map(drop)
    }

    pub async fn cambiar_modelo(&self, modelo: Option<String>) -> Result<(), Error> {
        self.control(&PeticionControl::SetModel { model: modelo })
            .await
            .map(drop)
    }

    /// Detiene un subagente u otra tarea. El CLI responde con éxito aunque el
    /// `task_id` no exista: la confirmación real es `task_updated`.
    pub async fn detener_tarea(&self, task_id: &str) -> Result<(), Error> {
        self.control(&PeticionControl::StopTask {
            task_id: task_id.to_owned(),
        })
        .await
        .map(drop)
    }

    /// Cambia ajustes de Claude Code en vivo, solo para esta sesión.
    pub async fn aplicar_ajustes(&self, ajustes: Value) -> Result<(), Error> {
        self.control(&PeticionControl::ApplyFlagSettings { settings: ajustes })
            .await
            .map(drop)
    }

    /// Ocupación de la ventana de contexto. No llama a la API.
    pub async fn uso_contexto(&self) -> Result<Value, Error> {
        self.control(&PeticionControl::GetContextUsage { detail: "summary" })
            .await
    }

    /// Envía un mensaje de usuario con solo texto.
    pub async fn enviar_texto(&self, texto: &str) -> Result<(), Error> {
        self.enviar_contenido(json!([{ "type": "text", "text": texto }]))
            .await
    }

    /// Envía un mensaje de usuario con bloques arbitrarios (texto, imágenes…).
    pub async fn enviar_contenido(&self, bloques: Value) -> Result<(), Error> {
        self.escribir(&mensaje_usuario(bloques)).await
    }

    /// Responde a un `can_use_tool` recibido como `Mensaje::PeticionControl`.
    pub async fn responder_permiso(
        &self,
        request_id: &str,
        permiso: &PermisoSolicitado,
        decision: &DecisionPermiso,
    ) -> Result<(), Error> {
        self.escribir(&sobre_exito(request_id, decision.a_json(permiso)))
            .await
    }

    /// Cierra stdin: el CLI termina el turno en curso y sale.
    pub async fn cerrar_entrada(&self) {
        let escritor = self.interno.escritor.lock().await.take();
        if let Some(mut e) = escritor {
            let _ = e.close().await;
        }
    }
}
