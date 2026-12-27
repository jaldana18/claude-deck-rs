//! Barra de pestañas: ancho fijo, renombrar en el sitio, menú contextual y
//! cambio por orden de uso.

use deck_store::PestanaGuardada;
use gpui::{prelude::*, *};

use crate::app::{Capa, Deck, Menu, Pestana, Renombrando};
use crate::campo::{Campo, EventoCampo};
use crate::componentes::*;
use crate::presentacion::{self as pr, plural};
use crate::tema::{Estado, Tema, radio, texto};

const ANCHO: f32 = 196.;
pub const TITULO_MAX: usize = 80;

impl Deck {
    /// Título deducido del primer mensaje, mientras el usuario no ponga otro.
    pub fn titular(&mut self, id: &str) {
        let Some(p) = self.pestanas.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if p.titulo_manual {
            return;
        }
        let titulo = p
            .sesion
            .as_ref()
            .and_then(|s| pr::titulo_sesion(&s.actividad()));
        let Some(t) = titulo.map(|t| pr::acortar(&t, TITULO_MAX)) else {
            return;
        };
        if p.titulo != t {
            p.titulo = t.clone();
            if let Err(e) = self.gestor.titulo_automatico(id, &t) {
                self.aviso = Some(e.to_string());
            }
        }
    }

    pub fn empezar_a_renombrar(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.pestanas.get(i) else {
            return;
        };
        let (id, titulo) = (p.id.clone(), p.titulo.clone());
        self.menu = None;
        self.barra.scroll_to_item(i);
        let campo = cx.new(|cx| Campo::de_una_linea("Nombre de la sesión", cx));
        campo.update(cx, |c, cx| {
            c.poner(&titulo, cx);
            c.seleccionar_todo(cx);
        });
        let foco = campo.focus_handle(cx);
        let avisos = [
            cx.subscribe_in(&campo, window, |d, _, e, window, cx| {
                if matches!(e, EventoCampo::Enviar) {
                    d.guardar_nombre(cx);
                    d.enfocar(window, cx);
                }
            }),
            // Esc quita `renombrando` antes de mover el foco, así que aquí solo
            // llega quien hizo clic en otra parte.
            cx.on_blur(&foco, window, |d, _, cx| d.guardar_nombre(cx)),
        ];
        self.renombrando = Some(Renombrando::nuevo(id, campo, avisos));
        window.focus(&foco, cx);
        cx.notify();
    }

    fn guardar_nombre(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.renombrando.take() else {
            return;
        };
        let titulo = r.campo.read(cx).texto().trim().to_owned();
        if let Err(e) = self.gestor.renombrar(&r.id, &titulo) {
            self.aviso = Some(e.to_string());
        }
        if let Some(p) = self.pestanas.iter_mut().find(|p| p.id == r.id) {
            p.titulo_manual = !titulo.is_empty();
            if p.titulo_manual {
                p.titulo = titulo;
            }
        }
        // Un nombre vacío devuelve el automático.
        self.titular(&r.id);
        cx.notify();
    }

    pub fn reabrir_pestana(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.cerradas.pop() else { return };
        if !g.cwd.is_dir() {
            self.aviso = Some(format!("Ya no existe la carpeta {}", g.cwd.display()));
            return cx.notify();
        }
        self.abrir_o_preguntar(g, None, window, cx);
    }

    fn por_uso(&self) -> Vec<usize> {
        let pos = |id: &String| self.pestanas.iter().position(|p| p.id == *id);
        let mut r: Vec<usize> = self.recientes.iter().filter_map(pos).collect();
        r.extend(
            (0..self.pestanas.len()).filter(|i| !self.recientes.contains(&self.pestanas[*i].id)),
        );
        r
    }

    /// Ctrl Tab: avanza por orden de uso y espera a que se suelte Ctrl.
    pub fn cambiar_por_uso(&mut self, n: i32, _: &mut Window, cx: &mut Context<Self>) {
        let total = self.pestanas.len() as i32;
        if total < 2 {
            return;
        }
        let desde = self.cambiador.unwrap_or(0) as i32;
        self.cambiador = Some((desde + n).rem_euclid(total) as usize);
        cx.notify();
    }

