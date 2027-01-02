//! Columna del chat: conversación, permisos pendientes y campo de texto.

use claude_protocol::ModoPermisos;
use deck_core::{Actividad, Adjunto, Decision, Permiso, RespuestaPregunta};
use gpui::{prelude::*, *};
use serde_json::Value;

use crate::app::{Deck, Menu, Pestana, Vista};
use crate::barra::{Desplazable as _, con_barra};
use crate::campo::Campo;
use crate::componentes::*;
use crate::presentacion::{self as pr, Tipo};
use crate::tema::{Estado, Tema, codigo};
use crate::texto_sel;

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
        let vacio = p.filas.is_empty() && a.is_some_and(|a| !a.ocupado);
        let alejado = !vacio && !p.lista.is_following_tail();
        let solo = p.solo_chat;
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
                    .pl(px(24.))
                    .pr(px(14.))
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
                            .child(p.tema.clone().unwrap_or_else(|| p.titulo.clone())),
                    )
                    .children(a.and_then(|a| self.resumen_sesion(p, a, t)))
                    .child(
                        boton_icono(
                            "buscar-chat",
                            "ui/buscar.svg",
                            14.,
                            "Buscar en la conversación (Ctrl F)",
                            t,
                        )
                        .on_click(cx.listener(|d, _, w, cx| d.abrir_busqueda(w, cx))),
                    )
                    .when(!solo, |d| {
                        d.child(
                            boton_icono(
                                "chat-amplio",
                                "ui/ampliar.svg",
                                14.,
                                if p.vista == Vista::Amplio {
                                    "Volver a la vista de agentes (Alt 4)"
                                } else {
                                    "Chat amplio, con los agentes en una lista (Alt 4)"
                                },
                                t,
                            )
                            .when(p.vista == Vista::Amplio, |d| d.bg(t.acento_suave))
                            .on_click(cx.listener(|d, _, _, cx| d.alternar_amplio(cx))),
                        )
                    })
                    .child(if solo {
                        boton_secundario("solo-chat", "Ver agentes", 28., t)
                            .text_size(px(12.))
                            .tooltip(pista_de(
                                "Vuelve a la vista con agentes y paneles (Ctrl Mayús M)",
                            ))
                            .on_click(cx.listener(|d, _, _, cx| d.alternar_solo_chat(cx)))
                    } else {
                        boton_icono(
                            "solo-chat",
                            "ui/solo.svg",
                            14.,
                            "Solo chat: oculta agentes y paneles (Ctrl Mayús M)",
                            t,
                        )
                        .on_click(cx.listener(|d, _, _, cx| d.alternar_solo_chat(cx)))
                    }),
            )
            .children(self.barra_busqueda(p, t, cx).map(centrar))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(if vacio {
                        div()
                            .size_full()
                            .flex()
                            .justify_center()
                            .child(self.chat_vacio(p, t, cx).max_w(px(LECTURA)))
                            .into_any_element()
                    } else {
                        let marcas = p.marcas_del_carril(Hsla::from(t.acento).opacity(0.6));
                        let lista = list(
                            p.lista.clone(),
                            cx.processor(|d: &mut Deck, i: usize, _, cx| {
                                centrar(d.fila_chat(i, cx)).into_any_element()
                            }),
                        )
                        .size_full()
                        .pt(px(16.));
                        let zona = self
                            .zona_texto(div(), texto_sel::CHAT, cx)
                            .size_full()
                            .child(lista);
                        con_barra(("barra-chat", self.activa), p.carril.clone(), zona)
                            .marcas(marcas)
                            .into_any_element()
                    })
                    .when(alejado, |d| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(10.))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .child(
                                    boton_secundario("al-final", "Ir al final", 28., t)
                                        .text_size(px(12.))
                                        .shadow_md()
                                        .child(icono("ui/abajo.svg", 9., t.texto_2))
                                        .tooltip(pista_de("Ctrl Fin"))
                                        .on_click(cx.listener(|d, _, _, cx| d.ir_al_final(cx))),
                                ),
                        )
                    }),
            )
            .child(
                centrar(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .px(px(16.))
                        .pt(px(10.))
                        .pb(px(14.))
                        .children(self.aviso_sesion(p, t, cx))
                        .children(self.franja_pausa(p, t, cx))
                        .children(self.aviso_respaldo(p, t, cx))
                        .children(a.and_then(|a| {
                            let primero = a.permisos.first()?;
                            Some(self.permiso(p, a, primero, a.permisos.len() - 1, t, cx))
                        }))
                        .children(self.menu_sugerencias(p, t, cx))
                        .child(self.compositor(p, a, ancho, t, window, cx)),
                )
                .flex_none(),
            )
    }

    fn aviso_respaldo(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        if !p.respaldo_pendiente() {
            return None;
        }
        let ocupada = p.ocupada();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .pl(px(12.))
                .pr(px(6.))
                .py(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(t.borde)
                .bg(t.panel)
                .text_size(px(12.))
                .child(div().flex_1().min_w_0().child(match &p.respaldo {
                    Some(m) => format!(
                        "{} será el respaldo cuando la sesión se reinicie. La conversación se conserva.",
                        p.nombre_de_modelo(m)
                    ),
                    None => "Se quitará el respaldo cuando la sesión se reinicie. La conversación se conserva."
                        .into(),
                }))
                .child(
                    boton_secundario("reiniciar", "Reiniciar ahora", 26., t)
                        .text_size(px(12.))
                        .when(ocupada, |d| {
                            d.opacity(0.5)
                                .cursor_default()
                                .tooltip(pista_de("Espera a que termine el turno"))
                        })
                        .when(!ocupada, |d| {
                            d.on_click(cx.listener(|d, _, _, cx| d.reiniciar(cx)))
                        }),
                ),
        )
    }

    /// Lo gastado, y si la sesión no usa la configuración del usuario. El
    /// resto va en la pista.
    fn resumen_sesion(&self, p: &Pestana, a: &Actividad, t: &Tema) -> Option<Stateful<Div>> {
        let global = self.gestor.estado().prefs(&p.cwd).usa_config_global;
        let costo = Some(a.salud.costo_usd).filter(|c| *c >= 0.005);
        let mut partes = Vec::new();
        if !global {
            partes.push("sin config. global".to_owned());
        }
        partes.extend(costo.map(pr::costo));
        if partes.is_empty() {
            return None;
        }
        let pista = format!(
            "Costo estimado de la sesión, {}\n{}",
            pr::plural(a.salud.turnos as usize, "turno", "turnos"),
            if global {
                "Usa tu configuración global de ~/.claude"
            } else {
                "Solo usa la configuración del proyecto"
            }
        );
        Some(
            div()
                .id("resumen-sesion")
                .flex_none()
                .text_size(px(12.))
                .text_color(t.texto_2)
                .child(partes.join(" · "))
                .tooltip(pista_de(pista)),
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
        if s.herramienta == pr::PREGUNTA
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
                    .children(l.iter().take(60).map(|l| fila_diff(l, false, t, cx)))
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
        .child(cuerpo.con_barra())
        .children(nota.map(|n| {
            div()
                .text_size(px(12.))
                .text_color(t.texto_2)
                .child(pr::acortar(&n, 300))
        }))
    }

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
        let mut respuestas = Vec::new();
        for (i, q) in preguntas.iter().enumerate() {
            let clave = (request_id.to_owned(), i);
            let elegidas = p.respuestas.get(&clave).cloned().unwrap_or_default();
            let otra = p.otras.get(&clave);
            let varias = q.get("multiSelect").and_then(Value::as_bool) == Some(true);
            let mut todas = elegidas.clone();
            todas.extend(
                otra.map(|c| c.read(cx).texto().trim().to_owned())
                    .filter(|x| !x.is_empty()),
            );
            if !todas.is_empty() {
                respuestas.push(RespuestaPregunta {
                    pregunta: texto(q, "question"),
                    respuestas: todas,
                });
            }
            let para_otra = clave.clone();
            caja = caja
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .font_weight(FontWeight::MEDIUM)
                                .child(texto(q, "question")),
                        )
                        .when(varias, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(t.texto_2)
                                    .child("Puedes elegir varias"),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(
                            q.get("options")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .enumerate()
                                .map(|(j, o)| {
                                    let etiqueta = texto(o, "label");
                                    let clave = clave.clone();
                                    let valor = etiqueta.clone();
                                    let es = elegidas.contains(&etiqueta);
                                    boton_secundario(("opcion", i * 100 + j), etiqueta, 28., t)
                                        .when(es, |d| d.bg(t.acento_suave).border_color(t.acento))
                                        .tooltip(pista_de(texto(o, "description")))
                                        .on_click(cx.listener(move |d, _, _, cx| {
                                            if let Some(p) = d.actual_mut() {
                                                let v =
                                                    p.respuestas.entry(clave.clone()).or_default();
                                                if let Some(k) = v.iter().position(|x| *x == valor)
                                                {
                                                    v.remove(k);
                                                } else {
                                                    if !varias {
                                                        v.clear();
                                                        p.otras.remove(&clave);
                                                    }
                                                    v.push(valor.clone());
                                                }
                                            }
                                            cx.notify();
                                        }))
                                }),
                        )
                        .when(otra.is_none(), |d| {
                            d.child(
                                boton_secundario(("otra", i), "Otra respuesta…", 28., t)
                                    .text_color(t.texto_2)
                                    .on_click(cx.listener(move |d, _, w, cx| {
                                        d.escribir_otra(para_otra.clone(), varias, w, cx)
                                    })),
                            )
                        }),
                )
                .children(otra.map(|c| {
                    div()
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(t.acento)
                        .bg(t.superficie)
                        .child(c.clone())
                }));
        }
        let completas = respuestas.len() == preguntas.len();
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
                .child(
                    boton_primario("responder", "Responder", 28., t)
                        .when(!completas, |d| d.opacity(0.5).cursor_default())
                        .when(completas, |d| {
                            d.on_click(cx.listener(move |d, _, w, cx| {
                                let respuestas = respuestas.clone();
                                d.responder(id.clone(), Decision::Responder { respuestas }, cx);
                                d.enfocar(w, cx);
                            }))
                        }),
                ),
        )
    }

    fn escribir_otra(
        &mut self,
        clave: (String, usize),
        varias: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.actual_mut() else { return };
        if !varias {
            p.respuestas.remove(&clave);
        }
        let c = cx.new(|cx| Campo::de_una_linea("Escribe tu respuesta", cx));
        // El botón de responder depende de si hay texto.
        cx.observe(&c, |_, _, cx| cx.notify()).detach();
        window.focus(&c.focus_handle(cx), cx);
        p.otras.insert(clave, c);
        cx.notify();
    }

    // ------------------------------------------------------------ compositor

    fn compositor(
        &self,
        p: &Pestana,
        a: Option<&Actividad>,
        ancho: f32,
        t: &Tema,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ocupado = a.is_some_and(|a| a.ocupado) && !p.parada;
        let puede = p.puede_enviar(cx);
        let id = p.id.clone();
        let foco = p.campo.focus_handle(cx);
        let modelo = self.modelo_vigente(p, a).unwrap_or_else(|| "Modelo".into());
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
            .drag_over::<ExternalPaths>({
                let acento = t.acento;
                move |s, _, _, _| s.border_color(acento)
            })
            .on_drop(cx.listener({
                let id = p.id.clone();
                move |d, r: &ExternalPaths, _, cx| {
                    let a = r
                        .paths()
                        .iter()
                        .map(|r| Adjunto::Archivo { ruta: r.clone() })
                        .collect();
                    d.adjuntar(&id, a, cx)
                }
            }))
            .when(!p.adjuntos.is_empty(), |d| {
                d.child(div().flex().flex_wrap().gap(px(6.)).children(
                    p.adjuntos.iter().enumerate().map(|(i, a)| {
                        ficha_adjunto(a.nombre(), t).pr(px(3.)).child(
                            boton_icono(("quitar-adjunto", i), "ui/cerrar.svg", 7., "Quitar", t)
                                .size(px(18.))
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    if let Some(p) = d.actual_mut()
                                        && i < p.adjuntos.len()
                                    {
                                        p.adjuntos.remove(i);
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
                ))
            })
            .child(
                div()
                    .flex()
                    .items_start()
                    .min_h(px(48.))
                    .gap(px(10.))
                    .ml(px(-3.))
                    .child(
                        div()
                            .id("destinatario")
                            .tooltip(pista_de(
                                "Los mensajes van siempre al agente principal: Claude Code no \
                                 permite escribir a un subagente. Pídele a él que le traslade algo.",
                            ))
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
                        boton_icono(
                            "adjuntar",
                            "ui/clip.svg",
                            15.,
                            "Adjuntar archivos. También puedes pegarlos o arrastrarlos aquí",
                            t,
                        )
                        .size(px(30.))
                        .on_click(cx.listener(|d, _, _, cx| d.pedir_adjuntos(cx))),
                    )
                    .child(
                        div()
                            .relative()
                            .min_w_0()
                            .child(
                                desplegable("modelo", modelo, false, t).on_click(cx.listener(
                                    |d, _, _, cx| {
                                        d.menu = Some(Menu::Modelo);
                                        cx.notify();
                                    },
                                )),
                            )
                            .when(self.menu == Some(Menu::Modelo), |d| {
                                d.child(self.menu_modelos(self.valor_vigente(p, a), p, t, cx))
                            }),
                    )
                    .child(
                        div()
                            .relative()
                            .min_w_0()
                            .child(
                                desplegable(
                                    "respaldo",
                                    match &p.respaldo {
                                        Some(m) => format!("Resp. {}", p.nombre_de_modelo(m)),
                                        None => "Respaldo".into(),
                                    },
                                    false,
                                    t,
                                )
                                .when(p.respaldo.is_none(), |d| d.text_color(t.texto_2))
                                .tooltip(pista_de(
                                    "Modelo que responde si el principal está saturado",
                                ))
                                .on_click(cx.listener(
                                    |d, _, _, cx| {
                                        d.menu = Some(Menu::Respaldo);
                                        cx.notify();
                                    },
                                )),
                            )
                            .when(self.menu == Some(Menu::Respaldo), |d| {
                                d.child(self.menu_respaldo(p, a, t, cx))
                            }),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_none()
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
                            .when(!ocupado && ancho > 700., |d| {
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

    /// Con el modelo por defecto, el nombre real lo dice la sesión.
    fn modelo_vigente(&self, p: &Pestana, a: Option<&Actividad>) -> Option<String> {
        let de_la_sesion = || {
            let s = &a?.salud;
            let m = s.modelo.as_deref().or(s.modelo_sesion.as_deref())?;
            Some(pr::nombre_modelo(m))
        };
        let del_proyecto = || self.gestor.estado().prefs(&p.cwd).modelo;
        p.modelo
            .as_ref()
            .map(|m| p.nombre_de_modelo(m))
            .or_else(de_la_sesion)
            .or_else(|| Some(p.nombre_de_modelo(&del_proyecto()?)))
    }

    /// El modelo a marcar en las listas. Al retomar, la pestaña no eligió
    /// ninguno y el vigente es el de la sesión.
    pub fn valor_vigente(&self, p: &Pestana, a: Option<&Actividad>) -> String {
        if let Some(m) = &p.modelo {
            return m.clone();
        }
        self.modelo_vigente(p, a)
            .and_then(|v| p.modelos.iter().find(|m| m.nombre == v))
            .map_or_else(|| "default".into(), |m| m.valor.clone())
    }

    fn menu_modelos(
        &self,
        actual: String,
        p: &Pestana,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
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

    /// Los modelos con los que repetir un turno; el actual también vale.
    pub fn menu_reintentar(
        &self,
        n: usize,
        actual: String,
        p: &Pestana,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        marco_menu("menu-reintentar", t)
            .children(p.modelos.iter().enumerate().map(|(i, m)| {
                let valor = m.valor.clone();
                opcion(
                    ("op-reintentar", i),
                    &m.nombre,
                    &m.descripcion,
                    m.valor == actual,
                    t,
                )
                .on_click(cx.listener(move |d, _, _, cx| d.reintentar_con(n, valor.clone(), cx)))
            }))
            .flotar()
    }

    fn menu_respaldo(
        &self,
        p: &Pestana,
        a: Option<&Actividad>,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // El CLI rechaza un respaldo igual al principal.
        let principal = self.modelo_vigente(p, a).unwrap_or_default();
        marco_menu("menu-respaldo", t)
            .child(
                opcion(
                    "sin-respaldo",
                    "Ninguno",
                    "Si el modelo está saturado, el turno falla",
                    p.respaldo.is_none(),
                    t,
                )
                .on_click(cx.listener(|d, _, _, cx| d.elegir_respaldo(None, cx))),
            )
            .children(
                p.modelos
                    .iter()
                    .filter(|m| m.valor != "default" && m.nombre != principal)
                    .enumerate()
                    .map(|(i, m)| {
                        let valor = m.valor.clone();
                        opcion(
                            ("op-respaldo", i),
                            &m.nombre,
                            &m.descripcion,
                            p.respaldo.as_ref() == Some(&m.valor),
                            t,
                        )
                        .on_click(cx.listener(move |d, _, _, cx| {
                            d.elegir_respaldo(Some(valor.clone()), cx)
                        }))
                    }),
            )
            .flotar()
    }

    fn menu_modos(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> impl IntoElement {
        marco_menu("menu-modos", t)
            .children(MODOS.iter().enumerate().map(|(i, (m, nombre, desc))| {
                let m = *m;
                opcion(("op-modo", i), nombre, desc, m == p.modo, t).on_click(cx.listener(
                    move |d, _, _, cx| {
                        let nueva = d.actual().is_some_and(|p| !p.auto_total_confirmado);
                        if m == ModoPermisos::BypassPermissions && nueva {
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
                         La pestaña seguirá así también al reiniciar la aplicación.",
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

/// Ancho cómodo de lectura: solo se nota cuando el chat ocupa la ventana.
const LECTURA: f32 = 800.;

fn centrar(e: impl IntoElement) -> Div {
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(LECTURA)).min_w_0().child(e))
}

pub fn ficha_adjunto(nombre: String, t: &Tema) -> Div {
    div()
        .h(px(24.))
        .max_w(px(260.))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .rounded(px(5.))
        .border_1()
        .border_color(t.borde)
        .bg(t.panel)
        .text_size(px(12.))
        .child(icono("ui/clip.svg", 12., t.texto_2))
        .child(div().min_w_0().truncate().child(nombre))
}

pub fn boton_permiso(
    s: &Permiso,
    decision: Decision,
    t: &Tema,
    cx: &Context<Deck>,
) -> Stateful<Div> {
    let id = |n: &str| SharedString::from(format!("{n}-{}", s.request_id));
    match decision {
        Decision::Permitir if s.preseleccionar_denegar => {
            boton_secundario(id("permitir"), "Permitir", 32., t)
        }
        Decision::Permitir => boton_primario(id("permitir"), "Permitir", 32., t),
        Decision::PermitirSiempre => boton_secundario(id("siempre"), "Permitir siempre", 32., t),
        _ => boton_secundario(id("denegar"), "Denegar", 32., t).text_color(t.error),
    }
    .on_click(al_responder(s, decision, cx))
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
        .child(div().min_w_0().truncate().child(texto))
        .child(icono("ui/abajo.svg", 10., t.texto_2).flex_none())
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
