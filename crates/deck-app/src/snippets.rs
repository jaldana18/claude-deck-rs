//! Textos guardados que se insertan o se envían desde la paleta.

use std::path::Path;

use deck_store::v1::SnippetV1;
use gpui::{prelude::*, *};
use serde_json::{Value, json};

use crate::app::{Capa, Deck, ahora_ms};
use crate::barra::Desplazable as _;
use crate::campo::{Campo, EventoCampo};
use crate::capas::{marco, titulo_capa};
use crate::componentes::*;
use crate::pestanas::carpeta;
use crate::presentacion as pr;
use crate::tema::{Tema, espacio, radio, texto};

#[derive(Clone, Debug, PartialEq)]
pub struct Snippet {
    pub id: String,
    pub nombre: String,
    pub texto: String,
    /// Se manda al elegirlo, sin pasar por el campo.
    pub enviar: bool,
    /// Solo en este proyecto, como `clave_proyecto`.
    pub proyecto: Option<String>,
}

impl Snippet {
    fn de(v: &Value) -> Option<Snippet> {
        let t = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        Some(Snippet {
            id: t("id")?,
            nombre: t("nombre")?,
            texto: t("texto")?,
            enviar: v.get("enviar").and_then(Value::as_bool).unwrap_or(false),
            proyecto: t("proyecto"),
        })
    }

    fn a_json(&self) -> Value {
        json!({
            "id": self.id,
            "nombre": self.nombre,
            "texto": self.texto,
            "enviar": self.enviar,
            "proyecto": self.proyecto,
        })
    }
}

/// Sin nada guardado todavía se ofrecen unos cuantos de partida.
pub fn leer(ajustes: &Value) -> Vec<Snippet> {
    match ajustes.get("snippets").and_then(Value::as_array) {
        Some(v) => v.iter().filter_map(Snippet::de).collect(),
        None => [
            ("revisar", "Revisar los cambios", "/code-review", true),
            ("compactar", "Compactar el contexto", "/compact", true),
            ("ultrathink", "Pensar a fondo", "ultrathink ", false),
        ]
        .into_iter()
        .map(|(id, nombre, texto, enviar)| Snippet {
            id: id.into(),
            nombre: nombre.into(),
            texto: texto.into(),
            enviar,
            proyecto: None,
        })
        .collect(),
    }
}

pub fn a_json(snippets: &[Snippet]) -> Value {
    Value::Array(snippets.iter().map(Snippet::a_json).collect())
}

/// Añade los de v1 cuyo texto no esté ya, y dice cuántos.
pub fn sumar(snippets: &mut Vec<Snippet>, de_v1: &[SnippetV1]) -> usize {
    let antes = snippets.len();
    for s in de_v1 {
        let igual = |x: &Snippet| x.texto.trim() == s.texto.trim() && x.proyecto == s.proyecto;
        if !snippets.iter().any(igual) {
            snippets.push(Snippet {
                id: s.id.clone(),
                nombre: s.nombre.clone(),
                texto: s.texto.clone(),
                enviar: s.enviar,
                proyecto: s.proyecto.clone(),
            });
        }
    }
    snippets.len() - antes
}

pub struct Editor {
    /// `None`: uno nuevo.
    elegido: Option<String>,
    nombre: Entity<Campo>,
    texto: Entity<Campo>,
    enviar: bool,
    solo_proyecto: bool,
}

impl Deck {
    /// Los que valen en la pestaña a la vista, por nombre.
    pub fn snippets_de_aqui(&self) -> Vec<Snippet> {
        let aqui = self.actual().map(|p| clave(&p.cwd));
        self.snippets
            .iter()
            .filter(|s| s.proyecto.is_none() || s.proyecto == aqui)
            .cloned()
            .collect()
    }

    pub fn usar_snippet(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.capa = None;
        let Some(s) = self.snippets.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        if self.centro {
            self.centro = false;
        }
        let Some(p) = self.actual() else {
            return cx.notify();
        };
        if let Some(tui) = &p.tui {
            tui.vista.update(cx, |v, cx| {
                v.escribir(s.texto.as_bytes(), cx);
                if s.enviar {
                    v.escribir("\r", cx);
                }
            });
            self.enfocar(window, cx);
            return cx.notify();
        }
        // Con algo a medio escribir no se envía: se perdería o se mezclaría.
        let libre = p.campo.read(cx).texto().trim().is_empty() && p.adjuntos.is_empty();
        let id = p.id.clone();
        if s.enviar && libre && (p.puede_escribir() || p.dormida) {
            p.campo.update(cx, |c, cx| c.poner(&s.texto, cx));
            self.enviar_mensaje(&id, cx);
        } else {
            p.campo.update(cx, |c, cx| {
                let junto = format!("{}{}", c.texto(), s.texto);
                c.poner(&junto, cx)
            });
        }
        self.enfocar(window, cx);
        cx.notify();
    }