    pub fn soltar_ctrl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(k) = self.cambiador.take()
            && let Some(i) = self.por_uso().get(k)
        {
            self.elegir_pestana(*i, window, cx);
        }
    }

    pub fn vista_cambiador(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let k = self.cambiador?;
        let orden = self.por_uso();
        // Que la elegida se vea aunque haya muchas.
        let desde = k.saturating_sub(7).min(orden.len().saturating_sub(10));
        Some(
            velo(t).child(
                div()
                    .mt(px(120.))
                    .w(px(460.))
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .rounded(radio::BLOQUE)
                    .border_1()
                    .border_color(t.borde_fuerte)
                    .bg(t.superficie)
                    .shadow_lg()
                    .children(orden.iter().enumerate().skip(desde).take(10).map(|(j, i)| {
                        let i = *i;
                        let p = &self.pestanas[i];
                        let (e, nombre) = p.estado();
                        div()
                            .id(("cambia", j))
                            .h(px(44.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(10.))
                            .rounded(radio::BOTON)
                            .when(j == k, |d| d.bg(t.acento_suave))
                            .child(simbolo(e, 15., t, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(p.titulo.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(texto::META.0))
                                            .text_color(t.texto_2)
                                            .child(carpeta(p)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(texto::META.0))
                                    .text_color(t.estado(e))
                                    .child(nombre),
                            )
                            .on_click(cx.listener(move |d, _, w, cx| d.elegir_pestana(i, w, cx)))
                    })),
            ),
        )
    }

    pub fn barra_pestanas(&self, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("pestanas")
            .track_scroll(&self.barra)
            .overflow_x_scroll()
            .flex()
            .items_end()
            .gap(px(2.))
            .min_w_0()
            .children(
                self.pestanas
                    .iter()
                    .enumerate()
                    .map(|(i, p)| self.pestana(i, p, t, cx)),
            )
    }

    fn pestana(&self, i: usize, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        let activa = i == self.activa && !self.centro;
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
        let campo = self
            .renombrando
            .as_ref()
            .filter(|r| r.id == p.id)
            .map(|r| r.campo.clone());
        let editando = campo.is_some();
        div()
            .id(("pestana", i))
            .group(grupo.clone())
            .h(px(33.))
            .w(px(ANCHO))
            .flex_none()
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
            .when(!activa, |d| d.hover(|s| s.bg(t.hover)))
            .child(if p.dormida && p.con_historia && p.error.is_none() {
                div()
                    .w(px(14.))
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(icono("ui/pausa.svg", 10., t.texto_2))
                    .into_any_element()
            } else {
                simbolo(estado, 14., t, cx).into_any_element()
            })
            .map(|d| match campo {
                Some(c) => d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(4.))
                        .rounded(radio::CONTROL)
                        .border_1()
                        .border_color(t.acento)
                        .bg(t.superficie)
                        .child(c),
                ),
                None => d.child(div().flex_1().min_w_0().truncate().child(p.titulo.clone())),
            })
            .children(nota.filter(|_| !editando).map(|(x, c)| {
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c)
                    .child(x)
            }))
            .when(!editando, |d| {
                d.child(
                    boton_icono(
                        ("cerrar-pestana", i),
                        "ui/cerrar.svg",
                        8.,
                        "Cerrar (Ctrl W)",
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
                .tooltip(pista_de(format!(
                    "{}\n{nombre} · {}",
                    p.titulo,
                    p.cwd.display()
                )))
                .on_click(cx.listener(move |d, e: &ClickEvent, w, cx| {
                    if e.click_count() == 2 {
                        d.empezar_a_renombrar(i, w, cx)
                    } else {
                        d.elegir_pestana(i, w, cx)
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |d, e: &MouseDownEvent, _, cx| {
                        d.menu = Some(Menu::Pestana(i, e.position));
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |d, _, w, cx| d.cerrar_pestana(i, w, cx)),
                )
            })
    }

    pub fn menu_pestana(&self, t: &Tema, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Menu::Pestana(i, en)) = self.menu else {
            return None;
        };
        let p = self.pestanas.get(i)?;
        let hover = t.hover;
        let opcion = |id: &'static str, nombre: &'static str, tecla: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(20.))
                .px(px(10.))
                .rounded(radio::CONTROL)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(nombre)
                .child(
                    mono(tecla)
                        .text_size(px(texto::ATAJO.0))
                        .text_color(t.texto_2),
                )
        };
        let ruta = p.cwd.display().to_string();
        let menu = div()
            .occlude()
            .w(px(250.))
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(radio::TARJETA)
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .shadow_lg()
            .child(
                opcion("m-renombrar", "Renombrar", "F2")
                    .on_click(cx.listener(move |d, _, w, cx| d.empezar_a_renombrar(i, w, cx))),
            )
            .child(
                opcion(
                    "m-modo",
                    if p.tui.is_some() {
                        "Pasar al chat"
                    } else {
                        "Pasar a la terminal"
                    },
                    "",
                )
                .on_click(cx.listener(move |d, _, w, cx| {
                    d.elegir_pestana(i, w, cx);
                    d.cambiar_de_modo(w, cx)
                })),
            )
            .child(opcion("m-ruta", "Copiar la ruta", "").on_click(cx.listener(
                move |d, _, _, cx| {
                    d.menu = None;
                    copiar("ruta", ruta.clone(), cx);
                    cx.notify();
                },
            )))
            .child(
                opcion("m-config", "Configuración del proyecto", "Ctrl Mayús G").on_click(
                    cx.listener(move |d, _, w, cx| {
                        d.elegir_pestana(i, w, cx);
                        d.abrir_config(w, cx)
                    }),
                ),
            )
            .child(
                opcion("m-sesiones", "Todas las sesiones", "Ctrl Mayús H").on_click(cx.listener(
                    |d, _, w, cx| {
                        d.menu = None;
                        d.alternar_capa(Capa::Sesiones, w, cx)
                    },
                )),
            )
            .child(div().h(px(1.)).my(px(4.)).bg(t.borde_suave))
            .child(
                opcion("m-cerrar", "Cerrar", "Ctrl W")
                    .on_click(cx.listener(move |d, _, w, cx| d.cerrar_pestana(i, w, cx))),
            )
            .when(self.pestanas.len() > 1, |d| {
                d.child(
                    opcion("m-otras", "Cerrar las demás", "").on_click(cx.listener(
                        move |d, _, w, cx| {
                            for k in (0..d.pestanas.len()).rev().filter(|k| *k != i) {
                                d.cerrar_pestana(k, w, cx);
                            }
                        },
                    )),
                )
            })
            .when(!self.cerradas.is_empty(), |d| {
                d.child(
                    opcion("m-reabrir", "Reabrir la última cerrada", "Ctrl Mayús T").on_click(
                        cx.listener(|d, _, w, cx| {
                            d.menu = None;
                            d.reabrir_pestana(w, cx)
                        }),
                    ),
                )
            });
        Some(
            deferred(anchored().position(en).snap_to_window().child(menu))
                .with_priority(2)
                .into_any_element(),
        )
    }

    /// Va a la pestaña que ya tiene la sesión o abre una que la retoma.
    /// Con `buscar`, la conversación se abre por la última vez que se dijo.
    pub fn abrir_sesion(
        &mut self,
        k: usize,
        buscar: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.sesiones.get(k).cloned() else {
            return;
        };
        let abierta = self
            .gestor
            .pestana_de_sesion(&s.session_id)
            .and_then(|id| self.pestanas.iter().position(|p| p.id == id));
        self.capa = None;
        if let Some(i) = abierta {
            self.elegir_pestana(i, window, cx);
            if let Some(q) = buscar {
                let p = &mut self.pestanas[i];
                if p.sesion.is_none() {
                    p.buscar_al_conectar = Some(q);
                } else {
                    let id = p.id.clone();
                    self.poner_busqueda(&id, &q, cx);
                }
            }
            return;
        }
        if !s.cwd.is_dir() {
            self.aviso = Some(format!(
                "No se puede retomar: ya no existe la carpeta {}",
                s.cwd.display()
            ));
            self.enfocar(window, cx);
            return cx.notify();
        }
        self.abrir_o_preguntar(
            PestanaGuardada {
                titulo_manual: s.origen_titulo == deck_core::OrigenTitulo::Manual,
                titulo: pr::acortar(&s.titulo, TITULO_MAX),
                cwd: s.cwd,
                claude_session_id: Some(s.session_id),
                ..Default::default()
            },
            buscar,
            window,
            cx,
        );
    }
}

pub fn carpeta(p: &Pestana) -> String {
    p.cwd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.cwd.display().to_string())
}
