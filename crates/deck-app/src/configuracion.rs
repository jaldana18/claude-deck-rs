//! Lo que Claude Code carga en el proyecto: agentes, comandos, skills, hooks,
//! MCP y CLAUDE.md, con un interruptor reversible por elemento.

use std::path::Path;
use std::rc::Rc;

use deck_config::{Ambito, ConfigProyecto, Elemento, ErrorConfig, Hook};
use gpui::{prelude::*, *};

use crate::app::{Capa, Deck};
use crate::barra::Desplazable as _;
use crate::capas::{marco, titulo_capa};
use crate::componentes::*;
use crate::pestanas::carpeta;
use crate::registro::EnFondo;
use crate::tema::{Tema, espacio, radio, texto};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Seccion {
    #[default]
    Agentes,
    Comandos,
    Skills,
    Hooks,
    Mcp,
    ClaudeMd,
}

const SECCIONES: [(Seccion, &str); 6] = [
    (Seccion::Agentes, "Agentes"),
    (Seccion::Comandos, "Comandos"),
    (Seccion::Skills, "Skills"),
    (Seccion::Hooks, "Hooks"),
    (Seccion::Mcp, "Servidores MCP"),
    (Seccion::ClaudeMd, "CLAUDE.md"),
];

#[derive(Default)]
pub struct Configuracion {
    pub datos: Option<Rc<ConfigProyecto>>,
    pub seccion: Seccion,
    pub error: Option<String>,
    /// Hay un cambio escribiéndose: otro a la vez podría pisar el archivo.
    ocupada: bool,
}

enum Cambio {
    Elemento(Elemento),
    Hook(Hook),
}

