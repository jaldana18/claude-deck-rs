//! Avisos abajo a la derecha: lo que pasa en las sesiones que no se están
//! viendo.

use std::time::Duration;

use gpui::{prelude::*, *};

use crate::app::Deck;
use crate::bandeja;
use crate::componentes::*;
use crate::presentacion::{self as pr, plural};
use crate::sucesos::{self, Clase, Suceso};
use crate::tema::{Estado, Tema, espacio, radio, texto};

const A_LA_VEZ: usize = 3;
const DURACION: Duration = Duration::from_secs(6);

pub struct Aviso {
    suceso: Suceso,
    /// Cuánto le queda; los que esperan respuesta no caducan.
    resta: Option<Duration>,
}

impl Deck {
    pub fn suceso(&mut self, mut s: Suceso) {
        if let Some(p) = self.pestanas.iter().find(|p| p.id == s.pestana) {
            s.texto = s.texto.replace(&format!("{}\\", p.cwd.display()), "");
        }
        let a_la_vista = self.ventana_activa
            && (self.centro || self.actual().is_some_and(|p| p.id == s.pestana));
        if s.clase != Clase::Agentes && !a_la_vista {
            if !self.ventana_activa {
                bandeja::avisar(&s.titulo, &s.texto, self.hwnd);
            }
            let espera = matches!(s.clase, Clase::Permiso | Clase::Pregunta);
            // De cada sesión basta con lo último que pasó.
            self.avisos
                .retain(|a| a.resta.is_none() || a.suceso.pestana != s.pestana);
            self.avisos.push(Aviso {
                suceso: s.clone(),
                resta: (!espera).then_some(DURACION),
            });
        }
        sucesos::registrar(&mut self.registro, s);
    }

    /// Quita los que ya no cuentan nada nuevo.
    pub fn podar_avisos(&mut self) {
        if self.avisos.is_empty() {
            return;
        }
        let vista = (self.ventana_activa && !self.centro)
            .then(|| self.actual().map(|p| p.id.clone()))
            .flatten();
        let mut avisos = std::mem::take(&mut self.avisos);
        avisos.retain(|a| {
            let s = &a.suceso;
            if vista.as_ref() == Some(&s.pestana) {
                return false;
            }
            let Some(p) = self.pestanas.iter().find(|p| p.id == s.pestana) else {
                return false;
            };
            if s.permiso.is_none() && a.resta.is_none() {
                return p.estado().0 == Estado::EsperaPermiso;
            }
            s.permiso.as_ref().is_none_or(|id| {
                p.sesion
                    .as_ref()
                    .is_some_and(|x| x.actividad().permisos.iter().any(|p| p.request_id == *id))
            })
        });
        self.avisos = avisos;
    }

    /// Con la ventana en segundo plano el tiempo no corre: nadie los ve.
    pub fn envejecer_avisos(&mut self, paso: Duration, cx: &mut Context<Self>) {
        if self.avisos.is_empty() || !self.ventana_activa {
            return;
        }
        for r in self.avisos.iter_mut().filter_map(|a| a.resta.as_mut()) {
            *r = r.saturating_sub(paso);
        }
        self.avisos.retain(|a| a.resta != Some(Duration::ZERO));
        cx.notify();
    }

    pub fn vista_avisos(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        if self.avisos.is_empty() {
            return None;
        }
        // Los que esperan respuesta no ceden su sitio a los pasajeros.
        let mut orden: Vec<&Aviso> = self.avisos.iter().collect();
        orden.sort_by_key(|a| a.resta.is_none());
        let sobran = orden.len().saturating_sub(A_LA_VEZ);
        let tarjetas = orden[sobran..].iter().enumerate().map(|(i, a)| {
            let s = &a.suceso;
            let e = s.estado();
            let accion = match s.clase {
                Clase::Permiso => "Revisar",
                Clase::Pregunta => "Responder",
                _ => "Abrir",
            };
            let id = s.pestana.clone();
            div()
                .w(px(400.))
                .flex()
                .items_center()
                .gap(espacio::E5)
                .p(espacio::E5)
                .rounded(radio::BLOQUE)
                .border_1()
                .border_color(match e {
                    Estado::EsperaPermiso => t.espera,
                    _ => t.borde_fuerte,
                })
                .bg(t.superficie)
                .shadow_lg()
                .occlude()
                .child(simbolo(e, 15., t, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(s.titulo.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(texto::META.0))
                                .text_color(t.texto_2)
                                .child(s.texto.clone()),
                        ),
                )
                .child(
                    boton_secundario(("aviso", i), accion, 28., t)
                        .flex_none()
                        .on_click(cx.listener(move |d, _, w, cx| d.ir_a_pestana(&id, w, cx))),
                )
        });
        Some(
            div()
                .absolute()
                .right(px(16.))
                .bottom(px(42.))
                .flex()
                .flex_col()
                .items_end()
                .gap(espacio::E3)
                .children((sobran > 0).then(|| {
                    div()
                        .px(espacio::E4)
                        .py(espacio::E1)
                        .rounded(radio::BOTON)
                        .border_1()
                        .border_color(t.borde_fuerte)
                        .bg(t.superficie)
                        .shadow_md()
                        .text_size(px(texto::META.0))
                        .text_color(t.texto_2)
                        .child(format!("y {sobran} más en el Centro de mando"))
                }))
                .children(tarjetas),
        )
    }

    // ------------------------------------------------------------ bandeja

    pub fn alternar_bandeja(&mut self, cx: &mut Context<Self>) {
        let si = !bandeja::activa();
        bandeja::activar(si);
        self.ajustar(crate::preferencias::BANDEJA, si.into());
        cx.notify();
    }

    pub fn resumir_en_bandeja(&self) {
        let trabajan = self
            .pestanas
            .iter()
            .filter(|p| matches!(p.estado().0, Estado::Ejecutando | Estado::Pensando))
            .count();
        let mut partes = Vec::new();
        match self.pendientes() {
            0 => {}
            1 => partes.push("1 te necesita".to_owned()),
            n => partes.push(format!("{n} te necesitan")),
        }
        if trabajan > 0 {
            partes.push(format!("{trabajan} trabajando"));
        }
        bandeja::resumir(match (self.pestanas.len(), partes.is_empty()) {
            (0, _) => "sin sesiones abiertas".into(),
            (n, true) => format!("{} en reposo", plural(n, "sesión", "sesiones")),
            _ => pr::acortar(&partes.join(", "), 100),
        });
    }
}
