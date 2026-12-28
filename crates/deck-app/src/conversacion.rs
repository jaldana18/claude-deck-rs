//! Filas del chat: mensajes, razonamiento, herramientas y agentes lanzados.

use std::path::Path;
use std::rc::Rc;

use deck_core::{Actividad, Agente, Entrada, EstadoAgente, PRINCIPAL, Tarjeta};
use gpui::{prelude::*, *};

use crate::app::{Deck, Menu, Pestana, ahora_ms};
use crate::chat::ficha_adjunto;
use crate::componentes::*;
use crate::markdown;
use crate::pestanas::carpeta;
use crate::presentacion::{self as pr, Fila, Tipo};
use crate::rutas::Buscador;
use crate::tema::{Estado, Tema, espacio, fuente, radio, texto};
use crate::texto_sel::{self, pieza};

const SANGRIA: f32 = 32.;
const LLAMADAS_VISIBLES: usize = 3;
const AGENTES_VISIBLES: usize = 6;

const SUGERENCIAS: [(&str, &str); 3] = [
    (
        "Conocer el proyecto",
        "Explícame cómo está organizado este proyecto y por dónde empezar.",
    ),
    (
        "Revisar cambios",
        "Revisa los cambios sin confirmar y dime si ves algún problema.",
    ),
    (
        "Buscar errores",
        "Busca errores probables en el código y propón cómo arreglarlos.",
    ),
];

impl Deck {
    /// Se llama durante el maquetado, ya sin el candado que tomó `render`.
    pub fn fila_chat(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        texto_sel::empezar(texto_sel::CHAT + i, cx);
        let fila = self.construir_fila(i, cx);
        texto_sel::acabar(cx);
        fila
    }

