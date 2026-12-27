//! Barra lateral de 60 px y panel de Salud.

use std::f32::consts::TAU;

use deck_core::{Actividad, PRINCIPAL};
use gpui::{prelude::*, *};

use crate::app::{Capa, Deck, Panel, Pestana};
use crate::componentes::*;
use crate::presentacion::{self as pr, porcentaje};
use crate::tema::Tema;

pub const ANCHO: f32 = 304.;
/// A partir de aquí conviene compactar.
const AVISO: f64 = 0.70;

impl Deck {
    pub fn barra_lateral(&self, a: Option<&Actividad>, t: &Tema, cx: &mut Context<Self>) -> Div {
        let fraccion = a.and_then(|a| a.salud.fraccion_contexto());
        let alto = fraccion.is_some_and(|f| f >= AVISO);
        let salud = self.panel == Some(Panel::Salud);
        let color = if salud {
            t.acento
        } else if alto {
            t.espera
        } else {
            t.texto_2
        };
        let casilla = |id: &'static str| {
            div()
                .id(id)
                .size(px(52.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.))
                .rounded(px(8.))
                .text_size(px(11.))
                .line_height(px(14.))
        };
        let proximamente = |id: &'static str, ruta: &'static str, nombre: &'static str| {
            casilla(id)
                .h(px(62.))
                .text_color(t.texto_2)
                .child(icono(ruta, 20., t.texto_2))
                .child(nombre)
                .child(
                    div()
                        .text_size(px(8.5))
                        .line_height(px(10.))
                        .whitespace_nowrap()
                        .text_color(t.texto_3)
                        .child("próximamente"),
                )
                .tooltip(pista_de(format!("{nombre}: próximamente")))
        };
        let hover = t.hover;
        let boton = |panel: Panel,
                     id: &'static str,
                     ruta: &'static str,
                     nombre: &'static str,
                     pista: &'static str,
                     cx: &mut Context<Self>| {
            let abierto = self.panel == Some(panel);
            let color = if abierto { t.acento } else { t.texto_2 };
            casilla(id)
                .cursor_pointer()
                .when(abierto, |d| d.bg(t.acento_suave))
                .when(!abierto, |d| d.hover(move |s| s.bg(hover)))
                .text_color(color)
                .child(icono(ruta, 20., color))
                .child(nombre)
                .tooltip(pista_de(pista))
                .on_click(cx.listener(move |d, _, w, cx| d.alternar_panel(panel, w, cx)))
        };
        div()
            .w(px(60.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .pt(px(6.))
            .bg(t.barra)
            .border_l_1()
            .border_color(t.borde)
            .child(
                casilla("salud")
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .when(salud, |d| d.bg(t.acento_suave))
                    .child(anillo(fraccion.unwrap_or(0.) as f32, color, t.borde))
                    .child(
                        div()
                            .text_color(color)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(match fraccion {
                                Some(f) => porcentaje(f),
                                None => "Salud".into(),
                            }),
                    )
                    .tooltip(pista_de("Salud de la sesión"))
                    .on_click(cx.listener(|d, _, w, cx| d.alternar_panel(Panel::Salud, w, cx))),
            )
            .child(boton(
                Panel::Ramas,
                "ramas",
                "paneles/ramas.svg",
                "Ramas",
                "Ramas y commits (Ctrl Mayús R)",
                cx,
            ))
            .child(proximamente("sprint", "paneles/sprint.svg", "Sprint"))
            .child(boton(
                Panel::Terminal,
                "terminal",
                "paneles/terminal.svg",
                "Terminal",
                "Consola del proyecto (Ctrl Ñ)",
                cx,
            ))
    }

    pub fn panel_salud(
        &self,
        p: &Pestana,
        a: &Actividad,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let s = &a.salud;
        let fraccion = s.fraccion_contexto();
        let alto = fraccion.is_some_and(|f| f >= AVISO);
        let auto = self.gestor.estado().prefs(&p.cwd).autocompactar;
        let (nota, color_nota, peso) = if s.compactando {
            ("Compactando…", t.ejecutando, FontWeight::SEMIBOLD)
        } else if alto {
            ("Conviene compactar", t.espera, FontWeight::SEMIBOLD)
        } else if fraccion.is_some() {
            ("Todo en orden", t.texto_2, FontWeight::NORMAL)
        } else {
            (
                "Sin datos hasta el primer turno",
                t.texto_2,
                FontWeight::NORMAL,
            )
        };
        let cifra = |valor: String, nombre: &'static str| {
            div()
                .flex()
                .items_baseline()
                .gap(px(4.))
                .child(
                    mono(valor)
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.texto),
                )
                .child(nombre)
        };
        let fila = |nombre: &'static str, valor: String| {
            div()
                .flex()
                .justify_between()
                .gap(px(10.))
                .child(nombre)
                .child(div().min_w_0().truncate().text_color(t.texto).child(valor))
        };
        let agentes: Vec<_> = a.agentes.iter().filter(|g| g.id != PRINCIPAL).collect();
        let de_agentes: u64 = agentes.iter().map(|g| g.tokens).sum();
        // Al que menos contexto le queda, primero.
        let mut llenos: Vec<_> = agentes
            .iter()
            .filter_map(|g| Some((*g, pr::contexto_agente(g)?)))
            .collect();
        llenos.sort_by(|a, b| b.1.total_cmp(&a.1));
        llenos.truncate(4);
        let ocupado = a.ocupado || p.parada;

        panel_lateral("panel-salud", t)
            .child(
                cabecera_panel("Salud", "", t)
                    .child(div().font_weight(peso).text_color(color_nota).child(nota)),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(26.))
                            .line_height(px(30.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.texto)
                            .child(fraccion.map_or("—".into(), porcentaje)),
                    )
                    .child("contexto del principal"),
            )
            .child(barra_contexto(fraccion, auto, t))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        boton_primario("compactar", "Compactar", 28., t)
                            .text_size(px(12.))
                            .when(ocupado, |d| d.opacity(0.5).cursor_default())
                            .when(!ocupado, |d| {
                                d.on_click(cx.listener(|d, _, _, _| d.compactar()))
                            }),
                    )
                    .child(
                        div()
                            .id("configurar-auto")
                            .flex_1()
                            .text_right()
                            .cursor_pointer()
                            .text_color(t.acento)
                            .hover(|s| s.underline())
                            .child(match auto {
                                Some(u) => format!("sola al {}", porcentaje(u)),
                                None => "sola: no".into(),
                            })
                            .tooltip(pista_de("Configurar el autocompactado (Ctrl ,)"))
                            .on_click(cx.listener(|d, _, w, cx| {
                                d.alternar_capa(Capa::Autocompactado, w, cx)
                            })),
                    )
                    .child(
                        interruptor("autocompactar", auto.is_some(), t)
                            .tooltip(pista_de("Vale para todas las sesiones del proyecto"))
                            .on_click(cx.listener(|d, _, _, cx| d.alternar_autocompactar(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .border_t_1()
                    .border_color(t.borde)
                    .pt(px(9.))
                    .child(cifra(pr::costo_sesion(a), "costo"))
                    .child(cifra(pr::tokens(s.contexto_usado + de_agentes), "tokens"))
                    .child(cifra(
                        // Al retomar, el backend no conoce los turnos previos.
                        match s.turnos {
                            0 => "—".into(),
                            n => n.to_string(),
                        },
                        if s.turnos == 1 { "turno" } else { "turnos" },
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .border_t_1()
                    .border_color(t.borde)
                    .pt(px(9.))
                    .child(fila(
                        "Modelo",
                        s.modelo.as_deref().map_or("—".into(), pr::nombre_modelo),
                    ))
                    .child(fila(
                        "Contexto",
                        match s.ventana_contexto {
                            Some(v) => {
                                format!("{} de {}", pr::tokens(s.contexto_usado), pr::tokens(v))
                            }
                            None => pr::tokens(s.contexto_usado),
                        },
                    ))
                    .child(fila("Tokens de subagentes", pr::tokens(de_agentes)))
                    .child(fila(
                        "Claude Code",
                        s.version_cli.clone().unwrap_or_else(|| "—".into()),
                    )),
            )
            .when(!llenos.is_empty(), |d| {
                d.child(
                    div()
                        .border_t_1()
                        .border_color(t.borde)
                        .pt(px(9.))
                        .child("Contexto de los subagentes"),
                )
                .children(llenos.iter().map(|(g, f)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(t.texto)
                        .child(
                            div()
                                .w(px(110.))
                                .flex_none()
                                .truncate()
                                .child(pr::nombre_agente(g)),
                        )
                        .child(
                            div().flex_1().h(px(6.)).rounded(px(3.)).bg(t.borde).child(
                                div()
                                    .h_full()
                                    .rounded(px(3.))
                                    .w(relative(f.clamp(0., 1.) as f32))
                                    .bg(if *f >= AVISO { t.espera } else { t.reposo }),
                            ),
                        )
                        .child(mono(porcentaje(*f)).w(px(44.)).text_right())
                }))
            })
    }
}

/// Caja común de los paneles que se abren junto a la barra lateral.
pub fn panel_lateral(id: &'static str, t: &Tema) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(ANCHO))
        .flex_none()
        .h_full()
        .overflow_y_scroll()
        .bg(t.panel)
        .border_l_1()
        .border_color(t.borde)
        .px(px(16.))
        .pb(px(14.))
        .flex()
        .flex_col()
        .gap(px(9.))
        .text_size(px(12.))
        .text_color(t.texto_2)
}

pub fn cabecera_panel(titulo: &str, nota: &str, t: &Tema) -> Div {
    div()
        .h(px(40.))
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.texto)
                .child(titulo.to_owned()),
        )
        .children((!nota.is_empty()).then(|| div().flex_none().child(nota.to_owned())))
}

/// Anillo del porcentaje de contexto.
fn anillo(f: f32, color: Rgba, fondo: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |caja, _, window, _| {
            let c = caja.center();
            let r = 8.;
            let mut arco = |hasta: f32, color: Rgba| {
                let mut b = PathBuilder::stroke(px(3.));
                let pasos = (hasta * 48.).ceil().max(1.) as usize;
                for i in 0..=pasos {
                    let ang = TAU * hasta * i as f32 / pasos as f32 - TAU / 4.;
                    let p = point(c.x + px(r * ang.cos()), c.y + px(r * ang.sin()));
                    if i == 0 { b.move_to(p) } else { b.line_to(p) }
                }
                if let Ok(p) = b.build() {
                    window.paint_path(p, color);
                }
            };
            arco(1., fondo);
            if f > 0. {
                arco(f.min(1.), color);
            }
        },
    )
    .size(px(20.))
}
