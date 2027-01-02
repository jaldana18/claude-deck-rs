//! Centro de mando: todas las sesiones por lo que necesitan de ti. También la
//! lista de agentes que acompaña al chat amplio.

use deck_core::{Actividad, Agente, Decision, PRINCIPAL};
use gpui::{prelude::*, *};

use crate::antiguos::antiguos;
use crate::app::{Deck, Pestana, ahora_ms};
use crate::barra::Desplazable as _;
use crate::chat::boton_permiso;
use crate::componentes::*;
use crate::pestanas::carpeta;
use crate::presentacion::{self as pr, plural};
use crate::tema::{Estado, Tema, codigo, espacio, radio, texto};

const LATERAL: f32 = 376.;
pub const LISTA_AGENTES: f32 = 345.;
const AGENTES_POR_TARJETA: usize = 4;

/// Lo que hace falta de una sesión, leído con el candado una sola vez.
struct Resumen {
    i: usize,
    estado: Estado,
    nombre: &'static str,
    costo: f64,
    contexto: Option<f64>,
    modelo: String,
    agentes: usize,
    /// Terminados hace rato, se enseñen o no.
    antiguos: usize,
    desde: Option<u64>,
}

impl Resumen {
    fn de(i: usize, p: &Pestana, horas: u64) -> Resumen {
        let (estado, nombre) = p.estado();
        let mut r = Resumen {
            i,
            estado,
            nombre,
            costo: 0.,
            contexto: None,
            modelo: "Claude".into(),
            agentes: 0,
            antiguos: 0,
            desde: None,
        };
        if let Some(s) = &p.sesion {
            let a = s.actividad();
            r.costo = a.salud.costo_usd;
            r.contexto = a.salud.fraccion_contexto();
            if let Some(m) = a.salud.modelo.as_ref().or(a.salud.modelo_sesion.as_ref()) {
                r.modelo = pr::nombre_modelo(m);
            }
            r.agentes = a.agentes.iter().filter(|g| g.id != PRINCIPAL).count();
            r.antiguos = antiguos(&a, ahora_ms(), horas).len();
            if !p.ver_antiguos {
                r.agentes -= r.antiguos;
            }
            r.desde = pr::inicio_turno(&a).filter(|_| a.ocupado);
        }
        r
    }
}

impl Deck {
    /// Sesiones que esperan algo del usuario.
    pub fn pendientes(&self) -> usize {
        self.pestanas
            .iter()
            .filter(|p| matches!(p.estado().0, Estado::EsperaPermiso | Estado::Error))
            .count()
    }

