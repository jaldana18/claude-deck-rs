//! Markdown de los mensajes: se interpreta una vez y se pinta en cada frame.

use std::ops::Range;

use gpui::{prelude::*, *};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::componentes::{boton_copiar, copiar, pista_de, se_copio};
use crate::presentacion::limpiar;
use crate::resaltado;
use crate::tema::{Tema, codigo, fuente, texto};

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Rico {
    pub texto: String,
    marcas: Vec<(Range<usize>, Marca)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Marca {
    Negrita,
    Cursiva,
    Tachado,
    Codigo,
    Enlace(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Bloque {
    Parrafo {
        rico: Rico,
        /// 0 si no es encabezado; 1 a 6 si lo es.
        titulo: u8,
        /// Nivel de lista y viñeta (`•`, `1.`).
        nivel: usize,
        vineta: Option<String>,
        cita: bool,
    },
    Codigo {
        lenguaje: String,
        texto: String,
        tramos: Vec<(Range<usize>, u32)>,
    },
    Tabla(Vec<Vec<Rico>>),
    Regla,
}

pub fn interpretar(md: &str) -> Vec<Bloque> {
    let opciones =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut r = Vec::new();
    let mut rico = Rico::default();
    let mut abiertas: Vec<(usize, Marca)> = Vec::new();
    let mut listas: Vec<Option<u64>> = Vec::new();
    let mut vineta: Option<String> = None;
    let mut citas = 0usize;
    let mut en_codigo: Option<(String, String)> = None;
    let mut tabla: Option<Vec<Vec<Rico>>> = None;

    macro_rules! cerrar {
        ($titulo:expr) => {
            if !rico.texto.trim().is_empty() || vineta.is_some() {
                r.push(Bloque::Parrafo {
                    rico: std::mem::take(&mut rico),
                    titulo: $titulo,
                    nivel: listas.len(),
                    vineta: vineta.take(),
                    cita: citas > 0,
                });
            }
        };
    }

    for e in Parser::new_ext(md, opciones) {
        match e {
            Event::Start(tag) => match tag {
                Tag::Strong => abiertas.push((rico.texto.len(), Marca::Negrita)),
                Tag::Emphasis => abiertas.push((rico.texto.len(), Marca::Cursiva)),
                Tag::Strikethrough => abiertas.push((rico.texto.len(), Marca::Tachado)),
                Tag::Link { dest_url, .. } => {
                    abiertas.push((rico.texto.len(), Marca::Enlace(dest_url.to_string())))
                }
                Tag::List(n) => {
                    cerrar!(0);
                    listas.push(n);
                }
                Tag::Item => {
                    vineta = Some(match listas.last_mut() {
                        Some(Some(n)) => {
                            *n += 1;
                            format!("{}.", *n - 1)
                        }
                        _ => "•".into(),
                    });
                }
                Tag::BlockQuote(_) => citas += 1,
                Tag::CodeBlock(k) => {
                    cerrar!(0);
                    let lenguaje = match k {
                        CodeBlockKind::Fenced(l) => {
                            l.split([' ', ',']).next().unwrap_or_default().to_owned()
                        }
                        CodeBlockKind::Indented => String::new(),
                    };
                    en_codigo = Some((lenguaje, String::new()));
                }
                Tag::Table(_) => tabla = Some(Vec::new()),
                Tag::TableHead | Tag::TableRow => {
                    if let Some(t) = &mut tabla {
                        t.push(Vec::new());
                    }
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link => {
                    if let Some((ini, m)) = abiertas.pop() {
                        rico.marcas.push((ini..rico.texto.len(), m));
                    }
                }
                TagEnd::Paragraph | TagEnd::Item => cerrar!(0),
                TagEnd::Heading(n) => cerrar!(n as u8),
                TagEnd::List(_) => {
                    listas.pop();
                }
                TagEnd::BlockQuote(_) => citas = citas.saturating_sub(1),
                TagEnd::CodeBlock => {
                    if let Some((lenguaje, c)) = en_codigo.take() {
                        let texto = limpiar(c.trim_end());
                        r.push(Bloque::Codigo {
                            tramos: resaltado::tramos(&lenguaje, &texto),
                            lenguaje,
                            texto,
                        });
                    }
                }
                TagEnd::TableCell => {
                    if let Some(f) = tabla.as_mut().and_then(|t| t.last_mut()) {
                        f.push(std::mem::take(&mut rico));
                    }
                }
                TagEnd::Table => r.extend(tabla.take().map(Bloque::Tabla)),
                _ => {}
            },
            Event::Text(s) => match &mut en_codigo {
                Some((_, c)) => c.push_str(&s),
                None => rico.texto.push_str(&s),
            },
            Event::Code(s) => {
                let ini = rico.texto.len();
                rico.texto.push_str(&s);
                rico.marcas.push((ini..rico.texto.len(), Marca::Codigo));
            }
            Event::SoftBreak => rico.texto.push(' '),
            Event::HardBreak => rico.texto.push('\n'),
            Event::Rule => r.push(Bloque::Regla),
            Event::TaskListMarker(hecha) => {
                vineta = Some(if hecha { "☑" } else { "☐" }.into());
            }
            Event::Html(s) | Event::InlineHtml(s) => rico.texto.push_str(&s),
            _ => {}
        }
    }
    cerrar!(0);
    r
}

enum Destino {
    Web(String),
    Copia(String),
}

impl Rico {
    /// Las marcas anidadas se aplanan en tramos sin solape, que es lo que pide
    /// `StyledText`.
    fn tramos(&self, t: &Tema) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut cortes: Vec<usize> = self
            .marcas
            .iter()
            .flat_map(|(r, _)| [r.start, r.end])
            .collect();
        cortes.sort_unstable();
        cortes.dedup();
        cortes
            .windows(2)
            .filter_map(|w| {
                let r = w[0]..w[1];
                let mut h = HighlightStyle::default();
                let mut alguna = false;
                for (_, m) in self
                    .marcas
                    .iter()
                    .filter(|(x, _)| x.start <= r.start && r.end <= x.end)
                {
                    alguna = true;
                    match m {
                        Marca::Negrita => h.font_weight = Some(FontWeight::SEMIBOLD),
                        Marca::Cursiva => h.font_style = Some(FontStyle::Italic),
                        Marca::Tachado => {
                            h.strikethrough = Some(StrikethroughStyle {
                                thickness: px(1.),
                                ..Default::default()
                            })
                        }
                        Marca::Codigo => h.background_color = Some(t.hundido.into()),
                        Marca::Enlace(_) => {
                            h.color = Some(t.acento.into());
                            h.underline = Some(UnderlineStyle {
                                thickness: px(1.),
                                ..Default::default()
                            });
                        }
                    }
                }
                alguna.then_some((r, h))
            })
            .collect()
    }

    /// Los enlaces se abren y el código en línea se copia.
    fn pintar(&self, id: SharedString, t: &Tema, cx: &App) -> AnyElement {
        let texto = StyledText::new(self.texto.clone())
            .with_highlights(self.tramos(t))
            .with_font_family_overrides(
                self.marcas
                    .iter()
                    .filter(|(r, m)| *m == Marca::Codigo && !r.is_empty())
                    .map(|(r, _)| (r.clone(), fuente::CODIGO.into())),
            );
        let (rangos, destinos): (Vec<_>, Vec<_>) = self
            .marcas
            .iter()
            .filter(|(r, _)| !r.is_empty())
            .filter_map(|(r, m)| match m {
                Marca::Enlace(u) if u.starts_with("https://") || u.starts_with("http://") => {
                    Some((r.clone(), Destino::Web(u.clone())))
                }
                Marca::Codigo => Some((r.clone(), Destino::Copia(self.texto[r.clone()].into()))),
                _ => None,
            })
            .unzip();
        if rangos.is_empty() {
            return texto.into_any_element();
        }
        let hecho = se_copio(&id, cx);
        let clave = id.clone();
        let pistas: Vec<_> = rangos
            .iter()
            .cloned()
            .zip(destinos.iter().map(|d| -> SharedString {
                match d {
                    Destino::Web(u) => u.clone().into(),
                    Destino::Copia(_) => "Clic para copiar".into(),
                }
            }))
            .collect();
        div()
            .relative()
            .child(
                InteractiveText::new(ElementId::Name(id), texto)
                    .on_click(rangos, move |i, _, cx| match &destinos[i] {
                        Destino::Web(u) => cx.open_url(u),
                        Destino::Copia(s) => copiar(clave.clone(), s.clone(), cx),
                    })
                    .tooltip(move |i, w, cx| {
                        let (_, p) = pistas.iter().find(|(r, _)| r.contains(&i))?;
                        Some(pista_de(p.clone())(w, cx))
                    }),
            )
            .when(hecho, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-4.))
                        .right_0()
                        .px(px(8.))
                        .rounded(px(5.))
                        .bg(t.terminado_suave)
                        .text_size(px(11.))
                        .text_color(t.terminado)
                        .child("Copiado"),
                )
            })
            .into_any_element()
    }
}