    fn construir_fila(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = *cx.global::<Tema>();
        let deck = cx.weak_entity();
        let Some(p) = self.actual_mut() else {
            return div().into_any_element();
        };
        let Some(sesion) = p.sesion.clone() else {
            return div().into_any_element();
        };
        let a = sesion.actividad();
        // Quien abre la respuesta lleva la cabecera. Solo depende de la fila
        // anterior, así que la altura ya medida no caduca.
        let abre = i == 0 || matches!(p.filas.get(i - 1), Some(Fila::Usuario(_)));
        let Some(fila) = p.filas.get(i).cloned() else {
            return fila_final(p, &a, abre, &deck, &t, cx);
        };
        let texto_de = |i: usize| match a.linea.get(i) {
            Some(Entrada::Usuario { texto, .. }) => {
                pr::comando_escrito(texto).unwrap_or_else(|| texto.clone())
            }
            Some(Entrada::Texto { texto, .. } | Entrada::Pensamiento { texto, .. }) => {
                texto.clone()
            }
            _ => String::new(),
        };
        let hora = hora_de(&fila, &a);
        let resaltada = p
            .busqueda
            .as_ref()
            .is_some_and(|b| b.filas.get(b.actual) == Some(&i));
        match fila {
            Fila::Usuario(n) => {
                let adjuntos = match a.linea.get(n) {
                    Some(Entrada::Usuario { adjuntos, .. }) => adjuntos.clone(),
                    _ => Vec::new(),
                };
                let texto = texto_de(n);
                let grupo = SharedString::from(format!("propio-{n}"));
                let editar = texto.clone();
                let acciones = div()
                    .flex()
                    .gap(espacio::E1)
                    .invisible()
                    .group_hover(grupo.clone(), |s| s.visible())
                    .child(boton_copiar(
                        format!("copiar-propio-{n}"),
                        texto.clone(),
                        false,
                        &t,
                        cx,
                    ))
                    .child(
                        div()
                            .id(("editar", n))
                            .h(px(22.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(7.))
                            .rounded(radio::CONTROL)
                            .border_1()
                            .border_color(t.borde)
                            .bg(t.superficie)
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(t.texto_2)
                            .child(icono("ui/editar.svg", 11., t.texto_2))
                            .child("Editar y reenviar")
                            .tooltip(pista_de(
                                "Lleva el texto al campo; se envía como un mensaje nuevo",
                            ))
                            .on_click(
                                cx.listener(move |d, _, w, cx| d.editar_mensaje(&editar, w, cx)),
                            ),
                    );
                mensaje_propio(
                    pieza(pr::acortar(&pr::limpiar(&texto), 8000)).pintar(&t, cx),
                    &adjuntos,
                    hora,
                    i > 0,
                    resaltada,
                    acciones,
                    &t,
                )
                .group(grupo)
                .into_any_element()
            }
            Fila::Texto(n) => {
                let bloques =
                    p.md.entry(n)
                        .or_insert_with(|| {
                            let mut b = markdown::interpretar(&texto_de(n));
                            let existe = |r: &Path| r.exists();
                            markdown::enlazar(&mut b, &Buscador::nuevo(&p.cwd, &existe));
                            Rc::new(b)
                        })
                        .clone();
                let grupo = SharedString::from(format!("msj-{n}"));
                let clave = format!("copiar-texto-{n}");
                let hecho = se_copio(&clave, cx);
                let contenido = div()
                    .relative()
                    .group(grupo.clone())
                    .when(resaltada, |d| d.rounded(radio::CONTROL).bg(t.acento_suave))
                    .child(markdown::pintar(
                        &format!("md-{n}"),
                        &bloques,
                        &deck,
                        &t,
                        cx,
                    ))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(-14.))
                            .right_0()
                            .when(!hecho, |d| {
                                d.invisible().group_hover(grupo, |s| s.visible())
                            })
                            .child(boton_copiar(clave, texto_de(n), false, &t, cx)),
                    );
                respuesta(abre, hora, contenido, &t).into_any_element()
            }
            Fila::Fin(n) => {
                let cambios = p
                    .cambios
                    .entry(n)
                    .or_insert_with(|| Rc::new(pr::cambios_de_turno(&a, n)))
                    .clone();
                let abierto = p.cambios_abiertos.contains(&n);
                let d: &Deck = self;
                d.fin_de_turno(i, n, &cambios, abierto, &a, abre, &t, cx)
            }
            Fila::Pensamiento(n) => {
                let abierto = p.razonamientos.contains(&n);
                let contenido = div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(espacio::E2)
                    .child(
                        etiqueta(t.pensando_suave, t.pensando)
                            .id(("razonamiento", n))
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.85))
                            .child(icono(Estado::Pensando.icono(), 12., t.pensando))
                            .child("Razonamiento")
                            .child(icono(flecha(abierto), 9., t.pensando))
                            .on_click(cx.listener(move |d, _, _, cx| {
                                if let Some(p) = d.actual_mut() {
                                    if !p.razonamientos.remove(&n) {
                                        p.razonamientos.insert(n);
                                    }
                                    p.lista.remeasure_items(i..i + 1);
                                }
                                cx.notify();
                            })),
                    )
                    .when(abierto, |d| {
                        d.child(
                            div()
                                .w_full()
                                .px(espacio::E5)
                                .py(espacio::E3)
                                .border_l_2()
                                .border_color(t.pensando)
                                .bg(t.pensando_suave)
                                .line_height(px(20.))
                                .child(pieza(pr::limpiar(&texto_de(n))).pintar(&t, cx)),
                        )
                    });
                respuesta(abre, hora, contenido, &t).into_any_element()
            }
            Fila::Compactacion(_) => {
                let linea = || div().flex_1().h(px(1.)).bg(t.borde);
                div()
                    .w_full()
                    .px(espacio::E8)
                    .pb(espacio::E6)
                    .flex()
                    .items_center()
                    .gap(espacio::E4)
                    .text_size(px(texto::META.0))
                    .text_color(t.texto_2)
                    .child(linea())
                    .child("Contexto compactado")
                    .child(linea())
                    .into_any_element()
            }
            Fila::Corte => respuesta(
                abre,
                hora,
                aviso_turno(Estado::EnCola, "Detuviste el turno".into(), &t),
                &t,
            )
            .into_any_element(),
            Fila::Fallo(n) => {
                let texto = match a.linea.get(n) {
                    Some(Entrada::FinTurno { resumen, .. }) => match resumen.subtipo.as_str() {
                        "error_max_turns" => "El turno llegó al máximo de pasos".into(),
                        "success" | "error_during_execution" => {
                            "El turno terminó con un error".into()
                        }
                        s => format!("El turno terminó con un error: {s}"),
                    },
                    _ => return div().into_any_element(),
                };
                respuesta(abre, hora, aviso_turno(Estado::Error, texto, &t), &t).into_any_element()
            }
            Fila::Agentes(ids) => {
                let c = tarjeta_agentes(i, &ids, &a, &t, cx);
                respuesta(abre, hora, c, &t).into_any_element()
            }
            Fila::Herramientas(ids) => {
                let d: &Deck = self;
                let Some(p) = d.actual() else {
                    return div().into_any_element();
                };
                let c = d.tarjeta_herramientas(i, &ids, p, &a, &t, cx);
                respuesta(abre, hora, c, &t).into_any_element()
            }
        }
    }

    /// Sesión sin mensajes: qué es y por dónde empezar.
    pub fn chat_vacio(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Div {
        let hover = t.hover;
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .px(espacio::E8)
            .gap(espacio::E7)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(espacio::E2)
                    .child(sello(40., t).mb(espacio::E3))
                    .child(
                        div()
                            .text_size(px(texto::TITULO_1.0))
                            .line_height(px(texto::TITULO_1.1))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("¿Qué hacemos en {}?", carpeta(p))),
                    )
                    .child(
                        div()
                            .text_size(px(texto::LECTURA.0))
                            .line_height(px(texto::LECTURA.1))
                            .text_color(t.texto_2)
                            .child(
                                "Escribe abajo o empieza por una de estas. \
                                 Puedes cambiarla antes de enviarla.",
                            ),
                    ),
            )
            .child(div().flex().flex_col().gap(espacio::E3).children(
                SUGERENCIAS.iter().enumerate().map(|(i, (titulo, frase))| {
                    div()
                        .id(("sugerencia", i))
                        .flex()
                        .items_center()
                        .gap(espacio::E5)
                        .px(espacio::E5)
                        .py(espacio::E4)
                        .rounded(radio::TARJETA)
                        .border_1()
                        .border_color(t.borde)
                        .bg(t.superficie)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(*titulo))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(texto::META.0))
                                        .text_color(t.texto_2)
                                        .child(*frase),
                                ),
                        )
                        .child(icono("ui/derecha.svg", 10., t.texto_2))
                        .on_click(cx.listener(move |d, _, window, cx| {
                            if let Some(p) = d.actual() {
                                p.campo.update(cx, |c, cx| c.poner(frase, cx));
                            }
                            d.enfocar(window, cx);
                        }))
                }),
            ))
    }
}

