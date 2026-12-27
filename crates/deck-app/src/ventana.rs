//! Estructura de la ventana: barra de título, cuerpo, barra lateral y barra de
//! estado.

use gpui::{prelude::*, *};

use crate::app::{CHAT_MAX, CHAT_MIN, Deck, Pestana, Vista};
use crate::app::{
    CambiarVista, Escapar, NuevaPestana, PestanaAnterior, PestanaSiguiente, SiguientePermiso,
};
use crate::componentes::*;
use crate::presentacion::plural;
use crate::tema::{Estado, Tema, fuente};

/// Lo que el chat no puede quitarle a la vista de agentes.
const CENTRO_MIN: f32 = 380.;
const BARRA_LATERAL: f32 = 60.;

impl Render for Deck {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Tema>();
        let titulo = self.barra_titulo(&t, window, cx);
        let cuerpo = match self.actual() {
            Some(p) => self.cuerpo(p, &t, window, cx).into_any_element(),
            None => self.sin_pestanas(&t, cx).into_any_element(),
        };

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            // Con pestañas el foco es siempre del campo de texto: si la raíz lo
            // aceptara, cualquier clic se lo quitaría.
            .when(self.pestanas.is_empty(), |d| d.track_focus(&self.foco))
            .bg(t.fondo)
            .text_color(t.texto)
            .font_family(fuente::INTERFAZ)
            .text_size(px(13.))
            .line_height(px(18.))
            .on_action(cx.listener(|d, _: &CambiarVista, _, cx| d.siguiente_vista(cx)))
            .on_action(cx.listener(|d, _: &SiguientePermiso, w, cx| d.siguiente_permiso(w, cx)))
            .on_action(cx.listener(|d, _: &NuevaPestana, w, cx| d.pedir_carpeta(w, cx)))
            .on_action(cx.listener(|d, _: &Escapar, _, cx| d.escapar(cx)))
            .on_action(cx.listener(|d, _: &PestanaSiguiente, w, cx| {
                let n = d.pestanas.len().max(1);
                d.elegir_pestana((d.activa + 1) % n, w, cx)
            }))
            .on_action(cx.listener(|d, _: &PestanaAnterior, w, cx| {
                let n = d.pestanas.len().max(1);
                d.elegir_pestana((d.activa + n - 1) % n, w, cx)
            }))
            .when(self.arrastrando, |d| {
                d.cursor_col_resize()
                    .on_mouse_move(cx.listener(|d, e: &MouseMoveEvent, _, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            d.ancho_chat = f32::from(e.position.x).clamp(CHAT_MIN, CHAT_MAX);
                            cx.notify();
                        } else {
                            d.soltar_divisor(cx);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|d, _, _, cx| d.soltar_divisor(cx)),
                    )
            })
            .child(titulo)
            .children(self.aviso.clone().map(|a| {
                franja_aviso(&t, a).child(
                    boton_icono("cerrar-aviso", "ui/cerrar.svg", 10., "Cerrar aviso", &t).on_click(
                        cx.listener(|d, _, _, cx| {
                            d.aviso = None;
                            cx.notify();
                        }),
                    ),
                )
            }))
            .child(cuerpo)
            .child(self.barra_estado(&t))
            // Un clic fuera del menú solo lo cierra; no llega a lo que tapa.
            .when(self.menu.is_some(), |d| {
                d.child(
                    div()
                        .id("fondo-menu")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|d, _, _, cx| {
                                d.menu = None;
                                cx.notify();
                            }),
                        ),
                )
            })
    }
}

pub fn franja_aviso(t: &Tema, texto: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(6.))
        .bg(t.espera_suave)
        .border_b_1()
        .border_color(t.espera_borde)
        .child(icono(Estado::EsperaPermiso.icono(), 14., t.espera))
        .child(div().flex_1().min_w_0().child(texto.into()))
}

