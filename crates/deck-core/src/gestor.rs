//! Gestor de pestañas: abre sesiones según las preferencias de cada proyecto,
//! persiste el estado y resucita las pestañas al arrancar con `--resume`.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_channel::{Receiver, Sender};
use claude_protocol::{FuentesConfig, ModoPermisos, OpcionesSesion};
use deck_store::{EstadoDeck, ModoPestana, PestanaGuardada, PrefsProyecto, Store};
use serde_json::Value;

use crate::actividad::{Actividad, Cambio};
use crate::sesion::{Comando, Evento, Lanzador, OpcionesDeck, Sesion};
use crate::sesiones::{self, OrigenTitulo, SesionEnDisco};
use crate::transcript;

#[derive(Debug, thiserror::Error)]
pub enum ErrorGestor {
    #[error(transparent)]
    Claude(#[from] claude_protocol::Error),
    #[error("no se pudo guardar el estado: {0}")]
    Store(#[from] std::io::Error),
    #[error("es una pestaña de terminal: se abre con deck-pty")]
    ModoNoSoportado,
    #[error("fallo interno al abrir la sesión; el detalle quedó en el registro")]
    Interno,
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
        self.interno
            .estado
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn sesion(&self, pestana: &str) -> Option<Sesion> {
        self.interno
            .sesiones
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(pestana)
            .cloned()
    }

    /// Cambia el estado persistido (workspaces, preferencias, ajustes de la UI)
    /// y lo guarda.
    pub fn modificar(&self, f: impl FnOnce(&mut EstadoDeck)) -> Result<(), ErrorGestor> {
        let mut estado = self
            .interno
            .estado
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut estado);
        Ok(self.interno.store.guardar(&estado)?)
    }

    /// Abre (o devuelve, si ya está abierta) la sesión de una pestaña. Si la
    /// pestaña trae `claude_session_id`, la retoma y repinta su historial.
    /// Lee un transcript que puede traer cualquier cosa: un panic ahí deja esa
    /// pestaña con un error en lugar de cargando para siempre.
    pub fn abrir(&self, pestana: PestanaGuardada) -> Result<Sesion, ErrorGestor> {
        std::panic::catch_unwind(AssertUnwindSafe(|| self.abrir_sesion(pestana)))
            .unwrap_or(Err(ErrorGestor::Interno))
    }

    fn abrir_sesion(&self, mut pestana: PestanaGuardada) -> Result<Sesion, ErrorGestor> {
        if let Some(s) = self.sesion(&pestana.id) {
            return Ok(s);
        }
        if pestana.modo != ModoPestana::Agentes {
            return Err(ErrorGestor::ModoNoSoportado);
        }
        let prefs = self
            .interno
            .estado
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .prefs(&pestana.cwd);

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
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(pestana.id.clone(), sesion.clone());
        self.modificar(|e| match e.pestana_mut(&pestana.id) {
            // Lo demás pudo cambiar desde que se copió: manda lo guardado.
            Some(p) => p.claude_session_id = pestana.claude_session_id,
            None => e.pestanas.push(pestana),
        })?;
        Ok(sesion)
    }

    /// Nombre puesto por el usuario. Vacío: la pestaña vuelve a aceptar
    /// títulos automáticos.
    pub fn renombrar(&self, pestana: &str, titulo: &str) -> Result<(), ErrorGestor> {
        let titulo = titulo.trim();
        self.modificar(|e| {
            if let Some(p) = e.pestana_mut(pestana) {
                p.titulo_manual = !titulo.is_empty();
                if p.titulo_manual {
                    p.titulo = titulo.to_owned();
                }
            }
        })
    }

    /// Título deducido por la app; no hace nada si el usuario puso uno.
    pub fn titulo_automatico(&self, pestana: &str, titulo: &str) -> Result<(), ErrorGestor> {
        self.modificar(|e| {
            if let Some(p) = e.pestana_mut(pestana).filter(|p| !p.titulo_manual) {
                p.titulo = titulo.trim().to_owned();
            }
        })
    }

    /// Pestaña que ya tiene esta sesión de Claude Code. Que además esté en
    /// marcha lo dice `sesion(&pestana)`.
    pub fn pestana_de_sesion(&self, session_id: &str) -> Option<String> {
        self.interno
            .estado
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pestanas
            .iter()
            .find(|p| p.claude_session_id.as_deref() == Some(session_id))
            .map(|p| p.id.clone())
    }

    /// Todas las sesiones del PC, señalando las que ya tienen pestaña (con el
    /// nombre que le puso el usuario). E/S síncrona: no llamar desde el hilo de
    /// la interfaz.
    pub fn listar_sesiones(&self) -> std::io::Result<Vec<SesionEnDisco>> {
        let mut sesiones = sesiones::listar_sesiones()?;
        self.marcar_pestanas(&mut sesiones);
        Ok(sesiones)
    }

    fn marcar_pestanas(&self, sesiones: &mut [SesionEnDisco]) {
        let estado = self
            .interno
            .estado
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for s in sesiones {
            let Some(p) = estado
                .pestanas
                .iter()
                .find(|p| p.claude_session_id.as_deref() == Some(&s.session_id))
            else {
                continue;
            };
            s.pestana = Some(p.id.clone());
            if p.titulo_manual {
                s.titulo = p.titulo.clone();
                s.origen_titulo = OrigenTitulo::Manual;
            }
        }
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
        if let Some(s) = self
            .interno
            .sesiones
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(pestana)
        {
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
                    self.anotar_modo(pestana);
                }
                Evento::Cambios { pestana, cambios } if cambios.contains(&Cambio::Modo) => {
                    self.anotar_modo(pestana);
                }
                Evento::Terminada { pestana, .. } => {
                    self.interno
                        .sesiones
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .remove(pestana);
                }
                _ => {}
            }
            let _ = self.interno.eventos_ui.send(e).await;
        }
    }

    /// Guarda el modo vigente, sea cual sea, para retomar la pestaña con él.
    fn anotar_modo(&self, pestana: &str) {
        let modo = self
            .sesion(pestana)
            .and_then(|s| s.actividad().salud.modo_permisos);
        let Some(modo) = modo.map(ModoPermisos::como_str) else {
            return;
        };
        let igual =
            self.estado().pestanas.iter().any(|p| {
                p.id == pestana && p.modo_permisos.as_deref().unwrap_or("default") == modo
            });
        if igual {
            return;
        }
        let r = self.modificar(|e| {
            if let Some(p) = e.pestana_mut(pestana) {
                p.modo_permisos = Some(modo.to_owned());
            }
        });
        if let Err(e) = r {
            let _ = self.interno.eventos_ui.try_send(Evento::Error {
                pestana: pestana.to_owned(),
                mensaje: e.to_string(),
            });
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

    fn gestor_en(dir: &std::path::Path) -> Gestor {
        let lanzar: Lanzador = Arc::new(|f| smol::spawn(f).detach());
        Gestor::nuevo(
            Store::en(dir).unwrap(),
            lanzar,
            async_channel::unbounded().0,
        )
        .unwrap()
        .0
    }

    #[test]
    fn el_titulo_manual_persiste_y_no_lo_pisa_uno_automatico() {
        let dir = std::env::temp_dir().join(format!("deck-titulos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let g = gestor_en(&dir);
        g.modificar(|e| {
            e.pestanas.push(PestanaGuardada {
                id: "t1".into(),
                titulo: "Viejo".into(),
                claude_session_id: Some("s1".into()),
                ..Default::default()
            })
        })
        .unwrap();
        g.titulo_automatico("t1", "Automático").unwrap();
        assert_eq!(g.estado().pestanas[0].titulo, "Automático");
        g.renombrar("t1", "  El mío ").unwrap();
        g.titulo_automatico("t1", "Otro").unwrap();

        // Tras «reiniciar» la app.
        let g = gestor_en(&dir);
        assert_eq!(g.estado().pestanas[0].titulo, "El mío");
        g.titulo_automatico("t1", "Otro").unwrap();
        assert_eq!(g.estado().pestanas[0].titulo, "El mío");

        assert_eq!(g.pestana_de_sesion("s1").as_deref(), Some("t1"));
        assert_eq!(g.pestana_de_sesion("s2"), None);
        let mut lista = vec![SesionEnDisco {
            session_id: "s1".into(),
            cwd: "C:/p".into(),
            titulo: "del transcript".into(),
            origen_titulo: OrigenTitulo::Automatico,
            modificada_ms: 0,
            mensajes_aprox: 1,
            rama: None,
            pestana: None,
        }];
        g.marcar_pestanas(&mut lista);
        assert_eq!(lista[0].pestana.as_deref(), Some("t1"));
        assert_eq!(lista[0].titulo, "El mío");

        g.renombrar("t1", "").unwrap();
        g.titulo_automatico("t1", "Otro").unwrap();
        assert_eq!(g.estado().pestanas[0].titulo, "Otro");
        let _ = std::fs::remove_dir_all(&dir);
    }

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
            ..PrefsProyecto::default()
        };
        let o = opciones_para(&p, &prefs);
        assert_eq!(o.reanudar.as_deref(), Some("s1"));
        assert_eq!(o.modelo.as_deref(), Some("opus"));
        assert_eq!(o.modelo_respaldo.as_deref(), Some("sonnet"));
        assert_eq!(o.modo_permisos, ModoPermisos::AcceptEdits);
        assert_eq!(o.fuentes_config, FuentesConfig::SoloProyecto);

        let auto = PestanaGuardada {
            modo_permisos: Some("bypassPermissions".into()),
            ..p.clone()
        };
        assert_eq!(
            opciones_para(&auto, &prefs).modo_permisos,
            ModoPermisos::BypassPermissions
        );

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
        assert_eq!(
            opciones_para(&p, &PrefsProyecto::default()).modelo_respaldo,
            None
        );
    }
}