/// Texto que se está escribiendo o qué hace el principal ahora.
fn fila_final(
    p: &Pestana,
    a: &Actividad,
    abre: bool,
    deck: &WeakEntity<Deck>,
    t: &Tema,
    cx: &App,
) -> AnyElement {
    if !a.ocupado {
        return div().h(px(1.)).into_any_element();
    }
    let hora = abre.then(|| pr::hora(ahora_ms()));
    if let Some(s) = a.en_curso.get(PRINCIPAL).filter(|s| !s.trim().is_empty()) {
        let md = markdown::pintar("en-curso", &markdown::interpretar(s), deck, t, cx);
        return respuesta(abre, hora, md, t).into_any_element();
    }
    let Some(g) = a.agente(PRINCIPAL) else {
        return div().into_any_element();
    };
    let (e, nombre, frase) = if a.salud.compactando {
        (
            Estado::Ejecutando,
            "Compactando",
            "Resume el contexto".into(),
        )
    } else {
        let (e, nombre) = pr::estado_agente(a, g, false);
        (e, nombre, pr::frase_agente(a, g, &p.cwd, false))
    };
    let desde = pr::inicio_turno(a);
    let contenido = div()
        .flex()
        .items_center()
        .gap(espacio::E4)
        .child(
            etiqueta(fondo_estado(e, t), t.estado(e))
                .flex_none()
                .child(simbolo(e, 14., t, cx))
                .child(nombre),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(texto::META.0))
                .text_color(t.texto_2)
                .child(frase),
        )
        .children(desde.map(|ms| {
            mono(pr::reloj(ahora_ms().saturating_sub(ms)))
                .flex_none()
                .text_size(px(texto::META.0))
                .text_color(t.texto_2)
        }));
    respuesta(abre, hora, contenido, t).into_any_element()
}

