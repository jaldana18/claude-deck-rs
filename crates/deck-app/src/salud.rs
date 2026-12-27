//! Barra lateral de 60 px y panel de Salud.

use std::f32::consts::TAU;

use deck_core::{Actividad, PRINCIPAL};
use gpui::{prelude::*, *};

use crate::app::{AUTOCOMPACTAR, Deck, Pestana};
use crate::componentes::*;
use crate::presentacion as pr;
use crate::tema::Tema;

pub const ANCHO: f32 = 304.;
/// A partir de aquí conviene compactar.
const AVISO: f64 = 0.70;

impl Deck {
    pub fn barra_lateral(&self, a: Option<&Actividad>, t: &Tema, cx: &mut Context<Self>) -> Div {
        let fraccion = a.and_then(|a| a.salud.fraccion_contexto());
        let alto = fraccion.is_some_and(|f| f >= AVISO);
        let color = if self.salud {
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
                    .when(self.salud, |d| d.bg(t.acento_suave))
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
                    .on_click(cx.listener(|d, _, _, cx| {
                        d.salud = !d.salud;
                        cx.notify();
                    })),
            )
            .child(proximamente("ramas", "paneles/ramas.svg", "Ramas"))
            .child(proximamente("sprint", "paneles/sprint.svg", "Sprint"))
            .child(proximamente("terminal", "paneles/terminal.svg", "Terminal"))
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
        let mut mayores = agentes.clone();
        mayores.sort_by_key(|g| std::cmp::Reverse(g.tokens));
        mayores.retain(|g| g.tokens > 0);
        mayores.truncate(4);
        let maximo = mayores.first().map_or(1, |g| g.tokens).max(1);
        let ocupado = a.ocupado || p.parada;

        div()
            .id("panel-salud")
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
            .child(
                div()
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.texto)
                            .child("Salud"),
                    )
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
            .child(
                div()
                    .relative()
                    .h(px(10.))
                    .flex_none()
                    .my(px(2.))
                    .rounded(px(3.))
                    .bg(t.borde)
                    .child(
                        div()
                            .h_full()
                            .rounded(px(3.))
                            .w(relative(fraccion.unwrap_or(0.).clamp(0., 1.) as f32))
                            .bg(if alto { t.espera } else { t.reposo }),
                    )
                    .children(auto.map(|u| {
                        div()
                            .absolute()
                            .left(relative(u as f32))
                            .top(px(-3.))
                            .w(px(2.))
                            .h(px(16.))
                            .bg(t.texto)
                    })),
            )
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
                            .flex_1()
                            .text_right()
                            .child(format!("sola al {}", porcentaje(AUTOCOMPACTAR))),
                    )
                    .child(
                        div()
                            .id("autocompactar")
                            .w(px(32.))
                            .h(px(18.))
                            .flex_none()
                            .p(px(2.))
                            .rounded(px(9.))
                            .cursor_pointer()
                            .flex()
                            .when(auto.is_some(), |d| d.justify_end().bg(t.acento))
                            .when(auto.is_none(), |d| d.bg(t.borde_fuerte))
                            .child(div().size(px(14.)).rounded(px(7.)).bg(t.sobre_color))
                            .tooltip(pista_de(
                                "Vale para el proyecto y se aplica al volver a abrir la sesión",
                            ))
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
            .when(!mayores.is_empty(), |d| {
                d.child(
                    div()
                        .border_t_1()
                        .border_color(t.borde)
                        .pt(px(9.))
                        .child("Subagentes que más tokens usan"),
                )
                .children(mayores.iter().map(|g| {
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
                                    .w(relative(g.tokens as f32 / maximo as f32))
                                    .bg(t.reposo),
                            ),
                        )
                        .child(mono(pr::tokens(g.tokens)).w(px(44.)).text_right())
                }))
            })
    }
}

fn porcentaje(f: f64) -> String {
    format!("{:.0} %", f * 100.)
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