pub fn pintar(id: &str, bloques: &[Bloque], t: &Tema, cx: &App) -> Div {
    let mut caja = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .w_full()
        .min_w_0()
        .text_size(px(14.))
        .line_height(px(22.));
    for (i, b) in bloques.iter().enumerate() {
        let id = |j: usize| SharedString::from(format!("{id}-{i}-{j}"));
        caja = caja.child(match b {
            Bloque::Parrafo {
                rico,
                titulo,
                nivel,
                vineta,
                cita,
            } => div()
                .flex()
                .gap(px(8.))
                .when(*nivel > 1, |d| d.pl(px(18. * (*nivel as f32 - 1.))))
                .when(*nivel > 0 && vineta.is_none(), |d| {
                    d.pl(px(18. * *nivel as f32))
                })
                .when(*nivel > 0 && i > 0, |d| d.mt(px(-5.)))
                .when(*cita, |d| {
                    d.pl(px(12.))
                        .py(px(2.))
                        .border_l_2()
                        .border_color(t.borde_fuerte)
                        .text_color(t.texto_2)
                })
                .when(*titulo > 0, |d| {
                    let (tamano, alto, _) = match titulo {
                        1 => texto::TITULO_1,
                        2 => texto::TITULO_2,
                        _ => texto::TITULO_3,
                    };
                    d.font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(tamano))
                        .line_height(px(alto))
                        .when(i > 0, |d| d.mt(px(8.)))
                        .mb(px(-4.))
                })
                .children(vineta.clone().map(|v| {
                    div()
                        .flex_none()
                        .min_w(px(10.))
                        .text_color(t.texto_2)
                        .child(v)
                }))
                .child(div().flex_1().min_w_0().child(rico.pintar(id(0), t, cx)))
                .into_any_element(),
            Bloque::Codigo {
                lenguaje,
                texto: c,
                tramos,
            } => div()
                .rounded(px(8.))
                .border_1()
                .border_color(t.codigo_borde)
                .bg(t.codigo_fondo)
                .font_family(fuente::CODIGO)
                .text_size(px(12.))
                .line_height(px(19.))
                .text_color(rgb(codigo::TEXTO))
                .child(
                    div()
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .pl(px(12.))
                        .pr(px(4.))
                        .rounded_t(px(7.))
                        .border_b_1()
                        .border_color(t.codigo_borde)
                        .bg(t.codigo_barra)
                        .text_size(px(11.))
                        .text_color(rgb(codigo::TEXTO_2))
                        .child(if lenguaje.is_empty() {
                            "texto".to_owned()
                        } else {
                            lenguaje.clone()
                        })
                        .child(boton_copiar(id(1), c.clone(), true, t, cx)),
                )
                .child(
                    div()
                        .id(id(0))
                        .overflow_x_scroll()
                        .px(px(12.))
                        .py(px(9.))
                        .child(div().whitespace_nowrap().child(
                            StyledText::new(c.clone()).with_highlights(tramos.iter().map(
                                |(r, color)| {
                                    (
                                        r.clone(),
                                        HighlightStyle {
                                            color: Some(rgb(*color).into()),
                                            ..Default::default()
                                        },
                                    )
                                },
                            )),
                        )),
                )
                .into_any_element(),
            Bloque::Tabla(filas) => {
                let mut d = div()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(t.borde)
                    .rounded(px(8.))
                    .bg(t.superficie)
                    .text_size(px(13.))
                    .line_height(px(19.));
                for (f, celdas) in filas.iter().enumerate() {
                    d = d.child(
                        div()
                            .flex()
                            .when(f == 0, |d| {
                                d.font_weight(FontWeight::SEMIBOLD)
                                    .bg(t.panel)
                                    .rounded_t(px(7.))
                            })
                            .when(f > 0, |d| d.border_t_1().border_color(t.borde_suave))
                            .children(celdas.iter().enumerate().map(|(c, x)| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(10.))
                                    .py(px(5.))
                                    .child(x.pintar(id(f * 100 + c), t, cx))
                            })),
                    );
                }
                d.into_any_element()
            }
            Bloque::Regla => div().h(px(1.)).bg(t.borde).into_any_element(),
        });
    }
    caja
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui::*` trae su propia macro `test`.
    use core::prelude::v1::test;

    #[test]
    fn parrafos_listas_y_codigo() {
        let b = interpretar("# T\n\nHola **a `b`**\n\n1. uno\n2. dos\n\n```rs\nx\n```\n");
        assert_eq!(b.len(), 5);
        assert!(matches!(&b[0], Bloque::Parrafo { titulo: 1, .. }));
        assert!(matches!(&b[2], Bloque::Parrafo { vineta: Some(v), nivel: 1, .. } if v == "1."));
        assert_eq!(
            b[4],
            Bloque::Codigo {
                lenguaje: "rs".into(),
                texto: "x".into(),
                tramos: Vec::new(),
            }
        );
    }

    #[test]
    fn los_tramos_no_se_solapan() {
        let b = interpretar("**a *b* c** [d](https://x.y)");
        let Bloque::Parrafo { rico, .. } = &b[0] else {
            panic!()
        };
        let t = rico.tramos(&Tema::claro());
        assert!(t.windows(2).all(|w| w[0].0.end <= w[1].0.start));
    }
}