fn hora_de(f: &Fila, a: &Actividad) -> Option<String> {
    let ms = match f {
        Fila::Usuario(n)
        | Fila::Texto(n)
        | Fila::Pensamiento(n)
        | Fila::Fin(n)
        | Fila::Fallo(n) => match a.linea.get(*n)? {
            Entrada::Usuario { ms, .. }
            | Entrada::Texto { ms, .. }
            | Entrada::Pensamiento { ms, .. }
            | Entrada::FinTurno { ms, .. } => *ms,
            _ => return None,
        },
        Fila::Agentes(ids) => a.agente(ids.first()?)?.inicio_ms,
        Fila::Herramientas(ids) => a.tarjeta(ids.first()?)?.inicio_ms,
        Fila::Corte | Fila::Compactacion(_) => return None,
    };
    (ms > 0).then(|| pr::hora(ms))
}

// ---------------------------------------------------------------- piezas

fn sello(lado: f32, t: &Tema) -> Div {
    div()
        .size(px(lado))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(if lado > 30. {
            radio::BLOQUE
        } else {
            radio::BOTON
        })
        .bg(t.texto)
        .child(icono("ui/logo.svg", lado * 0.6, t.fondo))
}

fn autor(nombre: &'static str, hora: Option<String>, t: &Tema) -> Div {
    div()
        .flex()
        .items_center()
        .gap(espacio::E3)
        .child(
            div()
                .text_size(px(texto::INTERFAZ.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(nombre),
        )
        .children(hora.map(|h| mono(h).text_size(px(texto::ATAJO.0)).text_color(t.texto_2)))
}

fn mensaje_propio(
    contenido: Div,
    adjuntos: &[String],
    hora: Option<String>,
    separa: bool,
    resaltado: bool,
    acciones: Div,
    t: &Tema,
) -> Div {
    div()
        .w_full()
        .px(espacio::E8)
        .pb(espacio::E7)
        .flex()
        .flex_col()
        .items_end()
        .gap(espacio::E2)
        .when(separa, |d| {
            d.child(
                div()
                    .w_full()
                    .h(px(1.))
                    .mt(espacio::E1)
                    .mb(espacio::E5)
                    .bg(t.borde),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(espacio::E4)
                .child(acciones)
                .child(autor("Tú", hora, t)),
        )
        .when(!adjuntos.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(espacio::E2)
                    .children(adjuntos.iter().map(|n| ficha_adjunto(n.clone(), t))),
            )
        })
        .child(
            div()
                .max_w(relative(0.88))
                .min_w_0()
                .px(px(13.))
                .py(px(9.))
                .rounded(radio::BLOQUE)
                .border_1()
                .border_color(if resaltado { t.acento } else { t.borde })
                .bg(t.hundido)
                .text_size(px(14.))
                .line_height(px(21.))
                .child(contenido),
        )
}

/// Tramo de la respuesta de Claude. El hilo de la izquierda une los tramos de
/// un mismo turno, así que el espacio entre ellos va por dentro.
fn respuesta(abre: bool, hora: Option<String>, contenido: impl IntoElement, t: &Tema) -> Div {
    div()
        .w_full()
        .px(espacio::E8)
        .when(abre, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(espacio::E4)
                    .child(sello(22., t))
                    .child(autor("Claude", hora, t)),
            )
        })
        .child(
            div()
                .relative()
                .pl(px(SANGRIA))
                .pb(espacio::E6)
                .when(abre, |d| d.pt(espacio::E2))
                .child(
                    div()
                        .absolute()
                        .left(px(10.5))
                        .top(px(if abre { 6. } else { 0. }))
                        .bottom_0()
                        .w(px(1.))
                        .bg(t.borde),
                )
                .child(contenido),
        )
}

