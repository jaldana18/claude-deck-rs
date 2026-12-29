//! Estructura de la ventana: barra de título, cuerpo, barra lateral y barra de
//! estado.

use deck_store::ModoPestana;
use gpui::{prelude::*, *};

use crate::abrir::Como;
use crate::app::{CHAT_MAX, CHAT_MIN, Capa, Deck, Panel, Pestana, Vista};
use crate::centro::LISTA_AGENTES;
use crate::componentes::*;
use crate::ordenes::Ejecutar;
use crate::rutas::Referencia;
use crate::tema::{Estado, Tema, fuente};
use crate::texto_sel::{self, Textos};

/// Lo que el chat no puede quitarle a la vista de agentes.
const CENTRO_MIN: f32 = 380.;
const BARRA_LATERAL: f32 = 60.;

impl Render for Deck {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Tema>();
        self.nombrar();
        self.registrar_errores();
        let textos = Textos::de(cx);
        match self.actual().filter(|_| !self.centro) {
            Some(p) => {
                textos.cuadro(&p.id);
                if let Some(i) = p.filas_cambiadas.take() {
                    textos.cambiaron(texto_sel::CHAT, i);
                }
            }
            None => textos.cuadro(""),
        }
        self.copiar_pendiente(cx);
        if self.desplazos.avanzar() {
            window.request_animation_frame();
        }
        let avance = self.avance_transicion(window, cx);
        let titulo = self.barra_titulo(avance, &t, window, cx);
        let cuerpo = match self.actual() {
            _ if self.centro => self.vista_centro(&t, cx).into_any_element(),
            Some(p) => self.cuerpo(p, &t, window, cx).into_any_element(),
            None => self.sin_pestanas(&t, cx).into_any_element(),
        };

        self.escuchar_seleccion(div(), cx)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            // Con una pestaña a la vista el foco es siempre del campo de texto: si la raíz lo
            // aceptara, cualquier clic se lo quitaría.
            .when(
                (self.pestanas.is_empty()
                    || self.centro
                    || self
                        .actual()
                        .is_some_and(|p| p.dormida && p.modo_pestana != ModoPestana::Agentes))
                    && !self.capa_con_foco_propio(),
                |d| d.track_focus(&self.foco),
            )
            .bg(t.fondo)
            .text_color(t.texto)
            .font_family(fuente::INTERFAZ)
            .text_size(px(13.))
            .line_height(px(18.))
            .on_action(cx.listener(|d, e: &Ejecutar, w, cx| d.ejecutar(e.0, w, cx)))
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
            .children(self.franja_actualizacion(&t, cx))
            .children(self.franja_cierre(&t, cx))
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
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .opacity(0.3 + 0.7 * avance)
                    .child(cuerpo),
            )
            .child(self.barra_estado(&t, cx))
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
            .children(
                self.vista_avisos(&t, cx)
                    .map(|a| deferred(a).with_priority(2)),
            )
            .children(self.menu_pestana(&t, cx))
            .children(self.menu_umbral(&t, cx))
            .children(self.menu_ruta(&t, cx))
            .children(self.menu_texto(&t, cx))
            .children(self.menu_mas_pestanas(self.sitio_pestanas(window).0, &t, cx))
            .children(
                self.vista_capa(&t, cx)
                    .map(|c| deferred(c).with_priority(3)),
            )
    }
}