impl Deck {
    pub fn leer_config(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.actual().map(|p| p.cwd.clone()) else {
            return;
        };
        if self.config.datos.as_ref().is_some_and(|c| c.cwd != cwd) {
            self.config.datos = None;
        }
        self.config.error = None;
        let tarea = cx
            .background_executor()
            .en_fondo(async move { deck_config::escanear(&cwd) });
        cx.spawn(async move |this, cx| {
            let c = tarea.await;
            this.update(cx, |d, cx| {
                d.config.datos = Some(Rc::new(c));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn alternar_config(&mut self, cambio: Cambio, cx: &mut Context<Self>) {
        let Some(cwd) = self.config.datos.as_ref().map(|c| c.cwd.clone()) else {
            return;
        };
        if std::mem::replace(&mut self.config.ocupada, true) {
            return;
        }
        let tarea = cx.background_executor().en_fondo(async move {
            let r = aplicar(&cambio, &cwd);
            (r, deck_config::escanear(&cwd))
        });
        cx.spawn(async move |this, cx| {
            let (r, c) = tarea.await;
            this.update(cx, |d, cx| {
                d.config.ocupada = false;
                d.config.error = r.err().map(|e| e.to_string());
                d.config.datos = Some(Rc::new(c));
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn panel_config(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.actual()?;
        let c = self.config.datos.clone().filter(|c| c.cwd == p.cwd);
        let seccion = self.config.seccion;
        let cuantos = |s: Seccion| {
            c.as_ref().map_or(0, |c| match s {
                Seccion::Agentes => c.agentes.len(),
                Seccion::Comandos => c.comandos.len(),
                Seccion::Skills => c.skills.len(),
                Seccion::Hooks => c.hooks.len(),
                Seccion::Mcp => c.mcp.len(),
                Seccion::ClaudeMd => c.claude_md.iter().filter(|m| m.existe).count(),
            })
        };
        let hover = t.hover;
        let indice = div()
            .w(px(200.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(espacio::E1)
            .p(espacio::E4)
            .border_r_1()
            .border_color(t.borde_suave)
            .children(SECCIONES.iter().enumerate().map(|(i, (s, nombre))| {
                let (s, activa) = (*s, *s == seccion);
                div()
                    .id(("seccion", i))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(espacio::E4)
                    .rounded(radio::BOTON)
                    .cursor_pointer()
                    .when(activa, |d| {
                        d.bg(t.acento_suave).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!activa, |d| d.hover(move |x| x.bg(hover)))
                    .child(*nombre)
                    .child(
                        div()
                            .text_size(px(texto::META.0))
                            .text_color(t.texto_2)
                            .child(cuantos(s).to_string()),
                    )
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.config.seccion = s;
                        cx.notify();
                    }))
            }));
        let vacia = |texto: &'static str| {
            vec![
                div()
                    .py(espacio::E8)
                    .text_color(t.texto_2)
                    .child(texto)
                    .into_any_element(),
            ]
        };
        let filas: Vec<AnyElement> = match &c {
            None => vacia("Leyendo la configuración…"),
            Some(c) => match seccion {
                Seccion::Agentes => self.filas_elementos(&c.agentes, t, cx),
                Seccion::Comandos => self.filas_elementos(&c.comandos, t, cx),
                Seccion::Skills => self.filas_elementos(&c.skills, t, cx),
                Seccion::Mcp => self.filas_elementos(&c.mcp, t, cx),
                Seccion::Hooks => self.filas_hooks(&c.hooks, t, cx),
                Seccion::ClaudeMd => filas_claude_md(c, t, cx),
            },
        };
        let filas = if filas.is_empty() {
            vacia("No hay nada de este tipo en el proyecto ni en tu usuario.")
        } else {
            filas
        };
        Some(
            marco(900., t)
                .track_focus(&self.foco)
                .mt(px(70.))
                .child(titulo_capa(
                    format!("Configuración de {}", carpeta(p)),
                    t,
                    cx,
                ))
                .children(self.config.error.clone().map(|e| {
                    div()
                        .px(espacio::E7)
                        .py(espacio::E3)
                        .bg(t.error_suave)
                        .text_color(t.error)
                        .child(e)
                }))
                .child(
                    div()
                        .h(px(520.))
                        .flex()
                        .border_t_1()
                        .border_color(t.borde_suave)
                        .child(indice)
                        .child(
                            div()
                                // Cada sección empieza arriba.
                                .id(("config-filas", seccion as usize))
                                .flex_1()
                                .min_w_0()
                                .overflow_y_scroll()
                                .px(espacio::E7)
                                .py(espacio::E3)
                                .children(filas)
                                .con_barra(),
                        ),
                )
                .child(
                    div()
                        .h(px(32.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(espacio::E6)
                        .border_t_1()
                        .border_color(t.borde_suave)
                        .text_size(px(texto::ATAJO.0))
                        .text_color(t.texto_2)
                        .child(
                            "Apagar algo no lo borra. Los cambios valen para las sesiones que se \
                             abran o retomen desde ahora.",
                        ),
                ),
        )
    }

    fn filas_elementos(&self, v: &[Elemento], t: &Tema, cx: &mut Context<Self>) -> Vec<AnyElement> {
        por_ambito(
            v,
            |e| e.ambito,
            t,
            |i, e| {
                let ruta = e.ruta.clone();
                fila(t)
                    .child(textos(&e.nombre, &e.descripcion, e.activo, false, t))
                    .child(
                        boton_icono(
                            ("config-abrir", i),
                            "ui/editar.svg",
                            12.,
                            "Abrir el archivo",
                            t,
                        )
                        .on_click(move |_, _, cx| cx.open_with_system(&ruta)),
                    )
                    .child(if e.solo_lectura {
                        etiqueta("Solo lectura", t).into_any_element()
                    } else {
                        let e = e.clone();
                        self.palanca(i, e.activo, t)
                            .on_click(cx.listener(move |d, _, _, cx| {
                                d.alternar_config(Cambio::Elemento(e.clone()), cx)
                            }))
                            .into_any_element()
                    })
                    .into_any_element()
            },
        )
    }

    fn filas_hooks(&self, v: &[Hook], t: &Tema, cx: &mut Context<Self>) -> Vec<AnyElement> {
        por_ambito(
            v,
            |h| h.ambito,
            t,
            |i, h| {
                let nombre = if h.matcher.is_empty() {
                    h.evento.clone()
                } else {
                    format!("{} · {}", h.evento, h.matcher)
                };
                let que = if h.gestionado {
                    "Lo instala Claude Deck para saber el estado de las terminales"
                } else {
                    &h.comando
                };
                let k = h.clone();
                fila(t)
                    .child(textos(&nombre, que, h.activo, !h.gestionado, t))
                    .child(self.palanca(i, h.activo, t).on_click(cx.listener(
                        move |d, _, _, cx| d.alternar_config(Cambio::Hook(k.clone()), cx),
                    )))
                    .into_any_element()
            },
        )
    }

    fn palanca(&self, i: usize, activo: bool, t: &Tema) -> Stateful<Div> {
        interruptor(("config-palanca", i), activo, t).when(self.config.ocupada, |d| d.opacity(0.5))
    }

    pub fn abrir_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.actual().is_none() {
            return;
        }
        self.alternar_capa(Capa::Config, window, cx);
        if self.capa == Some(Capa::Config) {
            self.leer_config(cx);
        }
    }
}

fn aplicar(c: &Cambio, cwd: &Path) -> Result<(), ErrorConfig> {
    match c {
        Cambio::Elemento(e) => deck_config::alternar(e, cwd, !e.activo),
        Cambio::Hook(h) => deck_config::alternar_hook(h, cwd, !h.activo),
    }
}

/// Primero lo del proyecto, que es lo que se vino a mirar.
fn por_ambito<T>(
    v: &[T],
    ambito: impl Fn(&T) -> Ambito,
    t: &Tema,
    mut pintar: impl FnMut(usize, &T) -> AnyElement,
) -> Vec<AnyElement> {
    let mut r = Vec::new();
    for (a, nombre) in [
        (Ambito::Proyecto, "Del proyecto"),
        (Ambito::Usuario, "De tu usuario, para todos los proyectos"),
    ] {
        let mut primera = true;
        for (i, x) in v.iter().enumerate().filter(|(_, x)| ambito(x) == a) {
            if std::mem::take(&mut primera) {
                r.push(titulo_grupo(nombre, t).into_any_element());
            }
            r.push(pintar(i, x));
        }
    }
    r
}

fn titulo_grupo(nombre: &'static str, t: &Tema) -> Div {
    div()
        .pt(espacio::E5)
        .pb(espacio::E2)
        .text_size(px(texto::META.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.texto_2)
        .child(nombre)
}

fn fila(t: &Tema) -> Div {
    div()
        .min_h(px(48.))
        .flex()
        .items_center()
        .gap(espacio::E4)
        .border_t_1()
        .border_color(t.borde_suave)
}

fn textos(nombre: &str, que: &str, activo: bool, codigo: bool, t: &Tema) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .py(espacio::E2)
        .when(!activo, |d| d.opacity(0.6))
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(nombre.to_owned()),
        )
        .when(!que.is_empty(), |d| {
            let que: String = que.split_whitespace().collect::<Vec<_>>().join(" ");
            d.child(
                if codigo { mono(que) } else { div().child(que) }
                    .truncate()
                    .text_size(px(if codigo { 11. } else { texto::META.0 }))
                    .text_color(t.texto_2),
            )
        })
}

fn etiqueta(texto: &'static str, t: &Tema) -> Div {
    div()
        .flex_none()
        .px(espacio::E2)
        .rounded(radio::CONTROL)
        .border_1()
        .border_color(t.borde)
        .text_size(px(11.))
        .text_color(t.texto_2)
        .child(texto)
}

fn filas_claude_md(c: &ConfigProyecto, t: &Tema, cx: &App) -> Vec<AnyElement> {
    por_ambito(
        &c.claude_md,
        |m| m.ambito,
        t,
        |i, m| {
            let ruta = m.ruta.clone();
            let nota = if m.existe {
                format!("{:.1} KB", m.bytes as f64 / 1024.).replace('.', ",")
            } else {
                "No existe".into()
            };
            div()
                .flex()
                .flex_col()
                .gap(espacio::E3)
                .pb(espacio::E5)
                .child(
                    fila(t)
                        .child(
                            mono(m.ruta.display().to_string())
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(texto::META.0))
                                .text_color(t.texto_2)
                                .child(nota),
                        )
                        .when(m.existe, |d| {
                            d.child(
                                boton_secundario(("md-abrir", i), "Abrir en el editor", 28., t)
                                    .on_click(move |_, _, cx| cx.open_with_system(&ruta)),
                            )
                        }),
                )
                .when(m.existe, |d| {
                    d.child(
                        bloque_texto(("md-previa", i), m.vista_previa.clone(), false, t, cx)
                            .max_h(px(260.))
                            .con_barra(),
                    )
                })
                .into_any_element()
        },
    )
}