fn etiqueta(fondo: Rgba, color: Rgba) -> Div {
    div()
        .h(px(24.))
        .flex()
        .items_center()
        .gap(espacio::E2)
        .px(espacio::E3)
        .rounded(radio::CONTROL)
        .bg(fondo)
        .text_size(px(texto::META.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
}

fn fondo_estado(e: Estado, t: &Tema) -> Rgba {
    match e {
        Estado::Ejecutando => t.ejecutando_suave,
        Estado::Pensando => t.pensando_suave,
        Estado::EsperaPermiso => t.espera_suave,
        Estado::Terminado => t.terminado_suave,
        Estado::Error => t.error_suave,
        Estado::EnCola => t.hundido,
    }
}

fn aviso_turno(e: Estado, frase: String, t: &Tema) -> Div {
    div().flex().child(
        etiqueta(fondo_estado(e, t), t.estado(e))
            .child(icono(e.icono(), 13., t.estado(e)))
            .child(frase),
    )
}

fn marco_tarjeta(borde: Rgba, t: &Tema) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(radio::TARJETA)
        .border_1()
        .border_color(borde)
        .bg(t.superficie)
}

fn cabecera_tarjeta(id: impl Into<ElementId>, t: &Tema) -> Stateful<Div> {
    let hover = t.hover;
    div()
        .id(id)
        .h(px(36.))
        .flex()
        .items_center()
        .gap(espacio::E3)
        .pl(espacio::E3)
        .pr(espacio::E4)
        .rounded(radio::CELDA)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
}

// ---------------------------------------------------------------- agentes

fn tarjeta_agentes(
    i: usize,
    ids: &[String],
    a: &Actividad,
    t: &Tema,
    cx: &mut Context<Deck>,
) -> Div {
    let agentes: Vec<&Agente> = ids.iter().filter_map(|i| a.agente(i)).collect();
    let n = agentes.len();
    let terminados = agentes.iter().filter(|g| !pr::vivo(g)).count();
    let fallidos = agentes
        .iter()
        .filter(|g| g.estado == EstadoAgente::Fallido)
        .count();
    let mut nota = format!("{terminados} de {n}");
    if fallidos > 0 {
        nota += &format!(", {fallidos} con error");
    }
    let ahora = ahora_ms();
    let hover = t.hover;
    let sobran = n.saturating_sub(AGENTES_VISIBLES);
    marco_tarjeta(t.borde, t)
        .child(
            cabecera_tarjeta(("agentes", i), t)
                .child(ficha(Tipo::Agente, 22., t))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if n == 1 {
                            "Lancé un agente".to_owned()
                        } else {
                            format!("Lancé {n} agentes")
                        }),
                )
                .child(avance(terminados, n, t))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(texto::META.0))
                        .text_color(t.texto_2)
                        .child(nota),
                )
                .child(icono("ui/derecha.svg", 10., t.texto_2))
                .on_click(cx.listener(|d, _, _, cx| d.abrir_agente(None, cx))),
        )
        .children(
            agentes
                .iter()
                .take(AGENTES_VISIBLES)
                .enumerate()
                .map(|(j, g)| {
                    let (e, nombre) = pr::estado_agente(a, g, false);
                    let id = g.id.clone();
                    let ultima = j + 1 == n;
                    div()
                        .id(SharedString::from(format!("chat-agente-{}", g.id)))
                        .h(px(30.))
                        .flex()
                        .items_center()
                        .gap(espacio::E3)
                        .px(espacio::E5)
                        .border_t_1()
                        .border_color(t.borde_suave)
                        .when(ultima, |d| d.rounded_b(radio::CELDA))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(simbolo(e, 14., t, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(pr::nombre_agente(g)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(texto::META.0))
                                .text_color(t.estado(e))
                                .child(nombre),
                        )
                        .child(
                            mono(pr::reloj(g.duracion_ms(ahora)))
                                .flex_none()
                                .text_size(px(texto::META.0))
                                .text_color(t.texto_2),
                        )
                        .on_click(
                            cx.listener(move |d, _, _, cx| d.abrir_agente(Some(id.clone()), cx)),
                        )
                }),
        )
        .when(sobran > 0, |d| {
            d.child(
                div()
                    .px(espacio::E5)
                    .py(espacio::E2)
                    .border_t_1()
                    .border_color(t.borde_suave)
                    .text_size(px(texto::META.0))
                    .text_color(t.texto_2)
                    .child(format!("y {sobran} más")),
            )
        })
}

// ---------------------------------------------------------------- herramientas

