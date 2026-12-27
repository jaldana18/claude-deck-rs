//! Vista Global: una celda por agente vivo, agrupadas por quien los lanzó.

use deck_core::{Actividad, Agente, PRINCIPAL};
use gpui::{prelude::*, *};

use crate::app::{Deck, Pestana, ahora_ms};
use crate::componentes::*;
use crate::presentacion as pr;
use crate::tema::{Estado, Tema};

const CELDA_MIN: f32 = 225.;
const HUECO: f32 = 6.;

const CIFRAS: [(Estado, &str, &str); 6] = [
    (Estado::EsperaPermiso, "permiso", "permisos"),
    (Estado::Error, "error", "errores"),
    (Estado::Ejecutando, "ejecuta", "ejecutan"),
    (Estado::Pensando, "piensa", "piensan"),
    (Estado::Terminado, "terminó", "terminaron"),
    (Estado::EnCola, "en reposo", "en reposo"),
];

impl Deck {
    pub fn vista_global(
        &self,
        p: &Pestana,
        a: &Actividad,
        ancho: f32,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        // Con `flex_wrap` y crecimiento libre la última fila quedaría más ancha.
        let util = ancho - 36.;
        let columnas = ((util + HUECO) / (CELDA_MIN + HUECO)).floor().max(1.);
        let ancho_celda = ((util + HUECO) / columnas - HUECO).floor().min(420.);
        let estado = |g: &Agente| pr::estado_agente(a, g, p.detenida).0;
        let filtros = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .h(px(28.))
            .overflow_hidden()
            .gap(px(4.))
            .children(
                CIFRAS
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (e, uno, varios))| {
                        let n = a.agentes.iter().filter(|g| estado(g) == *e).count();
                        let activo = p.filtro == Some(*e);
                        if n == 0 && !activo {
                            return None;
                        }
                        let e = *e;
                        Some(
                            div()
                                .id(("filtro", i))
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(8.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(if activo { t.acento } else { t.borde })
                                .when(activo, |d| d.bg(t.acento_suave))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .hover(|s| s.bg(t.hover))
                                .child(simbolo(e, 13., t, cx))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(n.to_string()))
                                .child(div().text_color(t.texto_2).child(if n == 1 {
                                    *uno
                                } else {
                                    *varios
                                }))
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    if let Some(p) = d.actual_mut() {
                                        p.filtro = (p.filtro != Some(e)).then_some(e);
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            );

        let pasa = |g: &&Agente| p.filtro.is_none_or(|f| estado(g) == f);
        let mut cuerpo = div()
            .id("global")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(18.))
            .pb(px(16.))
            .flex()
            .flex_col()
            .gap(px(10.));

        // Un grupo por cada agente que lanzó a otros; el principal encabeza el
        // suyo y siempre está.
        for (i, jefe) in a
            .agentes
            .iter()
            .filter(|g| g.id == PRINCIPAL || a.hijos(&g.id).next().is_some())
            .enumerate()
        {
            let hijos: Vec<&Agente> = a.hijos(&jefe.id).collect();
            let hechos = hijos.iter().filter(|g| !pr::vivo(g)).count();
            let miembros: Vec<&Agente> = (jefe.id == PRINCIPAL)
                .then_some(jefe)
                .into_iter()
                .chain(hijos.iter().copied())
                .filter(pasa)
                .collect();
            if miembros.is_empty() {
                continue;
            }
            // Los que piden algo o trabajan ocupan una celda; el resto, una
            // etiqueta.
            let (celdas, etiquetas): (Vec<&Agente>, Vec<&Agente>) = miembros
                .into_iter()
                .partition(|g| !matches!(estado(g), Estado::Terminado | Estado::EnCola));
            let (titulo, nota) = if jefe.id == PRINCIPAL {
                (
                    "Sesión".to_owned(),
                    pr::titulo_sesion(a).unwrap_or_default(),
                )
            } else {
                (
                    pr::nombre_agente(jefe),
                    jefe.tipo.clone().unwrap_or_default(),
                )
            };
            cuerpo = cuerpo.child(
                div()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .text_size(px(12.))
                            .text_color(t.texto_2)
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(px(320.))
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.texto)
                                    .child(titulo),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(nota))
                            .when(!hijos.is_empty(), |d| {
                                d.child(avance(hechos, hijos.len(), t)).child(
                                    div()
                                        .flex_none()
                                        .child(format!("{hechos} de {}", hijos.len())),
                                )
                            })
                            .when(jefe.id == PRINCIPAL, |d| {
                                d.child(mono(pr::costo_sesion(a)).flex_none())
                            }),
                    )
                    .when(!celdas.is_empty(), |d| {
                        d.child(
                            div().flex().flex_wrap().gap(px(HUECO)).children(
                                celdas
                                    .iter()
                                    .map(|g| self.celda(p, a, g, t, cx).w(px(ancho_celda))),
                            ),
                        )
                    })
                    .when(!etiquetas.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_x(px(18.))
                                .gap_y(px(4.))
                                .pt(px(2.))
                                .children(etiquetas.iter().enumerate().map(|(j, g)| {
                                    let (e, nombre) = pr::estado_agente(a, g, p.detenida);
                                    let id = g.id.clone();
                                    div()
                                        .id(("etiqueta", i * 10_000 + j))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .max_w(px(280.))
                                        .cursor_pointer()
                                        .text_size(px(12.))
                                        .text_color(t.texto_2)
                                        .hover(|s| s.text_color(t.acento))
                                        .child(simbolo(e, 12., t, cx))
                                        .child(
                                            div().min_w_0().truncate().child(pr::nombre_agente(g)),
                                        )
                                        .tooltip(pista_de(nombre))
                                        .on_click(cx.listener(move |d, _, _, cx| {
                                            d.abrir_agente(Some(id.clone()), cx)
                                        }))
                                })),
                        )
                    }),
            );
        }

        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(18.))
                    .child(self.selector_vista(p, t, cx))
                    .child(div().flex_1().min_w_0().child(filtros)),
            )
            .child(cuerpo)
    }

    fn celda(
        &self,
        p: &Pestana,
        a: &Actividad,
        g: &Agente,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (e, nombre) = pr::estado_agente(a, g, p.detenida);
        let id = g.id.clone();
        // El principal existe desde siempre: su reloj sería el de la sesión.
        let reloj = (g.id != PRINCIPAL).then(|| pr::reloj(g.duracion_ms(ahora_ms())));
        let hover = t.hover;
        div()
            .id(SharedString::from(format!("celda-{}", g.id)))
            .h(px(46.))
            .flex_none()
            .flex()
            .gap(px(8.))
            .px(px(9.))
            .py(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(t.borde_celda(e))
            .bg(t.fondo_celda(e))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(div().pt(px(2.)).child(simbolo(e, 14., t, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(pr::frase_agente(a, g, &p.cwd, p.detenida)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(t.texto_2)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("{nombre} · {}", pr::nombre_agente(g))),
                            )
                            .children(reloj.map(mono)),
                    ),
            )
            .on_click(cx.listener(move |d, _, _, cx| d.abrir_agente(Some(id.clone()), cx)))
    }
}

fn avance(hechos: usize, total: usize, t: &Tema) -> Div {
    // Con muchos agentes los segmentos serían invisibles: pasan a ser
    // proporcionales.
    let n = total.min(14);
    let llenos = hechos * n / total.max(1);
    div()
        .w(px(64.))
        .flex_none()
        .flex()
        .gap(px(2.))
        .children((0..n).map(|i| {
            div().flex_1().h(px(6.)).rounded(px(1.)).bg(if i < llenos {
                t.terminado
            } else {
                t.borde
            })
        }))
}