    pub fn abrir_snippets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.alternar_capa(Capa::Snippets, window, cx);
        if self.capa == Some(Capa::Snippets) {
            self.editar_snippet(None, window, cx);
        }
    }

    fn editar_snippet(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let s = id
            .as_ref()
            .and_then(|id| self.snippets.iter().find(|s| s.id == *id))
            .cloned();
        let nombre = cx.new(|cx| Campo::de_una_linea("Nombre", cx));
        let campo = cx.new(|cx| Campo::nuevo("Lo que se escribirá en el mensaje", cx));
        for (c, v) in [
            (&nombre, s.as_ref().map(|s| s.nombre.clone())),
            (&campo, s.as_ref().map(|s| s.texto.clone())),
        ] {
            c.update(cx, |c, cx| c.poner(&v.unwrap_or_default(), cx));
            cx.subscribe_in(c, window, |d, _, e, w, cx| {
                if matches!(e, EventoCampo::Enviar) {
                    d.guardar_snippet(w, cx)
                } else {
                    cx.notify()
                }
            })
            .detach();
        }
        window.focus(&nombre.focus_handle(cx), cx);
        self.editor_snippets = Some(Editor {
            elegido: s.as_ref().map(|s| s.id.clone()),
            nombre,
            texto: campo,
            enviar: s.as_ref().is_some_and(|s| s.enviar),
            solo_proyecto: s.is_some_and(|s| s.proyecto.is_some()),
        });
        cx.notify();
    }

    fn guardar_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let aqui = self.actual().map(|p| clave(&p.cwd));
        let Some(e) = &self.editor_snippets else {
            return;
        };
        let nombre = e.nombre.read(cx).texto().trim().to_owned();
        let texto = e.texto.read(cx).texto().to_owned();
        if texto.trim().is_empty() {
            return;
        }
        let previo = e
            .elegido
            .as_ref()
            .and_then(|id| self.snippets.iter().position(|s| s.id == *id));
        let s = Snippet {
            id: e
                .elegido
                .clone()
                .unwrap_or_else(|| format!("s{}", ahora_ms())),
            nombre: if nombre.is_empty() {
                pr::acortar(texto.lines().next().unwrap_or_default(), 40)
            } else {
                nombre
            },
            texto,
            enviar: e.enviar,
            // Al editar uno de otro proyecto, sigue siendo de aquel.
            proyecto: e
                .solo_proyecto
                .then(|| {
                    previo
                        .and_then(|i| self.snippets[i].proyecto.clone())
                        .or(aqui)
                })
                .flatten(),
        };
        let id = s.id.clone();
        match previo {
            Some(i) => self.snippets[i] = s,
            None => self.snippets.push(s),
        }
        self.persistir_snippets();
        self.editar_snippet(Some(id), window, cx);
    }

    fn borrar_snippet(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.snippets.retain(|s| s.id != id);
        self.persistir_snippets();
        self.editar_snippet(None, window, cx);
    }

    fn persistir_snippets(&mut self) {
        self.ajustar("snippets", a_json(&self.snippets));
    }

    pub fn panel_snippets(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let e = self.editor_snippets.as_ref()?;
        let hover = t.hover;
        let fila = |clave: ElementId, activa: bool| {
            div()
                .id(clave)
                .min_h(px(34.))
                .flex_none()
                .flex()
                .items_center()
                .gap(espacio::E3)
                .px(espacio::E4)
                .rounded(radio::BOTON)
                .cursor_pointer()
                .when(activa, |d| d.bg(t.acento_suave))
                .when(!activa, |d| d.hover(move |s| s.bg(hover)))
        };
        let lista = div()
            .id("snippets-lista")
            .w(px(240.))
            .flex_none()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(espacio::E1)
            .p(espacio::E4)
            .border_r_1()
            .border_color(t.borde_suave)
            .child(
                fila("snippet-nuevo".into(), e.elegido.is_none())
                    .child(icono("ui/mas.svg", 11., t.acento))
                    .child(div().text_color(t.acento).child("Nuevo"))
                    .on_click(cx.listener(|d, _, w, cx| d.editar_snippet(None, w, cx))),
            )
            .children(self.snippets.iter().enumerate().map(|(i, s)| {
                let id = s.id.clone();
                fila(("snippet", i).into(), e.elegido.as_ref() == Some(&s.id))
                    .child(div().min_w_0().truncate().child(s.nombre.clone()))
                    .on_click(
                        cx.listener(move |d, _, w, cx| d.editar_snippet(Some(id.clone()), w, cx)),
                    )
            }));
        let caja = |clave: &'static str, c: Entity<Campo>| {
            let foco = c.focus_handle(cx);
            div()
                .id(clave)
                .cursor_text()
                .on_click(move |_, w, cx| w.focus(&foco, cx))
                .px(espacio::E4)
                .py(espacio::E3)
                .rounded(radio::BOTON)
                .border_1()
                .border_color(t.borde_fuerte)
                .bg(t.superficie)
                .child(c)
        };
        let rotulo = |s: &'static str| {
            div()
                .text_size(px(texto::META.0))
                .text_color(t.texto_2)
                .child(s)
        };
        let opcion = |nombre: String, palanca: Stateful<Div>| {
            div()
                .flex()
                .items_center()
                .gap(espacio::E4)
                .child(palanca)
                .child(nombre)
        };
        let aqui = self
            .actual()
            .map_or_else(|| "este proyecto".into(), carpeta);
        let listo = !e.texto.read(cx).texto().trim().is_empty();
        let formulario = div()
            .on_action(cx.listener(|d, _: &crate::campo::Completar, w, cx| {
                if let Some(e) = &d.editor_snippets {
                    let nombre = e.nombre.focus_handle(cx);
                    let texto = e.texto.focus_handle(cx);
                    let otro = if nombre.is_focused(w) { texto } else { nombre };
                    w.focus(&otro, cx);
                }
            }))
            .flex_1()
            .min_w_0()
            .p(espacio::E7)
            .flex()
            .flex_col()
            .gap(espacio::E4)
            .child(rotulo("Nombre"))
            .child(caja("snippet-caja-nombre", e.nombre.clone()))
            .child(rotulo("Texto"))
            .child(caja("snippet-caja-texto", e.texto.clone()).min_h(px(110.)))
            .child(opcion(
                "Enviarlo al elegirlo".into(),
                interruptor("snippet-enviar", e.enviar, t).on_click(cx.listener(|d, _, _, cx| {
                    if let Some(e) = &mut d.editor_snippets {
                        e.enviar = !e.enviar;
                    }
                    cx.notify();
                })),
            ))
            .child(opcion(
                format!("Solo en {aqui}"),
                interruptor("snippet-proyecto", e.solo_proyecto, t).on_click(cx.listener(
                    |d, _, _, cx| {
                        if let Some(e) = &mut d.editor_snippets {
                            e.solo_proyecto = !e.solo_proyecto;
                        }
                        cx.notify();
                    },
                )),
            ))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap(espacio::E3)
                    .child(
                        boton_primario("snippet-guardar", "Guardar", 32., t)
                            .when(!listo, |d| d.opacity(0.5).cursor_default())
                            .on_click(cx.listener(|d, _, w, cx| d.guardar_snippet(w, cx))),
                    )
                    .children(e.elegido.clone().map(|id| {
                        let usar = id.clone();
                        div()
                            .flex()
                            .flex_1()
                            .gap(espacio::E3)
                            .child(boton_secundario("snippet-usar", "Usar", 32., t).on_click(
                                cx.listener(move |d, _, w, cx| d.usar_snippet(&usar, w, cx)),
                            ))
                            .child(div().flex_1())
                            .child(
                                boton_secundario("snippet-borrar", "Eliminar", 32., t)
                                    .text_color(t.error)
                                    .on_click(
                                        cx.listener(move |d, _, w, cx| {
                                            d.borrar_snippet(&id, w, cx)
                                        }),
                                    ),
                            )
                    })),
            );
        Some(
            marco(760., t)
                .mt(px(100.))
                .child(titulo_capa("Snippets", t, cx))
                .child(
                    div()
                        .h(px(430.))
                        .flex()
                        .border_t_1()
                        .border_color(t.borde_suave)
                        .child(lista.con_barra())
                        .child(formulario),
                ),
        )
    }
}

fn clave(cwd: &Path) -> String {
    deck_store::clave_proyecto(cwd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn se_guardan_y_se_leen_igual() {
        let de_partida = leer(&json!({}));
        assert_eq!(de_partida.len(), 3);
        let v: Vec<Value> = de_partida.iter().map(Snippet::a_json).collect();
        assert_eq!(leer(&json!({ "snippets": v })), de_partida);
        // Borrarlos todos no los hace volver.
        assert!(leer(&json!({ "snippets": [] })).is_empty());
    }

    #[test]
    fn los_de_v1_no_se_duplican() {
        let v1 = |id: &str, texto: &str, proyecto: Option<&str>| SnippetV1 {
            id: id.into(),
            nombre: id.into(),
            texto: texto.into(),
            enviar: false,
            proyecto: proyecto.map(Into::into),
        };
        let mut s = leer(&json!({}));
        let nuevos = [
            v1("a", "/compact", None),
            v1("b", "sigue", None),
            v1("c", "sigue", Some("c:/demo")),
        ];
        assert_eq!(sumar(&mut s, &nuevos), 2);
        assert_eq!(sumar(&mut s, &nuevos), 0);
    }
}
