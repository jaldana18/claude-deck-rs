//! Lo que llega de Claude Deck v1 y las pestañas dormidas: las que se
//! restauran sin lanzar su proceso, porque v1 puede tenerlas vivas y dos
//! procesos sobre la misma sesión mezclarían su transcript.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use deck_core::{Actividad, Gestor, Sesion, transcript};
use deck_store::{
    ModoPestana, PestanaGuardada, Store,
    v1::{self, Importacion},
};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

use crate::app::{Capa, Deck, Pestana, ahora_ms};
use crate::capas::{marco, titulo_capa};
use crate::componentes::*;
use crate::presentacion::plural;
use crate::registro::EnFondo;
use crate::snippets;
use crate::tema::{Tema, espacio, texto};

const EN_USO_MS: u64 = 2 * 60 * 1000;
/// Lo que puede tardar un CLI en acabar de escribir tras pedirle que cierre.
const DESPEDIDA_MS: u64 = 15 * 1000;

pub enum PorConfirmar {
    Despertar { id: String, enviar: bool },
    Abrir(PestanaGuardada, Option<String>),
}

/// `DECK_V1` cambia el origen. Con datos de prueba (`DECK_DATOS`) no se busca
/// la instalación real.
fn origen() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|v: &OsString| !v.is_empty());
    var("DECK_V1").map(PathBuf::from).or_else(|| {
        if var("DECK_DATOS").is_some() {
            return None;
        }
        Some(PathBuf::from(var("APPDATA")?).join("claude-deck"))
    })
}

fn volcar(i: &Importacion, gestor: &Gestor, almacen: &Store) -> Result<Hecho, String> {
    let mut hecho = Hecho::default();
    gestor
        .modificar(|e| {
            let r = i.aplicar(e);
            let mut lista = snippets::leer(&e.ajustes);
            hecho.snippets = snippets::sumar(&mut lista, &i.snippets);
            if hecho.snippets > 0 {
                if !e.ajustes.is_object() {
                    e.ajustes = json!({});
                }
                e.ajustes["snippets"] = snippets::a_json(&lista);
            }
            hecho.pestanas = r.pestanas;
            hecho.proyectos = r.proyectos;
        })
        .map_err(|e| e.to_string())?;
    for p in &i.pestanas {
        if let Some(h) = &p.historial
            && hecho.pestanas.contains(&p.guardada.id)
            && let Err(e) = almacen.guardar_historial(&p.guardada.id, h)
        {
            log::error!("no se importó el historial de {}: {e}", p.guardada.id);
        }
    }
    Ok(hecho)
}

#[derive(Default)]
struct Hecho {
    pestanas: Vec<String>,
    snippets: usize,
    proyectos: usize,
}

impl Hecho {
    fn contar(&self, notas: &[String]) -> String {
        if self.pestanas.is_empty() && self.snippets == 0 && self.proyectos == 0 {
            return "No hay nada nuevo que importar de Claude Deck v1".into();
        }
        let partes: Vec<String> = [
            (self.pestanas.len(), "pestaña", "pestañas"),
            (self.snippets, "snippet", "snippets"),
            (
                self.proyectos,
                "proyecto con preferencias",
                "proyectos con preferencias",
            ),
        ]
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, uno, varios)| plural(n, uno, varios))
        .collect();
        let mut r = format!("Importado de Claude Deck v1: {}.", partes.join(", "));
        if !self.pestanas.is_empty() && !notas.is_empty() {
            r += &format!(" No todo pasa igual. Pestañas: {}.", notas.join("; "));
        }
        r
    }
}

/// En el primer arranque. `None`: no hay ninguna v1 que importar.
pub fn al_estrenar(gestor: &Gestor, almacen: &Store) -> Option<String> {
    let dir = origen().filter(|d| d.join("deck-state.json").is_file())?;
    Some(match v1::leer(&dir) {
        Ok(i) => match volcar(&i, gestor, almacen) {
            Ok(h) => h.contar(&i.notas),
            Err(e) => format!("No se pudo importar de Claude Deck v1: {e}"),
        },
        Err(e) => format!("No se pudo leer el estado de Claude Deck v1: {e}"),
    })
}

const PERMISOS_CORREGIDOS: &str = "v1_permisos_corregidos";

/// Las primeras versiones importaban sin su modo las pestañas en Auto total.
/// Se corrige una sola vez: después manda lo que se elija aquí.
pub fn corregir_permisos(gestor: &Gestor) {
    corregir_desde(origen(), gestor);
}

