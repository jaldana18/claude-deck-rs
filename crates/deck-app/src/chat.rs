//! Columna del chat: conversación, permisos pendientes y campo de texto.

use claude_protocol::ModoPermisos;
use deck_core::{Actividad, Decision, Permiso};
use gpui::{prelude::*, *};
use serde_json::Value;

use crate::app::{Deck, Menu, Pestana};
use crate::componentes::*;
use crate::presentacion::{self as pr, Tipo};
use crate::tema::{Estado, Tema, codigo};

const MODOS: [(ModoPermisos, &str, &str); 4] = [
    (
        ModoPermisos::Default,
        "Preguntar",
        "Pide permiso antes de editar o ejecutar",
    ),
    (
        ModoPermisos::AcceptEdits,
        "Auto-editar",
        "Edita archivos sin preguntar",
    ),
    (
        ModoPermisos::BypassPermissions,
        "Auto total",
        "Aprueba todo, también los comandos",
    ),
    (
        ModoPermisos::Plan,
        "Plan",
        "Solo investiga y propone un plan",
    ),
];

fn nombre_modo(m: ModoPermisos) -> &'static str {
    MODOS
        .iter()
        .find(|(x, _, _)| *x == m)
        .map_or("Automático", |(_, n, _)| n)
}

impl Deck {
    pub fn chat(
        &self,
        p: &Pestana,
        a: Option<&Actividad>,
        ancho: f32,
        t: &Tema,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let titulo = a
            .and_then(pr::titulo_sesion)
            .unwrap_or_else(|| "Sesión nueva".into());
        let vacio = p.filas.is_empty() && a.is_some_and(|a| !a.ocupado);
        div()
            .w(px(ancho))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(24.))
                    .border_b_1()
                    .border_color(t.borde_suave)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(16.))
                            .line_height(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(titulo),
                    )
                    .children(a.map(|a| a.salud.turnos).filter(|n| *n > 0).map(|n| {
                        mono(pr::plural(n as usize, "turno", "turnos"))
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(t.texto_2)
                    })),
            )
            .child(div().flex_1().min_h_0().child(if vacio {
                self.chat_vacio(p, t, cx).into_any_element()
            } else {
                list(
                    p.lista.clone(),
                    cx.processor(|d: &mut Deck, i: usize, _, cx| d.fila_chat(i, cx)),
                )
                .size_full()
                .pt(px(16.))
                .into_any_element()
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(16.))
                    .pt(px(10.))
                    .pb(px(14.))
                    .children(self.aviso_sesion(p, t, cx))
                    .children(a.and_then(|a| {
                        let primero = a.permisos.first()?;
                        Some(self.permiso(p, a, primero, a.permisos.len() - 1, t, cx))
                    }))
                    .child(self.compositor(p, a, t, window, cx)),
            )
    }

    fn aviso_sesion(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        if p.error.is_none() && !p.parada {
            return None;
        }
        let texto = p
            .error
            .clone()
            .unwrap_or_else(|| "La sesión se cerró".into());
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(t.error)
                .bg(t.error_suave)
                .text_size(px(12.))
                .child(icono(Estado::Error.icono(), 14., t.error))
                .child(div().flex_1().min_w_0().child(texto))
                .child(if p.parada {
                    boton_secundario("retomar", "Retomar", 26., t)
                        .text_size(px(12.))
                        .on_click(cx.listener(|d, _, _, cx| d.retomar(cx)))
                } else {
                    boton_icono("cerrar-error", "ui/cerrar.svg", 9., "Cerrar", t).on_click(
                        cx.listener(|d, _, _, cx| {
                            if let Some(p) = d.actual_mut() {
                                p.error = None;
                            }
                            cx.notify();
                        }),
                    )
                }),
        )
    }

    // ------------------------------------------------------------ permisos

    fn permiso(
        &self,
        p: &Pestana,
        a: &Actividad,
        s: &Permiso,
        mas: usize,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let caja = div()
            .border_2()
            .border_color(t.espera)
            .rounded(px(10.))
            .bg(t.espera_suave)
            .pt(px(8.))
            .pb(px(8.))
            .pr(px(8.))
            .pl(px(11.))
            .flex()
            .flex_col()
            .gap(px(7.));
        let cabecera = |titulo: String| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_h(px(28.))
                .child(icono(Estado::EsperaPermiso.icono(), 16., t.espera))
                .child(
                    div()
                        .ml(px(2.))
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(titulo),
                )
                .when(mas > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.espera)
                            .child(format!("y {mas} más")),
                    )
                })
                .child(div().flex_1())
        };
        if s.herramienta == "AskUserQuestion"
            && let Some(q) = s.entrada.get("questions").and_then(Value::as_array)
        {
            return caja
                .child(cabecera("Claude te pregunta".into()))
                .child(self.preguntas(p, &s.request_id, q, t, cx));
        }

        let permitir = if s.preseleccionar_denegar {
            boton_secundario("permitir", "Permitir", 28., t)
        } else {
            boton_primario("permitir", "Permitir", 28., t)
        };
        let tipo = if s.mcp.is_some() {
            Tipo::Mcp
        } else {
            Tipo::de_nombre(&s.herramienta)
        };
        let (destino, llamada) =
            pr::destino_y_llamada(tipo, &s.herramienta, s.mcp.as_ref(), &s.entrada, &p.cwd);
        let diff = pr::diff_de_entrada(&s.herramienta, &s.entrada);

        let mut cuerpo = div()
            .id(SharedString::from(format!("permiso-{}", s.request_id)))
            .max_h(px(220.))
            .overflow_y_scroll()
            .rounded(px(6.))
            .bg(t.codigo_fondo)
            .text_color(rgb(codigo::TEXTO))
            .font_family(crate::tema::fuente::CODIGO)
            .text_size(px(12.))
            .py(px(6.));
        let linea = || div().px(px(11.));
        cuerpo = match (tipo, &diff) {
            (Tipo::Bash, _) => {
                let c = pr::limpiar(
                    s.entrada
                        .get("command")
                        .and_then(Value::as_str)
                        .unwrap_or(&llamada),
                );
                let n = c.find(char::is_whitespace).unwrap_or(c.len());
                cuerpo.child(linea().child(StyledText::new(c).with_highlights([(
                    0..n,
                    HighlightStyle {
                        color: Some(rgb(codigo::ACENTO).into()),
                        ..Default::default()
                    },
                )])))
            }
            (_, Some(l)) => {
                let (mas, menos) = pr::conteo(l);
                cuerpo
                    .child(
                        linea()
                            .flex()
                            .gap(px(8.))
                            .child(format!("{} {llamada}", s.herramienta))
                            .child(
                                div()
                                    .text_color(rgb(codigo::VERDE))
                                    .child(format!("+{mas}")),
                            )
                            .child(
                                div()
                                    .text_color(rgb(codigo::ROJO))
                                    .child(format!("-{menos}")),
                            ),
                    )
                    .children(l.iter().take(60).map(fila_diff))
                    .when(l.len() > 60, |d| {
                        d.child(linea().child(format!("⋯ {} líneas más", l.len() - 60)))
                    })
            }
            _ => cuerpo
                .child(
                    linea()
                        .text_color(rgb(codigo::ACENTO))
                        .child(if s.mcp.is_some() {
                            format!("{destino} / {llamada}")
                        } else {
                            llamada.clone()
                        }),
                )
                .children(pr::argumentos(&s.entrada).into_iter().map(|(k, v)| {
                    linea()
                        .flex()
                        .gap(px(10.))
                        .child(
                            div()
                                .w(px(90.))
                                .flex_none()
                                .truncate()
                                .text_color(rgb(codigo::TEXTO_2))
                                .child(k),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(pr::acortar(&pr::limpiar(&v), 2000)),
                        )
                })),
        };

        // En las ediciones la descripción repite la ruta que ya se ve.
        let nota = s
            .descripcion
            .clone()
            .or_else(|| s.motivo.clone())
            .filter(|n| n.replace('\\', "/") != llamada);
        caja.child(
            cabecera(pr::titulo_permiso(a, s))
                .child(permitir.on_click(al_responder(s, Decision::Permitir, cx)))
                .when(s.puede_permitir_siempre, |d| {
                    d.child(
                        boton_secundario("siempre", "Permitir siempre", 28., t)
                            .tooltip(pista_de(if pr::edita_archivos(&s.herramienta) {
                                "Pasa la sesión a Auto-editar: no vuelve a preguntar por ediciones"
                            } else {
                                "No vuelve a preguntar por esta herramienta"
                            }))
                            .on_click(al_responder(s, Decision::PermitirSiempre, cx)),
                    )
                })
                .child(
                    boton_secundario("denegar", "Denegar", 28., t)
                        .text_color(t.error)
                        .on_click(al_responder(s, Decision::Denegar { motivo: None }, cx)),
                ),
        )
        .child(cuerpo)
        .children(nota.map(|n| {
            div()
                .text_size(px(12.))
                .text_color(t.texto_2)
                .child(pr::acortar(&n, 300))
        }))
    }

    /// `AskUserQuestion` llega como un permiso y `Decision` no puede llevar
    /// respuestas, así que se contestan en el motivo de la negativa, que el
    /// modelo lee como texto.
    fn preguntas(
        &self,
        p: &Pestana,
        request_id: &str,
        preguntas: &[Value],
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let texto = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let mut caja = div().flex().flex_col().gap(px(8.));
        for (i, q) in preguntas.iter().enumerate() {
            let elegida = p.respuestas.get(&(request_id.to_owned(), i));
            caja = caja
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(texto(q, "question")),
                )
                .child(
                    div().flex().flex_wrap().gap(px(6.)).children(
                        q.get("options")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .enumerate()
                            .map(|(j, o)| {
                                let etiqueta = texto(o, "label");
                                let clave = (request_id.to_owned(), i);
                                let valor = etiqueta.clone();
                                let es = elegida == Some(&etiqueta);
                                boton_secundario(("opcion", i * 100 + j), etiqueta, 28., t)
                                    .when(es, |d| d.bg(t.acento_suave).border_color(t.acento))
                                    .tooltip(pista_de(texto(o, "description")))
                                    .on_click(cx.listener(move |d, _, _, cx| {
                                        if let Some(p) = d.actual_mut() {
                                            p.respuestas.insert(clave.clone(), valor.clone());
                                        }
                                        cx.notify();
                                    }))
                            }),
                    ),
                );
        }
        let respuestas: Option<Vec<String>> = preguntas
            .iter()
            .enumerate()
            .map(|(i, q)| {
                p.respuestas
                    .get(&(request_id.to_owned(), i))
                    .map(|r| format!("- {}: {r}", texto(q, "question")))
            })
            .collect();
        let omitir = request_id.to_owned();
        let id = request_id.to_owned();
        caja.child(
            div()
                .flex()
                .justify_end()
                .gap(px(6.))
                .child(
                    boton_secundario("omitir", "Omitir", 28., t).on_click(cx.listener(
                        move |d, _, _, cx| {
                            let motivo = Some("El usuario prefirió no responder".to_owned());
                            d.responder(omitir.clone(), Decision::Denegar { motivo }, cx)
                        },
                    )),
                )
                .child(match respuestas {
                    Some(r) => boton_primario("responder", "Responder", 28., t).on_click(
                        cx.listener(move |d, _, _, cx| {
                            let motivo = Some(format!(
                                "El usuario respondió a las preguntas:\n{}",
                                r.join("\n")
                            ));
                            d.responder(id.clone(), Decision::Denegar { motivo }, cx)
                        }),
                    ),
                    None => boton_primario("responder", "Responder", 28., t)
                        .opacity(0.5)
                        .cursor_default(),
                }),
        )
    }

    // ------------------------------------------------------------ compositor

    fn compositor(
        &self,
        p: &Pestana,
        a: Option<&Actividad>,
        t: &Tema,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ocupado = a.is_some_and(|a| a.ocupado) && !p.parada;
        let puede = p.puede_escribir() && !p.campo.read(cx).texto().trim().is_empty();
        let id = p.id.clone();
        let foco = p.campo.focus_handle(cx);
        // Con el modelo por defecto, el nombre real lo dice la sesión.
        let modelo = p
            .modelo
            .as_ref()
            .map(|m| {
                p.modelos
                    .iter()
                    .find(|x| x.valor == *m)
                    .map_or_else(|| pr::nombre_modelo(m), |x| x.nombre.clone())
            })
            .or_else(|| a?.salud.modelo.as_deref().map(pr::nombre_modelo))
            .unwrap_or_else(|| "Modelo".into());
        let auto_total = p.modo == ModoPermisos::BypassPermissions;
        let enfocado = foco.is_focused(window) && window.is_window_active();

        div()
            .border_1()
            .border_color(if enfocado { t.acento } else { t.borde_fuerte })
            .when(enfocado, |d| {
                d.shadow(vec![BoxShadow {
                    color: t.acento_suave.into(),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(3.),
                    inset: false,
                }])
            })
            .rounded(px(10.))
            .bg(t.superficie)
            .pt(px(9.))
            .pr(px(9.))
            .pb(px(9.))
            .pl(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&foco, cx))
            .child(
                div()
                    .flex()
                    .items_start()
                    .min_h(px(48.))
                    .gap(px(10.))
                    .ml(px(-3.))
                    .child(
                        div()
                            .h(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px(px(8.))
                            .rounded(px(5.))
                            .bg(t.acento_suave)
                            .text_color(t.acento)
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Para principal"),
                    )
                    .child(div().flex_1().min_w_0().pt(px(2.)).child(p.campo.clone())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .ml(px(-3.))
                    .child(
                        div()
                            .relative()
                            .child(
                                desplegable("modelo", modelo, false, t).on_click(cx.listener(
                                    |d, _, _, cx| {
                                        d.menu = Some(Menu::Modelo);
                                        cx.notify();
                                    },
                                )),
                            )
                            .when(self.menu == Some(Menu::Modelo), |d| {
                                d.child(self.menu_modelos(p, t, cx))
                            }),
                    )
                    .child(
                        div()
                            .relative()
                            .child(
                                desplegable("modo", nombre_modo(p.modo).into(), auto_total, t)
                                    .on_click(cx.listener(|d, _, _, cx| {
                                        d.menu = Some(Menu::Modo);
                                        cx.notify();
                                    })),
                            )
                            .when(self.menu == Some(Menu::Modo), |d| {
                                d.child(self.menu_modos(p, t, cx))
                            })
                            .when(self.menu == Some(Menu::ConfirmarAutoTotal), |d| {
                                d.child(self.confirmar_auto_total(t, cx))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right()
                            .pr(px(6.))
                            .text_size(px(11.))
                            .text_color(t.texto_3)
                            .when(!ocupado, |d| {
                                d.child("Enter envía, Mayús Enter baja de línea")
                            }),
                    )
                    .when(ocupado, |d| {
                        d.child(
                            div()
                                .id("detener")
                                .h(px(30.))
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .px(px(12.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(t.borde_fuerte)
                                .cursor_pointer()
                                .font_weight(FontWeight::SEMIBOLD)
                                .hover(|s| s.bg(t.hover))
                                .child(div().size(px(9.)).rounded(px(2.)).bg(t.error))
                                .child(if p.detenida {
                                    "Deteniendo…"
                                } else {
                                    "Detener"
                                })
                                .on_click(cx.listener(|d, _, _, cx| d.detener(cx))),
                        )
                    })
                    .child(
                        boton_primario("enviar", "Enviar", 30., t)
                            .px(px(14.))
                            .when(!puede, |d| d.opacity(0.5).cursor_default())
                            .on_click(cx.listener(move |d, _, _, cx| d.enviar_mensaje(&id, cx))),
                    ),
            )
    }

    fn menu_modelos(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> impl IntoElement {
        let actual = p.modelo.clone().unwrap_or_else(|| "default".into());
        let vacio = p.modelos.is_empty();
        marco_menu("menu-modelos", t)
            .children(p.modelos.iter().enumerate().map(|(i, m)| {
                let valor = m.valor.clone();
                opcion(
                    ("op-modelo", i),
                    &m.nombre,
                    &m.descripcion,
                    m.valor == actual,
                    t,
                )
                .on_click(cx.listener(move |d, _, _, cx| d.elegir_modelo(valor.clone(), cx)))
            }))
            .when(vacio, |d| {
                d.child(
                    div()
                        .p(px(8.))
                        .text_color(t.texto_2)
                        .child("La lista llega cuando la sesión termina de arrancar."),
                )
            })
            .flotar()
    }

    fn menu_modos(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> impl IntoElement {
        marco_menu("menu-modos", t)
            .children(MODOS.iter().enumerate().map(|(i, (m, nombre, desc))| {
                let m = *m;
                opcion(("op-modo", i), nombre, desc, m == p.modo, t).on_click(cx.listener(
                    move |d, _, _, cx| {
                        if m == ModoPermisos::BypassPermissions {
                            d.menu = Some(Menu::ConfirmarAutoTotal);
                            cx.notify();
                        } else {
                            d.elegir_modo(m, cx)
                        }
                    },
                ))
            }))
            .flotar()
    }

    fn confirmar_auto_total(&self, t: &Tema, cx: &mut Context<Self>) -> impl IntoElement {
        marco_menu("confirmar-auto", t)
            .child(
                div()
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icono(Estado::EsperaPermiso.icono(), 14., t.espera))
                            .child("¿Activar Auto total?"),
                    )
                    .child(div().text_color(t.texto_2).child(
                        "Claude ejecutará comandos y editará archivos sin pedirte permiso. \
                         La pestaña seguirá así al reiniciar.",
                    ))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(6.))
                            .child(boton_secundario("no-auto", "Cancelar", 28., t).on_click(
                                cx.listener(|d, _, _, cx| {
                                    d.menu = None;
                                    cx.notify();
                                }),
                            ))
                            .child(boton_primario("si-auto", "Activar", 28., t).on_click(
                                cx.listener(|d, _, _, cx| {
                                    d.elegir_modo(ModoPermisos::BypassPermissions, cx)
                                }),
                            )),
                    ),
            )
            .flotar()
    }
}

fn al_responder(
    s: &Permiso,
    decision: Decision,
    cx: &Context<Deck>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
    let id = s.request_id.clone();
    let deck = cx.weak_entity();
    move |_, _, cx| {
        deck.update(cx, |d, cx| d.responder(id.clone(), decision.clone(), cx))
            .ok();
    }
}

fn desplegable(id: &'static str, texto: String, aviso: bool, t: &Tema) -> Stateful<Div> {
    let hover = t.hover;
    div()
        .id(id)
        .h(px(30.))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(t.borde)
        .cursor_pointer()
        .whitespace_nowrap()
        .font_weight(FontWeight::MEDIUM)
        .when(aviso, |d| {
            d.bg(t.espera_suave)
                .border_color(t.espera_borde)
                .text_color(t.espera)
        })
        .hover(move |s| s.bg(hover))
        .child(texto)
        .child(icono("ui/abajo.svg", 10., t.texto_2))
}

fn marco_menu(id: &'static str, t: &Tema) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .w(px(320.))
        .max_h(px(380.))
        .overflow_y_scroll()
        .p(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(t.borde_fuerte)
        .bg(t.superficie)
        .shadow_lg()
        .flex()
        .flex_col()
}

fn opcion(
    id: impl Into<ElementId>,
    nombre: &str,
    descripcion: &str,
    elegida: bool,
    t: &Tema,
) -> Stateful<Div> {
    let hover = t.hover;
    div()
        .id(id)
        .px(px(8.))
        .py(px(6.))
        .rounded(px(5.))
        .cursor_pointer()
        .when(elegida, |d| d.bg(t.acento_suave).text_color(t.acento))
        .when(!elegida, |d| d.hover(move |s| s.bg(hover)))
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(nombre.to_owned()),
        )
        .when(!descripcion.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(t.texto_2)
                    .child(descripcion.to_owned()),
            )
        })
}

trait Flotar {
    /// Por encima de todo y justo encima del botón que lo abre.
    fn flotar(self) -> AnyElement;
}

impl Flotar for Stateful<Div> {
    fn flotar(self) -> AnyElement {
        div()
            .absolute()
            .left_0()
            .bottom(px(34.))
            .child(deferred(self).with_priority(1))
            .into_any_element()
    }
}