impl Deck {
    fn tarjeta_herramientas(
        &self,
        i: usize,
        ids: &[String],
        p: &Pestana,
        a: &Actividad,
        t: &Tema,
        cx: &mut Context<Deck>,
    ) -> Div {
        let tarjetas: Vec<Option<&Tarjeta>> = ids.iter().map(|i| a.tarjeta(i)).collect();
        let tipo_de = |id: &String| p.vistazos.get(id).map_or(Tipo::Otra, |v| v.tipo);
        let ahora = ahora_ms();
        if let ([id], [c]) = (ids, tarjetas.as_slice()) {
            return match c {
                Some(c) => self.tarjeta(p, c, false, ahora, t, cx),
                None => olvidadas(&[(tipo_de(id), 1)], 1, t),
            };
        }
        // Manda lo que necesita atención; si no, cómo acabó la última.
        let peor = tarjetas
            .iter()
            .flatten()
            .map(|c| pr::estado_tarjeta(c.estado).0)
            .min_by_key(|e| e.urgencia())
            .unwrap_or(Estado::Terminado);
        let clave = format!("grupo-{}", ids[0]);
        let elegido = p.plegado.get(&clave).copied();
        let abierto = elegido.unwrap_or(matches!(
            peor,
            Estado::Error | Estado::EsperaPermiso | Estado::Ejecutando
        ));
        // Abierto por el usuario se ve entero; abierto solo, lo último.
        let desde = if elegido == Some(true) {
            0
        } else {
            ids.len().saturating_sub(LLAMADAS_VISIBLES)
        };
        let perdidas = contar(
            ids[desde..]
                .iter()
                .zip(&tarjetas[desde..])
                .filter(|(_, c)| c.is_none())
                .map(|(id, _)| tipo_de(id)),
        );
        let n_perdidas = perdidas.iter().map(|(_, n)| n).sum::<usize>();
        let cabecera = marco_tarjeta(
            match peor {
                Estado::Error => t.error,
                Estado::EsperaPermiso => t.espera,
                _ => t.borde,
            },
            t,
        )
        .child(
            cabecera_tarjeta(("herramientas", i), t)
                .child(simbolo(peor, 14., t, cx))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{} llamadas", ids.len())),
                )
                .child(fichas_por_tipo(&contar(ids.iter().map(tipo_de)), t))
                .when(abierto && desde > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(px(texto::META.0))
                            .text_color(t.texto_2)
                            .child(format!("últimas {LLAMADAS_VISIBLES}")),
                    )
                })
                .child(icono(flecha(abierto), 10., t.texto_2))
                .on_click(cx.listener(move |d, _, _, cx| d.plegar(clave.clone(), !abierto, cx))),
        );
        div()
            .flex()
            .flex_col()
            .gap(espacio::E2)
            .child(cabecera)
            .when(abierto, |d| {
                d.child(
                    div()
                        .pl(espacio::E5)
                        .flex()
                        .flex_col()
                        .gap(espacio::E2)
                        .when(n_perdidas > 0, |d| {
                            d.child(olvidadas(&perdidas, n_perdidas, t))
                        })
                        .children(
                            tarjetas[desde..]
                                .iter()
                                .flatten()
                                .map(|c| self.tarjeta(p, c, false, ahora, t, cx)),
                        ),
                )
            })
    }
}

fn contar(tipos: impl Iterator<Item = Tipo>) -> Vec<(Tipo, usize)> {
    let mut r: Vec<(Tipo, usize)> = Vec::new();
    for tipo in tipos {
        match r.iter_mut().find(|(x, _)| *x == tipo) {
            Some((_, n)) => *n += 1,
            None => r.push((tipo, 1)),
        }
    }
    r
}

fn fichas_por_tipo(tipos: &[(Tipo, usize)], t: &Tema) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .gap(espacio::E4)
        .children(tipos.iter().map(|(tipo, n)| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(espacio::E1)
                .text_size(px(texto::META.0))
                .text_color(t.texto_2)
                .child(ficha(*tipo, 18., t))
                .child(format!("{} {n}", tipo.nombre()))
        }))
}

/// Llamadas cuyo detalle ya salió de la memoria.
fn olvidadas(tipos: &[(Tipo, usize)], n: usize, t: &Tema) -> Div {
    marco_tarjeta(t.borde_suave, t).child(
        div()
            .h(px(34.))
            .flex()
            .items_center()
            .gap(espacio::E4)
            .px(espacio::E3)
            .child(fichas_por_tipo(tipos, t))
            .child(
                div()
                    .flex_none()
                    .text_size(px(texto::META.0))
                    .text_color(t.texto_2)
                    .child(if n == 1 {
                        "Ya no se guarda el detalle"
                    } else {
                        "Ya no se guardan los detalles"
                    }),
            ),
    )
}