fn corregir_desde(origen: Option<PathBuf>, gestor: &Gestor) {
    let estado = gestor.estado();
    if estado.ajustes.get(PERMISOS_CORREGIDOS).is_some() {
        return;
    }
    let de_v1 = estado.pestanas.iter().any(|p| p.id.starts_with("v1-"));
    let importacion = match origen.filter(|d| de_v1 && d.join("deck-state.json").is_file()) {
        Some(d) => match v1::leer(&d) {
            Ok(i) => i,
            // Se vuelve a intentar en el próximo arranque.
            Err(e) => {
                log::error!("no se pudo leer el estado de v1: {e}");
                return;
            }
        },
        None => Importacion::default(),
    };
    let r = gestor.modificar(|e| {
        importacion.corregir_permisos(e);
        if !e.ajustes.is_object() {
            e.ajustes = json!({});
        }
        e.ajustes[PERMISOS_CORREGIDOS] = true.into();
    });
    if let Err(e) = r {
        log::error!("no se guardó la corrección de permisos: {e}");
    }
}

/// Las sesiones que esta app cerró al salir la última vez.
pub fn soltadas(ajustes: &Value) -> HashMap<String, u64> {
    ajustes
        .get("soltadas")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_u64()?)))
        .collect()
}

/// Escrito hace poco, y no por esta app antes de soltarlo.
fn en_uso(modificado: u64, soltada: Option<u64>, ahora: u64) -> bool {
    ahora.saturating_sub(modificado) < EN_USO_MS
        && soltada.is_none_or(|s| modificado > s + DESPEDIDA_MS)
}