impl Deck {
    fn barra_titulo(&self, t: &Tema, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut pestanas = div().flex().items_end().gap(px(2.)).min_w_0();
        for (i, p) in self.pestanas.iter().enumerate() {
            pestanas = pestanas.child(self.pestana(i, p, t, cx));
        }
        let maximizada = window.is_maximized();
        let control = |id: &'static str, ruta: &'static str, area: WindowControlArea| {
            let cerrar = area == WindowControlArea::Close;
            let hover = t.hover;
            div()
                .id(id)
                .w(px(46.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(area)
                .hover(move |s| s.bg(if cerrar { rgb(0xc42b1c) } else { hover }))
                .child(icono(ruta, 10., t.texto))
        };
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .bg(t.barra)
            .border_b_1()
            .border_color(t.borde)
            .child(
                div()
                    .w(px(46.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(icono("ui/logo.svg", 18., t.acento)),
            )
            .child(pestanas)
            .child(
                div().flex().items_center().px(px(4.)).child(
                    boton_icono("nueva", "ui/mas.svg", 12., "Abrir proyecto (Ctrl T)", t)
                        .on_click(cx.listener(|d, _, w, cx| d.pedir_carpeta(w, cx))),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(40.))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                div().flex().items_center().pr(px(10.)).child(
                    boton_icono(
                        "tema",
                        if t.es_oscuro {
                            "paneles/tema_claro.svg"
                        } else {
                            "paneles/tema_oscuro.svg"
                        },
                        15.,
                        if t.es_oscuro {
                            "Cambiar a tema claro"
                        } else {
                            "Cambiar a tema oscuro"
                        },
                        t,
                    )
                    .size(px(28.))
                    .border_1()
                    .border_color(t.borde)
                    .bg(t.fondo)
                    .on_click(cx.listener(|d, _, _, cx| d.alternar_tema(cx))),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .child(control(
                        "minimizar",
                        "ui/minimizar.svg",
                        WindowControlArea::Min,
                    ))
                    .child(control(
                        "maximizar",
                        if maximizada {
                            "ui/restaurar.svg"
                        } else {
                            "ui/maximizar.svg"
                        },
                        WindowControlArea::Max,
                    ))
                    .child(control("cerrar", "ui/cerrar.svg", WindowControlArea::Close)),
            )
    }

    fn pestana(&self, i: usize, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        let activa = i == self.activa;
        let (estado, nombre) = p.estado();
        let permisos = p
            .sesion
            .as_ref()
            .map_or(0, |s| s.actividad().permisos.len());
        // El texto solo aparece cuando la pestaña te necesita.
        let nota = match estado {
            Estado::EsperaPermiso => Some((plural(permisos, "permiso", "permisos"), t.espera)),
            Estado::Error => Some(("Error".to_owned(), t.error)),
            _ => None,
        };
        let grupo = SharedString::from(format!("pestana-{i}"));
        div()
            .id(("pestana", i))
            .group(grupo.clone())
            .h(px(33.))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(12.))
            .pr(px(6.))
            .cursor_pointer()
            .rounded_t(px(7.))
            .border_1()
            .border_b_0()
            .border_color(transparent_black())
            .text_color(if activa { t.texto } else { t.texto_2 })
            // La activa se funde con el lienzo tapando el borde de la barra.
            .when(activa, |d| {
                d.border_color(t.borde)
                    .bg(t.fondo)
                    .mb(px(-1.))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .child(simbolo(estado, 14., t, cx))
            .child(div().min_w_0().truncate().child(p.titulo.clone()))
            .children(nota.map(|(x, c)| {
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c)
                    .child(x)
            }))
            .child(
                boton_icono(
                    ("cerrar-pestana", i),
                    "ui/cerrar.svg",
                    8.,
                    "Cerrar pestaña",
                    t,
                )
                .size(px(18.))
                .when(!activa, |d| {
                    d.invisible().group_hover(grupo, |s| s.visible())
                })
                .on_click(cx.listener(move |d, _, w, cx| {
                    cx.stop_propagation();
                    d.cerrar_pestana(i, w, cx)
                })),
            )
            .tooltip(pista_de(format!("{nombre} · {}", p.cwd.display())))
            .on_click(cx.listener(move |d, _, w, cx| d.elegir_pestana(i, w, cx)))
    }

    fn sin_pestanas(&self, t: &Tema, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(icono("ui/logo.svg", 40., t.acento))
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Abre un proyecto para empezar"),
            )
            .child(
                div()
                    .text_color(t.texto_2)
                    .child("Cada pestaña es una sesión de Claude Code que se retoma al reiniciar."),
            )
            .child(
                boton_primario("abrir-primero", "Elegir carpeta", 32., t)
                    .on_click(cx.listener(|d, _, w, cx| d.pedir_carpeta(w, cx))),
            )
    }

    fn cuerpo(&self, p: &Pestana, t: &Tema, window: &Window, cx: &mut Context<Self>) -> Div {
        // Un solo candado de lectura para todo el cuerpo: pedir otro mientras
        // la sesión espera para escribir bloquearía la ventana.
        let sesion = p.sesion.clone();
        let actividad = sesion.as_ref().map(|s| s.actividad());
        let a = actividad.as_deref();

        let ancho = f32::from(window.viewport_size().width);
        let panel = if self.salud { crate::salud::ANCHO } else { 0. };
        let chat = self
            .ancho_chat
            .min(ancho - BARRA_LATERAL - panel - CENTRO_MIN)
            .max(CHAT_MIN);

        let centro = match a {
            None => div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.texto_2)
                .child(if p.parada {
                    "La sesión no está en marcha"
                } else {
                    "Retomando la sesión…"
                }),
            Some(a) => match p.vista {
                Vista::Flujo => self.vista_flujo(p, a, t, cx),
                Vista::Global => {
                    self.vista_global(p, a, ancho - BARRA_LATERAL - panel - chat - 10., t, cx)
                }
                Vista::Detalle => self.vista_detalle(p, a, t, cx),
            },
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(self.chat(p, a, chat, t, window, cx))
            .child(
                div()
                    .id("divisor")
                    .w(px(9.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_l_1()
                    .border_color(t.borde)
                    .cursor_col_resize()
                    .child(
                        div()
                            .w(px(3.))
                            .h(px(36.))
                            .rounded(px(2.))
                            .bg(if self.arrastrando {
                                t.acento
                            } else {
                                t.borde_fuerte
                            }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|d, _, _, cx| {
                            d.arrastrando = true;
                            cx.notify();
                        }),
                    ),
            )
            .child(centro.relative().h_full().overflow_hidden())
            .when(self.salud, |d| {
                d.children(a.map(|a| self.panel_salud(p, a, t, cx)))
            })
            .child(self.barra_lateral(a, t, cx))
    }

    pub fn selector_vista(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Div {
        let deck = cx.weak_entity();
        segmentos(
            "vista",
            &[
                (Vista::Flujo, "Flujo"),
                (Vista::Global, "Global"),
                (Vista::Detalle, "Detalle"),
            ],
            p.vista,
            t,
            move |v, _, cx| {
                deck.update(cx, |d, cx| d.elegir_vista(v, cx)).ok();
            },
        )
    }

    fn barra_estado(&self, t: &Tema) -> Div {
        let atajo = |texto: &'static str, tecla: &'static str| {
            div()
                .flex()
                .gap(px(4.))
                .child(texto)
                .child(mono(tecla).text_size(px(11.)))
        };
        div()
            .h(px(26.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(18.))
            .px(px(16.))
            .bg(t.barra)
            .border_t_1()
            .border_color(t.borde)
            .text_size(px(12.))
            .text_color(t.texto_2)
            .children(self.actual().map(|p| {
                mono(ruta_con_tilde(&p.cwd))
                    .text_size(px(11.))
                    .min_w_0()
                    .truncate()
            }))
            .children(self.actual().map(|p| {
                div().flex_none().child(match (&p.sesion, p.parada) {
                    (_, true) => "Sesión detenida",
                    (None, _) => "Retomando la sesión…",
                    _ => "Se retoma al reiniciar",
                })
            }))
            .child(div().flex_1())
            .child(atajo("Cambiar vista", "Ctrl E"))
            .child(atajo("Siguiente permiso", "Ctrl J"))
    }
}

fn ruta_con_tilde(ruta: &std::path::Path) -> String {
    let r = ruta.display().to_string();
    std::env::var("USERPROFILE")
        .ok()
        .filter(|h| !h.is_empty())
        .and_then(|h| r.strip_prefix(&h).map(|x| format!("~{x}")))
        .unwrap_or(r)
}