impl Deck {
    /// Cierre discreto del turno: cuánto tardó, qué archivos cambió y qué se
    /// puede hacer con la respuesta.
    #[allow(clippy::too_many_arguments)]
    fn fin_de_turno(
        &self,
        i: usize,
        n: usize,
        cambios: &[pr::CambioArchivo],
        abierto: bool,
        a: &Actividad,
        abre: bool,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(Entrada::FinTurno { resumen, .. }), Some(p)) = (a.linea.get(n), self.actual())
        else {
            return div().into_any_element();
        };
        let mut nota = match resumen.duracion_ms {
            Some(ms) => format!("Listo en {}", pr::duracion(ms)),
            None => "Listo".into(),
        };
        if let Some(c) = resumen.costo_turno_usd.filter(|c| *c >= 0.005) {
            nota += &format!(", {}", pr::costo(c));
        }
        let completa = pr::respuesta_desde(a, n);
        let puede = p.puede_escribir() && !a.ocupado && !p.modelos.is_empty();
        let suma = |f: fn(&pr::CambioArchivo) -> usize| cambios.iter().map(f).sum::<usize>();
        let signos = |mas: usize, menos: usize| {
            div()
                .flex()
                .flex_none()
                .gap(espacio::E1)
                .font_family(fuente::CODIGO)
                .text_size(px(11.))
                .child(div().text_color(t.terminado).child(format!("+{mas}")))
                .child(div().text_color(t.error).child(format!("−{menos}")))
        };
        let hover = t.hover;
        let linea = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(espacio::E3)
            .text_size(px(texto::META.0))
            .text_color(t.texto_2)
            .child(icono(Estado::Terminado.icono(), 12., t.terminado))
            .child(nota)
            .when(!cambios.is_empty(), |d| {
                d.child(
                    div()
                        .id(("cambios", n))
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .gap(espacio::E2)
                        .px(px(7.))
                        .rounded(radio::CONTROL)
                        .border_1()
                        .border_color(t.borde)
                        .bg(t.superficie)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(pr::plural(cambios.len(), "archivo", "archivos"))
                        .child(signos(suma(|c| c.mas), suma(|c| c.menos)))
                        .child(icono(flecha(abierto), 9., t.texto_2))
                        .on_click(cx.listener(move |d, _, _, cx| {
                            if let Some(p) = d.actual_mut() {
                                if !p.cambios_abiertos.remove(&n) {
                                    p.cambios_abiertos.insert(n);
                                }
                                p.lista.remeasure_items(i..i + 1);
                            }
                            cx.notify();
                        })),
                )
            })
            .when(!completa.is_empty(), |d| {
                d.child(boton_copiar(
                    format!("respuesta-{n}"),
                    completa,
                    false,
                    t,
                    cx,
                ))
            })
            .when(puede, |d| {
                d.child(
                    div()
                        .relative()
                        .child(
                            div()
                                .id(("reintentar", n))
                                .h(px(22.))
                                .flex()
                                .items_center()
                                .px(px(7.))
                                .rounded(radio::CONTROL)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .child("Reintentar con…")
                                .tooltip(pista_de(
                                    "Repite tu mensaje con otro modelo, que queda elegido",
                                ))
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    d.menu = Some(Menu::Reintentar(n));
                                    cx.notify();
                                })),
                        )
                        .when(self.menu == Some(Menu::Reintentar(n)), |d| {
                            d.child(self.menu_reintentar(
                                n,
                                self.valor_vigente(p, Some(a)),
                                p,
                                t,
                                cx,
                            ))
                        }),
                )
            });
        let detalle = abierto.then(|| {
            div()
                .w_full()
                .rounded(radio::TARJETA)
                .border_1()
                .border_color(t.borde)
                .bg(t.superficie)
                .text_size(px(texto::META.0))
                .children(cambios.iter().enumerate().map(|(k, c)| {
                    let tarjeta = c.tarjeta.clone();
                    div()
                        .id(("cambio", n * 1000 + k))
                        .min_h(px(28.))
                        .flex()
                        .items_center()
                        .gap(espacio::E3)
                        .px(espacio::E4)
                        .when(k > 0, |d| d.border_t_1().border_color(t.borde_suave))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(
                            mono(pr::ruta_corta(&c.ruta, &p.cwd))
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(signos(c.mas, c.menos))
                        .on_click(cx.listener(move |d, _, _, cx| d.abrir_visor(&tarjeta, cx)))
                }))
        });
        let contenido = div()
            .flex()
            .flex_col()
            .gap(espacio::E3)
            .child(linea)
            .children(detalle);
        respuesta(abre, None, contenido, t).into_any_element()
    }
}