impl Deck {
    pub fn importar_v1(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(dir) = origen().filter(|d| d.join("deck-state.json").is_file()) else {
            self.aviso = Some("No se encontró Claude Deck v1 en este equipo".into());
            return;
        };
        let leida = cx
            .background_executor()
            .en_fondo(async move { v1::leer(&dir) });
        cx.spawn(async move |this, cx| {
            let r = leida.await;
            this.update(cx, |d, cx| {
                d.aviso = Some(match r {
                    Ok(i) => d.incorporar(&i, cx),
                    Err(e) => format!("No se pudo leer el estado de Claude Deck v1: {e}"),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn incorporar(&mut self, i: &Importacion, cx: &mut Context<Self>) -> String {
        let hecho = match volcar(i, &self.gestor, &self.almacen) {
            Ok(h) => h,
            Err(e) => return format!("No se pudo importar de Claude Deck v1: {e}"),
        };
        let estado = self.gestor.estado();
        self.snippets = snippets::leer(&estado.ajustes);
        for g in &estado.pestanas {
            if hecho.pestanas.contains(&g.id) {
                let p = Pestana::dormida(g, self.solo_chat_nuevas, cx);
                self.pestanas.push(p);
                self.guardar_disposicion_de(self.pestanas.len() - 1, cx);
            }
        }
        hecho.contar(&i.notas)
    }

    pub fn soltar_todas(&mut self) {
        let ms = ahora_ms();
        let estado = self.gestor.estado();
        let vivas: serde_json::Map<String, Value> = self
            .pestanas
            .iter()
            .filter(|p| !p.dormida)
            .filter_map(|p| estado.pestanas.iter().find(|g| g.id == p.id))
            .filter_map(|g| Some((g.claude_session_id.clone()?, ms.into())))
            // Las cerradas hace poco también valen: el margen es de minutos.
            .chain(
                self.soltadas
                    .iter()
                    .filter(|(_, s)| ms.saturating_sub(**s) < EN_USO_MS)
                    .map(|(k, s)| (k.clone(), (*s).into())),
            )
            .collect();
        self.ajustar("soltadas", Value::Object(vivas));
    }

    fn sesion_en_uso(&self, g: &PestanaGuardada) -> bool {
        let Some(id) = &g.claude_session_id else {
            return false;
        };
        transcript::ruta_transcript(&g.cwd, id)
            .and_then(|r| modificado(&r))
            .is_some_and(|m| en_uso(m, self.soltadas.get(id).copied(), ahora_ms()))
    }

    /// Al ponerla a la vista, una conversación dormida se lee del disco y
    /// una terminal, que no se puede leer sin su proceso, se lanza.
    pub fn al_mostrar(&mut self, id: &str, lanzar_terminal: bool, cx: &mut Context<Self>) {
        let Some(p) = self.pestana_de(id).filter(|p| p.dormida) else {
            return;
        };
        if p.modo_pestana != ModoPestana::Agentes {
            if lanzar_terminal {
                self.despertar(id, false, cx);
            }
            return;
        }
        if p.pintando {
            return;
        }
        let id = id.to_owned();
        let estado = self.gestor.estado();
        let Some(g) = estado.pestanas.into_iter().find(|g| g.id == id) else {
            return;
        };
        let ruta = g
            .claude_session_id
            .and_then(|s| transcript::ruta_transcript(&g.cwd, &s));
        let fecha = ruta.as_deref().and_then(modificado);
        let Some(p) = self.pestana_de(&id) else {
            return;
        };
        // v1 puede haber seguido con ella desde la última vez.
        if p.sesion.is_some() && p.pintado_ms == fecha {
            return;
        }
        p.pintando = true;
        let lectura = cx.background_executor().en_fondo(async move {
            ruta.map_or_else(|| Ok(Actividad::new()), |r| transcript::repintar(&r))
        });
        cx.spawn(async move |this, cx| {
            let r = lectura.await;
            this.update(cx, |d, cx| {
                let Some(p) = d.pestana_de(&id) else { return };
                p.pintando = false;
                // Si ya contesta el proceso, trae la misma conversación al día.
                if p.sesion.is_some() && !p.de_lectura {
                    return;
                }
                match r {
                    Ok(a) => {
                        p.mostrar_guardada(Sesion::de_lectura(id.clone(), a));
                        p.pintado_ms = fecha;
                    }
                    Err(e) => {
                        p.mostrar_guardada(Sesion::de_lectura(id.clone(), Actividad::new()));
                        p.error = Some(format!("No se pudo leer la conversación guardada: {e}"));
                    }
                }
                d.titular(&id);
                d.buscar_lo_pendiente(&id, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Al empezar a escribir se adelanta el arranque. Si otra app la tiene
    /// abierta no se pregunta hasta enviar: cortaría a media palabra.
    pub fn despertar_al_teclear(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(p) = self.pestana_de(id) else { return };
        if !p.dormida || p.campo.read(cx).texto().trim().is_empty() {
            return;
        }
        let estado = self.gestor.estado();
        if let Some(g) = estado.pestanas.into_iter().find(|g| g.id == id)
            && !self.sesion_en_uso(&g)
        {
            self.despertar_ya(g, false, cx);
        }
    }

    /// Lanza el proceso de una pestaña dormida; no hace nada con las demás.
    pub fn despertar(&mut self, id: &str, enviar: bool, cx: &mut Context<Self>) {
        cx.notify();
        if !self.pestana_de(id).is_some_and(|p| p.dormida) {
            return;
        }
        let Some(g) = self
            .gestor
            .estado()
            .pestanas
            .into_iter()
            .find(|g| g.id == id)
        else {
            return;
        };
        if self.sesion_en_uso(&g) {
            self.preguntar(PorConfirmar::Despertar {
                id: id.to_owned(),
                enviar,
            });
            return;
        }
        self.despertar_ya(g, enviar, cx);
    }

    fn despertar_ya(&mut self, g: PestanaGuardada, enviar: bool, cx: &mut Context<Self>) {
        let Some(p) = self.pestana_de(&g.id) else {
            return;
        };
        p.dormida = false;
        p.enviar_al_conectar = enviar;
        self.lanzar(g, cx);
    }

    /// Abre en una pestaña nueva una sesión que ya existía, buscando `buscar`
    /// en ella cuando esté.
    pub fn abrir_o_preguntar(
        &mut self,
        g: PestanaGuardada,
        buscar: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sesion_en_uso(&g) {
            self.preguntar(PorConfirmar::Abrir(g, buscar));
        } else {
            self.abrir_ya(g, buscar, cx);
        }
        self.enfocar(window, cx);
        cx.notify();
    }

    fn abrir_ya(&mut self, g: PestanaGuardada, buscar: Option<String>, cx: &mut Context<Self>) {
        self.abrir_guardada(g, cx);
        if let Some(p) = self.actual_mut() {
            p.buscar_al_conectar = buscar;
        }
    }

    fn preguntar(&mut self, p: PorConfirmar) {
        self.por_confirmar = Some(p);
        self.capa = Some(Capa::EnUso);
    }

    fn abrir_igual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capa = None;
        match self.por_confirmar.take() {
            Some(PorConfirmar::Despertar { id, enviar }) => {
                let g = self
                    .gestor
                    .estado()
                    .pestanas
                    .into_iter()
                    .find(|g| g.id == id);
                if let Some(g) = g {
                    self.despertar_ya(g, enviar, cx);
                }
            }
            Some(PorConfirmar::Abrir(g, buscar)) => self.abrir_ya(g, buscar, cx),
            None => {}
        }
        self.enfocar(window, cx);
        cx.notify();
    }

    // ------------------------------------------------------------ pintado

    pub fn panel_en_uso(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        self.por_confirmar.as_ref()?;
        Some(
            marco(480., t)
                .mt(px(180.))
                .child(titulo_capa("Sesión en uso", t, cx))
                .child(
                    div()
                        .px(espacio::E7)
                        .pb(espacio::E7)
                        .flex()
                        .flex_col()
                        .gap(espacio::E6)
                        .child(
                            "Esta sesión parece abierta en otra app (Claude Deck v1). \
                             Retomarla aquí puede duplicar respuestas.",
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(espacio::E3)
                                .child(
                                    boton_secundario("en-uso-abrir", "Abrir igual", 32., t)
                                        .on_click(cx.listener(|d, _, w, cx| d.abrir_igual(w, cx))),
                                )
                                .child(
                                    boton_primario("en-uso-cancelar", "Cancelar", 32., t).on_click(
                                        cx.listener(|d, _, w, cx| {
                                            d.capa = None;
                                            d.por_confirmar = None;
                                            d.enfocar(w, cx);
                                            cx.notify();
                                        }),
                                    ),
                                ),
                        ),
                ),
        )
    }

    /// Encima del campo de una conversación dormida.
    pub fn franja_pausa(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        if !p.con_historia || !(p.dormida || p.de_lectura && p.arrancando()) {
            return None;
        }
        let texto = if p.sesion.is_none() {
            "Leyendo la conversación…"
        } else if p.dormida {
            "En pausa · se reanuda al escribir"
        } else {
            "Reanudando la sesión…"
        };
        let id = p.id.clone();
        Some(
            div()
                .flex()
                .items_center()
                .gap(espacio::E4)
                .text_size(px(texto::META.0))
                .text_color(t.texto_2)
                .child(div().flex_1().min_w_0().child(texto))
                .when(p.dormida && p.sesion.is_some(), |d| {
                    d.child(
                        boton_secundario("reanudar", "Reanudar", 26., t).on_click(cx.listener(
                            move |d, _, w, cx| {
                                d.despertar(&id, false, cx);
                                d.enfocar(w, cx);
                            },
                        )),
                    )
                }),
        )
    }

    pub fn pestana_dormida(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Div {
        let id = p.id.clone();
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(espacio::E5)
            .child(
                div()
                    .text_size(px(texto::META.0))
                    .text_color(t.texto_2)
                    .child("Esta terminal está en pausa."),
            )
            .child(
                boton_secundario("despertar", "Reanudar", 32., t).on_click(cx.listener(
                    move |d, _, w, cx| {
                        d.despertar(&id, false, cx);
                        d.enfocar(w, cx);
                    },
                )),
            )
    }
}

fn modificado(ruta: &Path) -> Option<u64> {
    let m = std::fs::metadata(ruta).ok()?;
    let d = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn el_modo_de_v1_se_recupera_una_sola_vez() {
        let dir = std::env::temp_dir().join(format!("deck-permisos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let v1 = dir.join("v1");
        std::fs::create_dir_all(&v1).unwrap();
        let viejo = json!({ "tabs": [{ "id": "a", "cwd": "C:\\Demo", "mode": "chat",
            "permissionMode": "bypassPermissions" }] })
        .to_string();
        std::fs::write(v1.join("deck-state.json"), &viejo).unwrap();
        let g = Gestor::nuevo(
            Store::en(dir.join("rs")).unwrap(),
            std::sync::Arc::new(|_| {}),
            async_channel::unbounded().0,
        )
        .unwrap()
        .0;
        g.modificar(|e| {
            for id in ["v1-a", "p1"] {
                e.pestanas.push(PestanaGuardada {
                    id: id.into(),
                    ..Default::default()
                });
            }
        })
        .unwrap();
        corregir_desde(Some(v1.clone()), &g);
        let modos = |g: &Gestor| -> Vec<Option<String>> {
            let e = g.estado();
            e.pestanas.into_iter().map(|p| p.modo_permisos).collect()
        };
        assert_eq!(modos(&g), [Some("bypassPermissions".into()), None]);

        g.modificar(|e| e.pestanas[0].modo_permisos = None).unwrap();
        corregir_desde(Some(v1.clone()), &g);
        assert_eq!(modos(&g), [None, None]);
        assert_eq!(
            std::fs::read_to_string(v1.join("deck-state.json")).unwrap(),
            viejo
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn solo_avisa_de_lo_que_escribio_otra_app() {
        let ahora = 10_000_000;
        assert!(en_uso(ahora - 30_000, None, ahora));
        assert!(!en_uso(ahora - EN_USO_MS, None, ahora));
        // La cerró esta app hace un momento.
        assert!(!en_uso(ahora - 30_000, Some(ahora - 35_000), ahora));
        // Y después la tocó otra.
        assert!(en_uso(ahora - 30_000, Some(ahora - 60_000), ahora));
    }
}