    pub fn alternar_centro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.centro = !self.centro;
        self.enfocar(window, cx);
        cx.notify();
    }

    pub fn vista_centro(&self, t: &Tema, cx: &mut Context<Self>) -> Div {
        let mut r: Vec<Resumen> = self
            .pestanas
            .iter()
            .enumerate()
            .map(|(i, p)| Resumen::de(i, p, self.horas_antiguos))
            .collect();
        if self.centro_por_proyecto {
            r.sort_by_key(|r| pr::plano(&carpeta(&self.pestanas[r.i])));
        } else {
            r.sort_by_key(|r| {
                let id = &self.pestanas[r.i].id;
                self.recientes.iter().position(|x| x == id)
            });
        }
        let necesitan = |r: &&Resumen| matches!(r.estado, Estado::EsperaPermiso | Estado::Error);
        let trabajan = |r: &&Resumen| matches!(r.estado, Estado::Ejecutando | Estado::Pensando);
        let atencion: Vec<_> = r.iter().filter(necesitan).collect();
        let trabajando: Vec<_> = r.iter().filter(trabajan).collect();
        let demas: Vec<_> = r.iter().filter(|r| !necesitan(r) && !trabajan(r)).collect();
        let viendo = r
            .iter()
            .any(|r| r.antiguos > 0 && self.pestanas[r.i].ver_antiguos);
        let titulo = match atencion.len() {
            0 if self.pestanas.is_empty() => "No hay sesiones abiertas".to_owned(),
            0 => "Ninguna sesión te necesita".into(),
            1 => "Una sesión te necesita".into(),
            n => format!("{n} sesiones te necesitan"),
        };
        let seccion = |nombre: &'static str, n: usize, color: Rgba| {
            div()
                .flex()
                .gap(espacio::E3)
                .text_size(px(texto::TITULO_3.0))
                .line_height(px(texto::TITULO_3.1))
                .font_weight(FontWeight::SEMIBOLD)
                .child(nombre)
                .child(div().text_color(color).child(n.to_string()))
        };
        let rejilla = |v: Vec<Div>| {
            let impar = v.len() % 2 == 1 && v.len() > 1;
            let mut filas = div().flex().flex_col().gap(espacio::E6);
            let mut v = v.into_iter().peekable();
            while let Some(a) = v.next() {
                let b = v.next();
                let hueco = b.is_none() && impar;
                filas = filas.child(
                    div()
                        .flex()
                        .gap(espacio::E6)
                        .child(a.flex_1().min_w_0())
                        .children(b.map(|b| b.flex_1().min_w_0()))
                        .when(hueco, |d| d.child(div().flex_1())),
                );
            }
            filas
        };
        let orden = if self.centro_por_proyecto {
            "Por proyecto"
        } else {
            "Por uso reciente"
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(
                div()
                    .id("centro")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .px(px(28.))
                    .py(espacio::E7)
                    .flex()
                    .flex_col()
                    .gap(espacio::E5)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(14.))
                            .mb(espacio::E3)
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(texto::TITULO_1.0))
                                    .line_height(px(texto::TITULO_1.1))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(titulo),
                            )
                            .child(
                                boton_secundario("orden-centro", orden, 32., t)
                                    .tooltip(pista_de("Cambia el orden de las tarjetas"))
                                    .on_click(cx.listener(|d, _, _, cx| {
                                        d.centro_por_proyecto = !d.centro_por_proyecto;
                                        d.ajustar(
                                            crate::preferencias::CENTRO_POR_PROYECTO,
                                            d.centro_por_proyecto.into(),
                                        );
                                        cx.notify();
                                    })),
                            )
                            .child(
                                boton_primario("nueva-sesion", "Nueva sesión", 32., t)
                                    .on_click(cx.listener(|d, _, w, cx| d.pedir_carpeta(w, cx))),
                            ),
                    )
                    .when(!atencion.is_empty(), |d| {
                        d.child(seccion("Necesitan atención", atencion.len(), t.espera))
                            .child(rejilla(
                                atencion
                                    .iter()
                                    .map(|r| self.tarjeta_sesion(r, t, cx))
                                    .collect(),
                            ))
                    })
                    .when(!trabajando.is_empty(), |d| {
                        d.child(
                            seccion("Trabajando", trabajando.len(), t.ejecutando).mt(espacio::E3),
                        )
                        .child(rejilla(
                            trabajando
                                .iter()
                                .map(|r| self.tarjeta_sesion(r, t, cx))
                                .collect(),
                        ))
                    })
                    .when(!demas.is_empty(), |d| {
                        d.child(
                            seccion("Terminadas y en reposo", demas.len(), t.terminado)
                                .mt(espacio::E3),
                        )
                        .children(demas.iter().map(|r| self.fila_sesion(r, t, cx)))
                    })
                    .children(self.aviso_antiguos(
                        r.iter().map(|r| r.antiguos).sum(),
                        viendo,
                        t,
                        cx,
                        move |d| {
                            for p in &mut d.pestanas {
                                p.ver_antiguos = !viendo;
                            }
                        },
                    ))
                    .con_barra(),
            )
            .child(self.lateral_centro(&r, t, cx).con_barra())
    }

    fn cabecera_sesion(&self, r: &Resumen, nota: String, t: &Tema, cx: &App) -> Div {
        let p = &self.pestanas[r.i];
        div()
            .flex()
            .items_start()
            .gap(espacio::E4)
            .child(div().pt(px(2.)).child(simbolo(r.estado, 16., t, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(texto::TITULO_2.0))
                            .line_height(px(texto::TITULO_2.1))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.titulo.clone()),
                    )
                    .child(
                        div()
                            .child(crate::pestanas::detalle(p))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(t.texto_2),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.estado(r.estado))
                    .child(nota),
            )
    }

    fn pie_sesion(&self, r: &Resumen, t: &Tema) -> Div {
        let modelo = match r.agentes {
            0 => r.modelo.clone(),
            n => format!("{} y {}", r.modelo, plural(n, "agente", "agentes")),
        };
        div()
            .flex()
            .items_center()
            .gap(espacio::E4)
            .text_size(px(12.))
            .text_color(t.texto_2)
            .child(div().min_w_0().truncate().child(modelo))
            .children(r.contexto.map(|f| {
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(espacio::E3)
                    .child(barra(f as f32, f >= 0.7, 64., t))
                    .child(format!("contexto {}", pr::porcentaje(f)))
            }))
            .child(div().flex_1())
            .child(mono(pr::costo(r.costo)).flex_none())
            .children(
                r.desde
                    .map(|ms| mono(pr::reloj(ahora_ms().saturating_sub(ms))).flex_none()),
            )
    }

    fn tarjeta_sesion(&self, r: &Resumen, t: &Tema, cx: &mut Context<Self>) -> Div {
        let p = &self.pestanas[r.i];
        let i = r.i;
        let abrir = || boton_secundario(("abrir-sesion", i), "Abrir sesión", 32., t);
        let marco = div()
            .flex()
            .flex_col()
            .gap(espacio::E5)
            .p(espacio::E6)
            .rounded(radio::BLOQUE)
            .bg(t.superficie);
        let sesion = p.sesion.clone();
        let a = sesion.as_ref().map(|s| s.actividad());
        let permiso = a.as_ref().and_then(|a| a.permisos.first());
        if let (Some(a), Some(s)) = (&a, permiso) {
            let desde = a.agente(&s.agente).and_then(|g| g.espera.desde_ms);
            let nota = match desde {
                Some(ms) => format!(
                    "Espera permiso hace {}",
                    pr::reloj(ahora_ms().saturating_sub(ms))
                ),
                None => "Espera permiso".into(),
            };
            let pregunta = s.herramienta == pr::PREGUNTA;
            return marco
                .border_2()
                .border_color(t.espera)
                .child(self.cabecera_sesion(r, nota, t, cx))
                .child(div().child(if pregunta {
                    "Claude te pregunta:".to_owned()
                } else {
                    format!("{}:", pr::titulo_permiso(a, s))
                }))
                .child(bloque_corto(pr::objeto_permiso(s), t))
                .child(
                    div()
                        .flex()
                        .gap(espacio::E2)
                        .when(!pregunta, |d| {
                            d.child(boton_permiso(s, Decision::Permitir, t, cx))
                                .when(s.puede_permitir_siempre, |d| {
                                    d.child(boton_permiso(s, Decision::PermitirSiempre, t, cx))
                                })
                                .child(boton_permiso(s, Decision::Denegar { motivo: None }, t, cx))
                        })
                        .child(div().flex_1())
                        .child(
                            if pregunta {
                                boton_primario(("abrir-sesion", i), "Responder", 32., t)
                            } else {
                                abrir()
                            }
                            .on_click(cx.listener(move |d, _, w, cx| d.elegir_pestana(i, w, cx))),
                        ),
                )
                .when(a.permisos.len() > 1, |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(t.espera)
                            .child(format!("y {} más", a.permisos.len() - 1)),
                    )
                })
                .child(self.pie_sesion(r, t));
        }
        if r.estado == Estado::Error {
            let parada = p.parada;
            let causa = p
                .error
                .clone()
                .unwrap_or_else(|| "El último turno terminó con un error".into());
            return marco
                .border_2()
                .border_color(t.error)
                .child(self.cabecera_sesion(r, "Error".into(), t, cx))
                .child(if parada {
                    "El proceso se cerró. La conversación está guardada."
                } else {
                    "La sesión sigue abierta."
                })
                .child(bloque_corto(causa, t))
                .child(
                    div()
                        .flex()
                        .gap(espacio::E2)
                        .when(parada, |d| {
                            d.child(
                                boton_primario(("retomar", i), "Retomar sesión", 32., t).on_click(
                                    cx.listener(move |d, _, _, cx| {
                                        if let Some(id) = d.pestanas.get(i).map(|p| p.id.clone()) {
                                            d.retomar_pestana(&id, cx)
                                        }
                                    }),
                                ),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            abrir().on_click(
                                cx.listener(move |d, _, w, cx| d.elegir_pestana(i, w, cx)),
                            ),
                        ),
                )
                .child(self.pie_sesion(r, t));
        }
        let hover = t.hover;
        let filas: Vec<_> = a
            .as_ref()
            .map(|a| {
                let fuera = self.agentes_fuera(p, a);
                let mut v: Vec<&Agente> = a
                    .agentes
                    .iter()
                    .filter(|g| pr::vivo(g) || (g.id != PRINCIPAL && !fuera.contains(&g.id)))
                    .collect();
                // El principal arriba y, si no caben todos, sobran terminados.
                v.sort_by_key(|g| (g.id != PRINCIPAL, !pr::vivo(g)));
                v.into_iter()
                    .take(AGENTES_POR_TARJETA)
                    .enumerate()
                    .map(|(j, g)| {
                        let (e, _) = pr::estado_agente(a, g, p.detenida);
                        let reloj = if g.id == PRINCIPAL {
                            r.desde.map(|ms| ahora_ms().saturating_sub(ms))
                        } else {
                            Some(g.duracion_ms(ahora_ms()))
                        };
                        div()
                            .id(("agente-centro", i * 100 + j))
                            .h(px(31.))
                            .flex()
                            .items_center()
                            .gap(espacio::E3)
                            .border_t_1()
                            .border_color(t.borde)
                            .child(simbolo(e, 14., t, cx))
                            .child(
                                div()
                                    .w(px(112.))
                                    .flex_none()
                                    .truncate()
                                    .text_size(px(12.))
                                    .child(pr::nombre_agente(g)),
                            )
                            .child(
                                mono(pr::frase_agente(a, g, &p.cwd, p.detenida))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(t.texto_2),
                            )
                            .children(reloj.map(|ms| {
                                mono(pr::reloj(ms))
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(t.texto_2)
                            }))
                    })
                    .collect()
            })
            .unwrap_or_default();
        div().child(
            marco
                .id(("sesion-centro", i))
                .border_1()
                .border_color(t.borde)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(self.cabecera_sesion(r, r.nombre.into(), t, cx))
                .child(div().children(filas))
                .child(self.pie_sesion(r, t))
                .on_click(cx.listener(move |d, _, w, cx| d.elegir_pestana(i, w, cx))),
        )
    }

    fn fila_sesion(&self, r: &Resumen, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = &self.pestanas[r.i];
        let i = r.i;
        let ultima = p
            .sesion
            .as_ref()
            .map(|s| {
                let a = s.actividad();
                pr::respuesta_desde(&a, a.linea.len())
            })
            .and_then(|s| {
                s.lines()
                    .rfind(|l| !l.trim().is_empty())
                    .map(|l| pr::acortar(l, 140))
            })
            .unwrap_or_else(|| r.nombre.into());
        let hover = t.hover;
        div()
            .id(("fila-centro", i))
            .flex_none()
            .flex()
            .items_center()
            .gap(espacio::E5)
            .px(espacio::E6)
            .py(espacio::E4)
            .rounded(radio::BLOQUE)
            .border_1()
            .border_color(t.borde)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(simbolo(r.estado, 15., t, cx))
            .child(
                div()
                    .w(px(220.))
                    .flex_none()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.titulo.clone()),
                    )
                    .child(
                        div()
                            .child(crate::pestanas::detalle(p))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(t.texto_2),
                    ),
            )
            .child(div().flex_1().min_w_0().truncate().child(ultima))
            .child(
                mono(pr::costo(r.costo))
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(t.texto_2),
            )
            .on_click(cx.listener(move |d, _, w, cx| d.elegir_pestana(i, w, cx)))
    }

    fn lateral_centro(&self, r: &[Resumen], t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        let total: f64 = r.iter().map(|r| r.costo).sum();
        let mut costos: Vec<(String, f64)> = Vec::new();
        for r in r {
            let n = carpeta(&self.pestanas[r.i]);
            match costos.iter_mut().find(|(x, _)| *x == n) {
                Some((_, c)) => *c += r.costo,
                None => costos.push((n, r.costo)),
            }
        }
        costos.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mayor = costos.first().map_or(0., |c| c.1).max(0.0001);
        let subtitulo = |s: String| {
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(s)
        };
        div()
            .id("lateral-centro")
            .w(px(LATERAL))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .bg(t.panel)
            .border_l_1()
            .border_color(t.borde)
            .px(px(18.))
            .py(px(14.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .mb(espacio::E5)
                    .child(subtitulo(match r.len() {
                        1 => "Costo de la sesión".into(),
                        n => format!("Costo de las {n} sesiones"),
                    }))
                    .child(mono(pr::costo(total))),
            )
            .children(costos.iter().map(|(n, c)| {
                div()
                    .h(px(26.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(espacio::E4)
                    .text_size(px(12.))
                    .child(div().w(px(104.)).flex_none().truncate().child(n.clone()))
                    .child(barra((c / mayor) as f32, false, 0., t).flex_1())
                    .child(mono(pr::costo(*c)).w(px(52.)).flex_none().text_right())
            }))
            .child(
                subtitulo("Últimos eventos".into())
                    .mt(px(28.))
                    .mb(espacio::E5),
            )
            .when(self.registro.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(t.texto_2)
                        .child("Aquí aparece lo que pase en las sesiones desde ahora."),
                )
            })
            .children(self.registro.iter().take(30).enumerate().map(|(j, s)| {
                let id = s.pestana.clone();
                div()
                    .id(("suceso", j))
                    .flex_none()
                    .flex()
                    .gap(espacio::E4)
                    .py(espacio::E3)
                    .border_t_1()
                    .border_color(t.borde)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .text_size(px(12.))
                    .child(mono(pr::hora(s.ms)).flex_none().text_color(t.texto_2))
                    .child(div().pt(px(2.)).child(icono(
                        s.estado().icono(),
                        13.,
                        t.estado(s.estado()),
                    )))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(s.titulo.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(t.texto_2)
                                    .child(s.texto.clone()),
                            ),
                    )
                    .on_click(cx.listener(move |d, _, w, cx| d.ir_a_pestana(&id, w, cx)))
            }))
    }

    // ------------------------------------------------------------ chat amplio

    /// Agentes en una columna, primero los que piden algo.
    pub fn lista_agentes(
        &self,
        p: &Pestana,
        a: &Actividad,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let estado = |g: &Agente| pr::estado_agente(a, g, p.detenida).0;
        let mut vivos: Vec<&Agente> = a
            .agentes
            .iter()
            .filter(|g| !matches!(estado(g), Estado::Terminado | Estado::EnCola))
            .collect();
        vivos.sort_by_key(|g| estado(g).urgencia());
        let cuenta = |e: Estado| a.agentes.iter().filter(|g| estado(g) == e).count();
        let (hechos, cola) = (cuenta(Estado::Terminado), cuenta(Estado::EnCola));
        let filas: Vec<_> = vivos
            .iter()
            .enumerate()
            .map(|(i, g)| self.fila_agente(i, p, a, g, t, cx))
            .collect();
        div()
            .w(px(LISTA_AGENTES))
            .flex_none()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(t.borde)
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(espacio::E6)
                    .pr(espacio::E5)
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(plural(vivos.len(), "activo", "activos")),
                    )
                    .child(self.selector_vista(p, t, cx)),
            )
            .child(
                div()
                    .id("lista-agentes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(filas)
                    .when(vivos.is_empty(), |d| {
                        d.child(
                            div()
                                .px(espacio::E6)
                                .py(espacio::E3)
                                .text_color(t.texto_2)
                                .child("Aquí aparecen los agentes mientras trabajan."),
                        )
                    })
                    .con_barra(),
            )
            .child(
                div()
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(espacio::E6)
                    .px(espacio::E6)
                    .border_t_1()
                    .border_color(t.borde)
                    .text_size(px(12.))
                    .text_color(t.texto_2)
                    .children(
                        [
                            (Estado::Terminado, hechos, "terminó", "terminaron"),
                            (Estado::EnCola, cola, "en reposo", "en reposo"),
                        ]
                        .into_iter()
                        .filter(|x| x.1 > 0)
                        .map(|(e, n, uno, varios)| {
                            div()
                                .flex()
                                .items_center()
                                .gap(espacio::E2)
                                .child(icono(e.icono(), 13., t.estado(e)))
                                .child(plural(n, uno, varios))
                        }),
                    ),
            )
    }

    fn fila_agente(
        &self,
        i: usize,
        p: &Pestana,
        a: &Actividad,
        g: &Agente,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (e, nombre) = pr::estado_agente(a, g, p.detenida);
        let grupo = SharedString::from(format!("fila-agente-{i}"));
        let id = g.id.clone();
        let hover = t.hover;
        let reloj = if g.id == PRINCIPAL {
            pr::inicio_turno(a).map(|ms| ahora_ms().saturating_sub(ms))
        } else {
            Some(g.duracion_ms(ahora_ms()))
        };
        div()
            .id(("agente-lista", i))
            .group(grupo.clone())
            .h(px(30.))
            .flex()
            .items_center()
            .gap(espacio::E4)
            .px(espacio::E6)
            .cursor_pointer()
            .when(e == Estado::EsperaPermiso, |d| d.bg(t.espera_suave))
            .when(e == Estado::Error, |d| d.bg(t.error_suave))
            .hover(move |s| s.bg(hover))
            .child(simbolo(e, 14., t, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(pr::frase_agente(a, g, &p.cwd, p.detenida)),
            )
            .children(
                self.boton_detener(a, g, t, cx)
                    .map(|b| b.invisible().group_hover(grupo, |s| s.visible())),
            )
            .children(reloj.map(|ms| {
                mono(pr::reloj(ms))
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(t.texto_2)
            }))
            .tooltip(pista_de(format!("{} · {nombre}", pr::nombre_agente(g))))
            .on_click(cx.listener(move |d, _, _, cx| d.abrir_agente(Some(id.clone()), cx)))
    }

    /// `None` si el CLI no puede pararlo: el principal o uno ya terminado.
    pub fn boton_detener(
        &self,
        a: &Actividad,
        g: &Agente,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        a.tarea_de(&g.id)?;
        let id = g.id.clone();
        let hover = t.hover;
        Some(
            div()
                .id(SharedString::from(format!("detener-{}", g.id)))
                .size(px(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(radio::CONTROL)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(div().size(px(9.)).rounded(px(2.)).bg(t.error))
                .tooltip(pista_de("Detener este agente"))
                .on_click(cx.listener(move |d, _, _, cx| {
                    cx.stop_propagation();
                    d.detener_agente(id.clone(), cx)
                })),
        )
    }
}

/// `ancho` 0 deja que lo decida quien la coloca.
fn barra(f: f32, alto: bool, ancho: f32, t: &Tema) -> Div {
    div()
        .h(px(6.))
        .when(ancho > 0., |d| d.w(px(ancho)))
        .rounded(px(3.))
        .bg(t.borde)
        .child(
            div()
                .h_full()
                .rounded(px(3.))
                .w(relative(f.clamp(0., 1.)))
                .bg(if alto { t.espera } else { t.reposo }),
        )
}

fn bloque_corto(s: String, t: &Tema) -> Div {
    mono(pr::acortar(&s, 400))
        .max_h(px(84.))
        .overflow_hidden()
        .rounded(radio::BOTON)
        .bg(t.codigo_fondo)
        .text_color(rgb(codigo::TEXTO))
        .text_size(px(12.))
        .px(px(11.))
        .py(px(9.))
}