impl Deck {
    fn franja_cierre(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let i = self.informe.as_ref()?;
        let (detalle, texto) = (i.detalle.clone(), i.texto.clone());
        Some(
            franja_aviso(t, i.aviso)
                .child(
                    boton_secundario("ver-cierre", "Ver detalles", 26., t).on_click(cx.listener(
                        move |d, _, _, cx| {
                            let r = Referencia {
                                ruta: detalle.clone(),
                                linea: None,
                                columna: None,
                            };
                            d.abrir_ruta(r, Como::VsCode, cx)
                        },
                    )),
                )
                .child(
                    boton_secundario("copiar-cierre", "Copiar informe", 26., t)
                        .on_click(move |_, _, cx| copiar("copiar-cierre", texto.clone(), cx)),
                )
                .child(
                    boton_icono("cerrar-cierre", "ui/cerrar.svg", 10., "Cerrar aviso", t).on_click(
                        cx.listener(|d, _, _, cx| {
                            d.informe = None;
                            cx.notify();
                        }),
                    ),
                ),
        )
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

/// Lo que ocupan en la barra de título el logo, el botón de pestaña nueva y la
/// franja para arrastrar, a la izquierda, y los botones de la derecha.
const FIJO_IZQUIERDA: f32 = 46. + 38. + 40.;
const FIJO_DERECHA: f32 = 538.;
/// Lo que se gana dejando el buscador en su icono.
const BUSCADOR: f32 = 148.;

impl Deck {
    /// Ancho para las pestañas, y si para dárselo se encoge el buscador.
    fn sitio_pestanas(&self, window: &Window) -> (f32, bool) {
        let total = f32::from(window.viewport_size().width);
        let ancho = total - FIJO_IZQUIERDA - FIJO_DERECHA;
        let compacta = ancho / (self.pestanas.len().max(1) as f32) < 150.;
        (ancho + if compacta { BUSCADOR } else { 0. }, compacta)
    }

    fn barra_titulo(&self, avance: f32, t: &Tema, window: &Window, cx: &mut Context<Self>) -> Div {
        let maximizada = window.is_maximized();
        let (ancho, compacta) = self.sitio_pestanas(window);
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
            .relative()
            .h(px(40.))
            .flex_none()
            .flex()
            .bg(t.barra)
            // No es un borde: se pintaría encima de la pestaña activa.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.))
                    .bg(t.borde),
            )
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
            .child(self.barra_pestanas(ancho, avance, t, cx))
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
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .pr(px(10.))
                    .child(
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
                    )
                    .child(
                        boton_icono(
                            "sesiones",
                            "ui/sesiones.svg",
                            15.,
                            "Todas las sesiones (Ctrl Mayús H)",
                            t,
                        )
                        .size(px(28.))
                        .border_1()
                        .border_color(t.borde)
                        .bg(t.fondo)
                        .on_click(
                            cx.listener(|d, _, w, cx| d.alternar_capa(Capa::Sesiones, w, cx)),
                        ),
                    )
                    .child(
                        div()
                            .id("paleta")
                            .h(px(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(t.borde)
                            .bg(t.fondo)
                            .cursor_pointer()
                            .hover(|s| s.bg(t.hover))
                            .text_color(t.texto_2)
                            .map(|d| {
                                if compacta {
                                    d.w(px(28.))
                                        .px_0()
                                        .justify_center()
                                        .child(icono("ui/buscar.svg", 14., t.texto_2))
                                        .tooltip(pista_de("Buscar o ejecutar (Ctrl K)"))
                                } else {
                                    d.child("Buscar o ejecutar")
                                        .child(mono("Ctrl K").text_size(px(11.)))
                                }
                            })
                            .on_click(
                                cx.listener(|d, _, w, cx| d.alternar_capa(Capa::Paleta, w, cx)),
                            ),
                    )
                    .child(self.boton_centro(t, cx)),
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

    fn boton_centro(&self, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        let n = self.pendientes();
        let hover = t.hover;
        div()
            .id("centro-de-mando")
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(if self.centro { t.acento } else { t.borde })
            .bg(if self.centro { t.acento_suave } else { t.fondo })
            .when(self.centro, |d| d.text_color(t.acento))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .font_weight(FontWeight::MEDIUM)
            .child("Centro de mando")
            .when(n > 0, |d| {
                d.child(
                    div()
                        .h(px(18.))
                        .px(px(6.))
                        .rounded(px(5.))
                        .bg(t.espera)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.sobre_color)
                        .child(n.to_string()),
                )
            })
            .tooltip(pista_de("Todas las sesiones de un vistazo (Ctrl 0)"))
            .on_click(cx.listener(|d, _, w, cx| d.alternar_centro(w, cx)))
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
        if p.solo_chat {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(self.chat(p, a, ancho, t, window, cx));
        }
        let lateral = match self.panel {
            Some(Panel::Salud) => a.map(|a| self.panel_salud(p, a, t, cx)),
            Some(Panel::Ramas) => Some(self.panel_ramas(p, t)),
            Some(Panel::Sprint) => Some(self.panel_sprint(p, t, cx)),
            _ => None,
        };
        let panel = if lateral.is_some() {
            crate::salud::ANCHO
        } else {
            0.
        };
        let consola = (self.panel == Some(Panel::Terminal))
            .then(|| self.panel_terminal(p, t, cx))
            .flatten();
        if p.dormida && p.modo_pestana != ModoPestana::Agentes {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(self.pestana_dormida(p, t, cx))
                .children(lateral)
                .child(self.barra_lateral(a, t, cx));
        }
        if let Some(tui) = &p.tui {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(self.cuerpo_tui(p, tui, t, cx))
                        .children(consola),
                )
                .children(lateral)
                .child(self.barra_lateral(a, t, cx));
        }
        let amplio = p.vista == Vista::Amplio;
        let chat = if amplio {
            ancho - BARRA_LATERAL - panel - LISTA_AGENTES
        } else {
            self.ancho_chat
        };
        let chat = chat
            .min(ancho - BARRA_LATERAL - panel - if amplio { LISTA_AGENTES } else { CENTRO_MIN })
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
                    if p.dormida {
                        "Leyendo la conversación…"
                    } else {
                        "Retomando la sesión…"
                    }
                }),
            Some(a) => match p.vista {
                Vista::Amplio => self.lista_agentes(p, a, t, cx),
                Vista::Flujo => self.vista_flujo(p, a, t, cx),
                Vista::Global => {
                    self.vista_global(p, a, ancho - BARRA_LATERAL - panel - chat - 10., t, cx)
                }
                Vista::Detalle => self.vista_detalle(p, a, t, cx),
            },
        };

        let arriba =
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(self.chat(p, a, chat, t, window, cx))
                .when(!amplio, |d| {
                    d.child(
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
                            .child(div().w(px(3.)).h(px(36.)).rounded(px(2.)).bg(
                                if self.arrastrando {
                                    t.acento
                                } else {
                                    t.borde_fuerte
                                },
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|d, _, _, cx| {
                                    d.arrastrando = true;
                                    cx.notify();
                                }),
                            ),
                    )
                })
                .child(centro.relative().h_full().overflow_hidden());

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(arriba)
                    .children(consola),
            )
            .children(lateral)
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

    fn barra_estado(&self, t: &Tema, cx: &mut Context<Self>) -> Div {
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
                    _ if p.dormida && p.con_historia => "En pausa",
                    _ if p.dormida => "Se inicia al escribir",
                    (_, true) => "Sesión detenida",
                    (None, _) if p.tui.is_none() => "Retomando la sesión…",
                    _ => "Se retoma al reiniciar",
                })
            }))
            .child(div().flex_1())
            .child(atajo("Atajos", "Ctrl /"))
            .child(atajo("Cambiar vista", "Ctrl E"))
            .child(atajo("Siguiente permiso", "Ctrl J"))
            .child(atajo("Terminal", "Ctrl Ñ"))
            .child(self.ficha_version(t, cx))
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
