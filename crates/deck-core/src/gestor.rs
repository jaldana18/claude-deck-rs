//! Gestor de pestañas: abre sesiones según las preferencias de cada proyecto,
//! persiste el estado y resucita las pestañas al arrancar con `--resume`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_channel::{Receiver, Sender};
use claude_protocol::{FuentesConfig, ModoPermisos, OpcionesSesion};
use deck_store::{EstadoDeck, ModoPestana, PestanaGuardada, PrefsProyecto, Store};
use serde_json::Value;

use crate::actividad::{Actividad, Cambio};
use crate::sesion::{Comando, Evento, Lanzador, OpcionesDeck, Sesion};
use crate::transcript;

#[derive(Debug, thiserror::Error)]
pub enum ErrorGestor {
    #[error(transparent)]
    Claude(#[from] claude_protocol::Error),
    #[error("no se pudo guardar el estado: {0}")]
    Store(#[from] std::io::Error),
    #[error("las pestañas de terminal aún no están soportadas")]
    ModoNoSoportado,
}

#[derive(Clone)]
pub struct Gestor {
    interno: Arc<Interno>,
}

struct Interno {
    store: Store,
    estado: Mutex<EstadoDeck>,
    sesiones: Mutex<HashMap<String, Sesion>>,
    lanzar: Lanzador,
    /// Canal que reciben las sesiones; el gestor lo reenvía a la UI.
    eventos: Sender<Evento>,
    eventos_ui: Sender<Evento>,
}

impl Gestor {
    /// Carga el estado guardado. Si el archivo estaba dañado, devuelve dónde
    /// quedó apartado para avisar al usuario.
    pub fn nuevo(
        store: Store,
        lanzar: Lanzador,
        eventos_ui: Sender<Evento>,
    ) -> std::io::Result<(Gestor, Option<PathBuf>)> {
        let carga = store.cargar()?;
        let (tx, rx) = async_channel::unbounded();
        let gestor = Gestor {
            interno: Arc::new(Interno {
                store,
                estado: Mutex::new(carga.estado),
                sesiones: Mutex::new(HashMap::new()),
                lanzar: lanzar.clone(),
                eventos: tx,
                eventos_ui,
            }),
        };
        let g = gestor.clone();
        lanzar(Box::pin(async move { g.reenviar(rx).await }));
        Ok((gestor, carga.apartado))
    }

    pub fn estado(&self) -> EstadoDeck {
        self.interno.estado.lock().unwrap().clone()
    }

    pub fn sesion(&self, pestana: &str) -> Option<Sesion> {
        self.interno.sesiones.lock().unwrap().get(pestana).cloned()
    }

    /// Cambia el estado persistido (workspaces, preferencias, ajustes de la UI)
    /// y lo guarda.
    pub fn modificar(&self, f: impl FnOnce(&mut EstadoDeck)) -> Result<(), ErrorGestor> {
        let mut estado = self.interno.estado.lock().unwrap();
        f(&mut estado);
        Ok(self.interno.store.guardar(&estado)?)
    }

    /// Abre (o devuelve, si ya está abierta) la sesión de una pestaña. Si la
    /// pestaña trae `claude_session_id`, la retoma y repinta su historial.
    pub fn abrir(&self, mut pestana: PestanaGuardada) -> Result<Sesion, ErrorGestor> {
        if let Some(s) = self.sesion(&pestana.id) {
            return Ok(s);
        }
        if pestana.modo != ModoPestana::Agentes {
            return Err(ErrorGestor::ModoNoSoportado);
        }
        let prefs = self.interno.estado.lock().unwrap().prefs(&pestana.cwd);

        let mut actividad = Actividad::new();
        if let Some(id) = &pestana.claude_session_id {
            match transcript::ruta_transcript(&pestana.cwd, id).map(|r| transcript::repintar(&r)) {
                Some(Ok(a)) => actividad = a,
                // Sin transcript, `--resume` fallaría: se empieza de cero.
                _ => pestana.claude_session_id = None,
            }
        }

        let sesion = Sesion::iniciar_con(
            pestana.id.clone(),
            &opciones_para(&pestana, &prefs),
            OpcionesDeck {
                autocompactar: prefs.autocompactar,
            },
            actividad,
            self.interno.lanzar.clone(),
            self.interno.eventos.clone(),
        )?;
        self.interno
            .sesiones
            .lock()
            .unwrap()
            .insert(pestana.id.clone(), sesion.clone());
        self.modificar(|e| match e.pestana_mut(&pestana.id) {
            Some(p) => *p = pestana,
            None => e.pestanas.push(pestana),
        })?;
        Ok(sesion)
    }

    /// Resucita todas las pestañas de agentes guardadas.
    pub fn restaurar(&self) -> Vec<(String, Result<Sesion, ErrorGestor>)> {
        let pestanas: Vec<_> = self
            .estado()
            .pestanas
            .into_iter()
            .filter(|p| p.modo == ModoPestana::Agentes)
            .collect();
        pestanas
            .into_iter()
            .map(|p| (p.id.clone(), self.abrir(p)))
            .collect()
    }

    /// Cierra la sesión y olvida la pestaña.
    pub fn cerrar(&self, pestana: &str) -> Result<(), ErrorGestor> {
        if let Some(s) = self.interno.sesiones.lock().unwrap().remove(pestana) {
            s.enviar(Comando::Cerrar);
        }
        self.modificar(|e| {
            e.pestanas.retain(|p| p.id != pestana);
            for w in &mut e.workspaces {
                w.pestanas.retain(|p| p != pestana);
            }
        })
    }

    async fn reenviar(&self, rx: Receiver<Evento>) {
        while let Ok(e) = rx.recv().await {
            match &e {
                Evento::Cambios { pestana, cambios } if cambios.contains(&Cambio::Sesion) => {
                    self.anotar_sesion(pestana);
                }
                Evento::Terminada { pestana, .. } => {
                    self.interno.sesiones.lock().unwrap().remove(pestana);
                }
                _ => {}
            }
            let _ = self.interno.eventos_ui.send(e).await;
        }
    }

    /// Guarda el session id en cuanto el CLI lo anuncia: si el PC se apaga a
    /// mitad del primer turno, la pestaña ya se puede retomar.
    fn anotar_sesion(&self, pestana: &str) {
        let Some(id) = self
            .sesion(pestana)
            .and_then(|s| s.actividad().session_id.clone())
        else {
            return;
        };
        let mut cambiado = false;
        let r = self.modificar(|e| {
            if let Some(p) = e.pestana_mut(pestana)
                && p.claude_session_id.as_deref() != Some(&id)
            {
                p.claude_session_id = Some(id);
                cambiado = true;
            }
        });
        if let Err(e) = r
            && cambiado
        {
            let _ = self.interno.eventos_ui.try_send(Evento::Error {
                pestana: pestana.to_owned(),
                mensaje: e.to_string(),
            });
        }
    }
}

/// Opciones del CLI para una pestaña según las preferencias de su proyecto.
pub fn opciones_para(pestana: &PestanaGuardada, prefs: &PrefsProyecto) -> OpcionesSesion {
    let mut o = OpcionesSesion::nuevas(&pestana.cwd);
    o.modelo = pestana.modelo.clone().or_else(|| prefs.modelo.clone());
    // El CLI rechaza arrancar si el respaldo coincide con el modelo principal.
    o.modelo_respaldo = pestana
        .modelo_respaldo
        .clone()
        .or_else(|| prefs.modelo_respaldo.clone())
        .filter(|r| Some(r) != o.modelo.as_ref());
    o.modo_permisos = pestana
        .modo_permisos
        .as_ref()
        .and_then(|m| serde_json::from_value::<ModoPermisos>(Value::String(m.clone())).ok())
        .unwrap_or(ModoPermisos::Default);
    // La UI confirma con el usuario antes de pasar a este modo; sin el flag
    // el CLI lo ignoraría en vivo.
    o.permitir_bypass = true;
    o.fuentes_config = if prefs.usa_config_global {
        FuentesConfig::Todas
    } else {
        FuentesConfig::SoloProyecto
    };
    o.reanudar = pestana.claude_session_id.clone();
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opciones_respetan_pestana_y_proyecto() {
        let p = PestanaGuardada {
            id: "t".into(),
            cwd: r"C:\Proy".into(),
            claude_session_id: Some("s1".into()),
            modo_permisos: Some("acceptEdits".into()),
            ..Default::default()
        };
        let prefs = PrefsProyecto {
            usa_config_global: false,
            modelo: Some("opus".into()),
            modelo_respaldo: Some("sonnet".into()),
            autocompactar: None,
        };
        let o = opciones_para(&p, &prefs);
        assert_eq!(o.reanudar.as_deref(), Some("s1"));
        assert_eq!(o.modelo.as_deref(), Some("opus"));
        assert_eq!(o.modelo_respaldo.as_deref(), Some("sonnet"));
        assert_eq!(o.modo_permisos, ModoPermisos::AcceptEdits);
        assert_eq!(o.fuentes_config, FuentesConfig::SoloProyecto);

        // El modelo de la pestaña manda sobre el del proyecto; un modo
        // desconocido cae en `default`.
        let p = PestanaGuardada {
            modelo: Some("haiku".into()),
            modo_permisos: Some("inventado".into()),
            ..p
        };
        let o = opciones_para(&p, &PrefsProyecto::default());
        assert_eq!(o.modelo.as_deref(), Some("haiku"));
        assert_eq!(o.modo_permisos, ModoPermisos::Default);
        assert_eq!(o.fuentes_config, FuentesConfig::Todas);

        // Un respaldo igual al modelo principal se descarta.
        let p = PestanaGuardada {
            modelo_respaldo: Some("haiku".into()),
            ..p
        };
        assert_eq!(opciones_para(&p, &PrefsProyecto::default()).modelo_respaldo, None);
    }
}
