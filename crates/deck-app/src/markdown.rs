//! Markdown de los mensajes: se interpreta una vez y se pinta en cada frame.

use std::ops::Range;

use gpui::{prelude::*, *};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::abrir::Como;
use crate::app::Deck;
use crate::componentes::{boton_copiar, copiar, pista_de, se_copio};
use crate::documento::{Documento, tipo};
use crate::presentacion::limpiar;
use crate::resaltado;
use crate::rutas::{Buscador, Referencia};
use crate::tema::{Tema, codigo, fuente, texto};
use crate::texto_sel::{self, CELDA, LINEA, PARRAFO, Texto, pieza};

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
    Ruta(Referencia),
    /// El texto alternativo de una imagen y de dónde sale.
    Imagen(String),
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
                Tag::Image { dest_url, .. } => {
                    abiertas.push((rico.texto.len(), Marca::Imagen(dest_url.to_string())))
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
                TagEnd::Image => {
                    if let Some((ini, m)) = abiertas.pop() {
                        if let (Marca::Imagen(de), true) = (&m, ini == rico.texto.len()) {
                            rico.texto
                                .push_str(de.rsplit(['/', '\\']).next().unwrap_or(de));
                        }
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

/// Marca las rutas de archivos que existen. Los bloques de código no se miran.
pub fn enlazar(bloques: &mut [Bloque], b: &Buscador) {
    for bloque in bloques {
        match bloque {
            Bloque::Parrafo { rico, .. } => rico.enlazar(b),
            Bloque::Tabla(filas) => filas.iter_mut().flatten().for_each(|r| r.enlazar(b)),
            _ => {}
        }
    }
}

enum Destino {
    Archivo(Referencia),
    /// Otra sección del mismo documento.
    Seccion(String),
    Web(String),
    Copia(String),
}

/// Dónde se pinta: en la conversación o dentro de un documento abierto.
pub struct Sitio<'a> {
    pub deck: &'a WeakEntity<Deck>,
    pub documento: Option<&'a WeakEntity<Documento>>,
}

impl Sitio<'_> {
    fn zona(&self) -> usize {
        match self.documento {
            Some(_) => texto_sel::DOCUMENTO,
            None => texto_sel::CHAT,
        }
    }
}

impl Rico {
    pub fn imagenes(&self) -> impl Iterator<Item = (Range<usize>, &str)> {
        self.marcas.iter().filter_map(|(r, m)| match m {
            Marca::Imagen(de) => Some((r.clone(), de.as_str())),
            _ => None,
        })
    }

    fn enlazar(&mut self, b: &Buscador) {
        let mut nuevas = Vec::new();
        let mut ocupados: Vec<Range<usize>> = Vec::new();
        for (r, m) in &self.marcas {
            let ruta = match m {
                Marca::Codigo => b.entera(&self.texto[r.clone()]),
                Marca::Enlace(u) => b.enlace(u),
                _ => continue,
            };
            ocupados.push(r.clone());
            nuevas.extend(ruta.map(|x| (r.clone(), Marca::Ruta(x))));
        }
        ocupados.sort_by_key(|r| r.start);
        let fin = self.texto.len();
        let mut desde = 0;
        for o in ocupados.into_iter().chain(std::iter::once(fin..fin)) {
            if o.start > desde {
                nuevas.extend(
                    b.en_texto(&self.texto[desde..o.start])
                        .into_iter()
                        .map(|(r, x)| (r.start + desde..r.end + desde, Marca::Ruta(x))),
                );
            }
            desde = desde.max(o.end);
        }
        self.marcas.extend(nuevas);
    }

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
                        Marca::Imagen(_) => h.font_style = Some(FontStyle::Italic),
                        Marca::Codigo => h.background_color = Some(t.hundido.into()),
                        Marca::Enlace(_) | Marca::Ruta(_) => {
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
    fn pintar(
        &self,
        id: SharedString,
        (antes, prefijo): (&'static str, String),
        sitio: &Sitio,
        t: &Tema,
        cx: &App,
    ) -> Div {
        pieza(self.texto.clone())
            .tramos(self.tramos(t))
            .tras(antes, prefijo)
            .con(t, cx, |texto| self.con_enlaces(id, texto, sitio, t, cx))
    }

    fn con_enlaces(
        &self,
        id: SharedString,
        texto: StyledText,
        sitio: &Sitio,
        t: &Tema,
        cx: &App,
    ) -> AnyElement {
        let texto = texto.with_font_family_overrides(
            self.marcas
                .iter()
                .filter(|(r, m)| *m == Marca::Codigo && !r.is_empty())
                .map(|(r, _)| (r.clone(), fuente::CODIGO.into())),
        );
        let rutas: Vec<(Range<usize>, Referencia)> = self
            .marcas
            .iter()
            .filter_map(|(r, m)| match m {
                Marca::Ruta(x) if !r.is_empty() => Some((r.clone(), x.clone())),
                _ => None,
            })
            .collect();
        let es_ruta = |r: &Range<usize>| {
            rutas
                .iter()
                .any(|(x, _)| x.start < r.end && r.start < x.end)
        };
        let (rangos, destinos): (Vec<_>, Vec<_>) = self
            .marcas
            .iter()
            .filter(|(r, m)| !r.is_empty() && (matches!(m, Marca::Ruta(_)) || !es_ruta(r)))
            .filter_map(|(r, m)| match m {
                Marca::Ruta(x) => Some((r.clone(), Destino::Archivo(x.clone()))),
                Marca::Enlace(u) if u.starts_with("https://") || u.starts_with("http://") => {
                    Some((r.clone(), Destino::Web(u.clone())))
                }
                Marca::Enlace(u) if sitio.documento.is_some() && u.starts_with('#') => {
                    Some((r.clone(), Destino::Seccion(u[1..].to_owned())))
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
                    Destino::Archivo(x) => format!("Clic para abrir {}", x.ruta.display()).into(),
                    Destino::Seccion(_) => "Ir a la sección".into(),
                    Destino::Web(u) => u.clone().into(),
                    Destino::Copia(_) => "Clic para copiar".into(),
                }
            }))
            .collect();
        let trazado = texto.layout().clone();
        let (al_abrir, al_menu) = (sitio.deck.clone(), sitio.deck.clone());
        let (documento, zona) = (sitio.documento.cloned(), sitio.zona());
        div()
            .relative()
            // En la captura: el texto trata cualquier botón como un clic.
            .capture_any_mouse_down(move |e, _, cx| {
                if e.button != MouseButton::Right {
                    return;
                }
                cx.stop_propagation();
                let ruta = trazado
                    .index_for_position(e.position)
                    .ok()
                    .and_then(|i| rutas.iter().find(|(r, _)| r.contains(&i)));
                al_menu
                    .update(cx, |d, cx| match ruta {
                        Some((_, x)) => d.menu_de_ruta(x.clone(), e.position, cx),
                        None => d.menu_de_texto(zona, e.position, cx),
                    })
                    .ok();
            })
            .child(
                InteractiveText::new(ElementId::Name(id), texto)
                    .on_click(rangos, move |i, _, cx| match &destinos[i] {
                        _ if texto_sel::fue_seleccion(cx) => {}
                        Destino::Archivo(x) => {
                            // De un documento a otro no se sale del visor.
                            let como = match documento {
                                Some(_) if tipo(&x.ruta).is_some() => Como::Aqui,
                                _ => Como::Abrir,
                            };
                            al_abrir
                                .update(cx, |d, cx| d.abrir_ruta(x.clone(), como, cx))
                                .ok();
                        }
                        Destino::Seccion(ancla) => {
                            if let Some(d) = &documento {
                                d.update(cx, |d, cx| d.ir_a_seccion(ancla, cx)).ok();
                            }
                        }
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

/// Lo que separa un bloque del anterior al copiarlos, y su viñeta.
fn separacion(bloques: &[Bloque], i: usize) -> (&'static str, String) {
    let Bloque::Parrafo { nivel, vineta, .. } = &bloques[i] else {
        return (PARRAFO, String::new());
    };
    let en_lista = |b: &Bloque| matches!(b, Bloque::Parrafo { nivel, .. } if *nivel > 0);
    let seguido = *nivel > 0 && i > 0 && en_lista(&bloques[i - 1]);
    let prefijo = match vineta {
        Some(v) => format!("{}{v} ", "  ".repeat(nivel.saturating_sub(1))),
        None => "  ".repeat(*nivel),
    };
    (if seguido { LINEA } else { PARRAFO }, prefijo)
}

fn celda(fila: usize, columna: usize) -> &'static str {
    match (fila, columna) {
        (0, 0) => PARRAFO,
        (_, 0) => LINEA,
        _ => CELDA,
    }
}

/// Los de una parte del código, contados desde su principio.
fn tramos_de(
    tramos: &[(Range<usize>, u32)],
    parte: &Range<usize>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let desde = tramos.partition_point(|(r, _)| r.end <= parte.start);
    tramos[desde..]
        .iter()
        .take_while(|(r, _)| r.start < parte.end)
        .map(|(r, color)| {
            let h = HighlightStyle {
                color: Some(rgb(*color).into()),
                ..Default::default()
            };
            (
                r.start.max(parte.start) - parte.start..r.end.min(parte.end) - parte.start,
                h,
            )
        })
        .collect()
}

/// Parte de un bloque de código (bytes) o de una tabla (filas) que se pinta
/// como una fila propia: enteros no caben en una lista virtualizada.
#[derive(Clone, Debug, PartialEq)]
pub struct Trozo {
    pub rango: Range<usize>,
    pub primero: bool,
    pub ultimo: bool,
}

impl Trozo {
    fn todo(b: &Bloque) -> Trozo {
        Trozo {
            rango: 0..match b {
                Bloque::Codigo { texto, .. } => texto.len(),
                Bloque::Tabla(filas) => filas.len(),
                _ => 0,
            },
            primero: true,
            ultimo: true,
        }
    }
}

/// Lo mismo que registra `bloque` al pintarse, sin pintarlo.
pub fn textos(bloques: &[Bloque], i: usize, trozo: Option<&Trozo>) -> Vec<Texto> {
    let b = &bloques[i];
    let todo = Trozo::todo(b);
    let trozo = trozo.unwrap_or(&todo);
    let (antes, prefijo) = separacion(bloques, i);
    match b {
        Bloque::Parrafo { rico, .. } => vec![Texto::nuevo(rico.texto.clone(), antes, prefijo)],
        Bloque::Codigo { texto, .. } => vec![Texto::nuevo(
            texto[trozo.rango.clone()].to_owned(),
            if trozo.primero { antes } else { LINEA },
            prefijo,
        )],
        Bloque::Tabla(filas) => trozo
            .rango
            .clone()
            .flat_map(|f| {
                filas[f]
                    .iter()
                    .enumerate()
                    .map(move |(c, x)| Texto::nuevo(x.texto.clone(), celda(f, c), String::new()))
            })
            .collect(),
        Bloque::Regla => Vec::new(),
    }
}

pub fn lectura() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(SEPARACION))
        .w_full()
        .min_w_0()
        .text_size(px(14.))
        .line_height(px(22.))
}

pub const SEPARACION: f32 = 10.;

pub fn pintar(id: &str, bloques: &[Bloque], deck: &WeakEntity<Deck>, t: &Tema, cx: &App) -> Div {
    let sitio = Sitio {
        deck,
        documento: None,
    };
    lectura().children((0..bloques.len()).map(|i| bloque(id, bloques, i, None, &sitio, t, cx)))
}

pub fn bloque(
    id: &str,
    bloques: &[Bloque],
    i: usize,
    trozo: Option<&Trozo>,
    sitio: &Sitio,
    t: &Tema,
    cx: &App,
) -> AnyElement {
    let b = &bloques[i];
    let todo = Trozo::todo(b);
    let trozo = trozo.unwrap_or(&todo);
    let id = |j: usize| SharedString::from(format!("{id}-{i}-{j}"));
    match b {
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
            .child(div().flex_1().min_w_0().child(rico.pintar(
                id(0),
                separacion(bloques, i),
                sitio,
                t,
                cx,
            )))
            .into_any_element(),
        Bloque::Codigo {
            lenguaje,
            texto: c,
            tramos,
        } => div()
            .border_x_1()
            .when(trozo.primero, |d| d.rounded_t(px(8.)).border_t_1())
            .when(trozo.ultimo, |d| d.rounded_b(px(8.)).border_b_1())
            .border_color(t.codigo_borde)
            .bg(t.codigo_fondo)
            .font_family(fuente::CODIGO)
            .text_size(px(12.))
            .line_height(px(19.))
            .text_color(rgb(codigo::TEXTO))
            .children(trozo.primero.then(|| {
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
                    .child(boton_copiar(id(1), c.clone(), true, t, cx))
            }))
            .child(
                div()
                    .id(id(2 + trozo.rango.start))
                    .overflow_x_scroll()
                    .px(px(12.))
                    .when(trozo.primero, |d| d.pt(px(9.)))
                    .when(trozo.ultimo, |d| d.pb(px(9.)))
                    .child(
                        pieza(c[trozo.rango.clone()].to_owned())
                            .tramos(tramos_de(tramos, &trozo.rango))
                            .tras(if trozo.primero { PARRAFO } else { LINEA }, String::new())
                            .oscura()
                            .pintar(t, cx)
                            .whitespace_nowrap(),
                    ),
            )
            .into_any_element(),
        Bloque::Tabla(filas) => {
            let mut d = div()
                .flex()
                .flex_col()
                .border_x_1()
                .when(trozo.primero, |d| d.rounded_t(px(8.)).border_t_1())
                .when(trozo.ultimo, |d| d.rounded_b(px(8.)).border_b_1())
                .border_color(t.borde)
                .bg(t.superficie)
                .text_size(px(13.))
                .line_height(px(19.));
            for f in trozo.rango.clone() {
                let celdas = &filas[f];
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
                                .child(x.pintar(
                                    id(f * 100 + c),
                                    (celda(f, c), String::new()),
                                    sitio,
                                    t,
                                    cx,
                                ))
                        })),
                );
            }
            d.into_any_element()
        }
        Bloque::Regla => div().h(px(1.)).bg(t.borde).into_any_element(),
    }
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
    fn las_rutas_se_marcan_en_texto_codigo_enlaces_y_tablas() {
        let existe = |r: &std::path::Path| r.ends_with("a.rs");
        let cwd = std::path::Path::new(r"C:\p");
        let vistas = |md: &str| -> Vec<(String, Option<u32>)> {
            let mut b = interpretar(md);
            enlazar(&mut b, &Buscador::nuevo(cwd, &existe));
            let ricos: Vec<&Rico> = b
                .iter()
                .flat_map(|b| match b {
                    Bloque::Parrafo { rico, .. } => vec![rico],
                    Bloque::Tabla(f) => f.iter().flatten().collect(),
                    _ => Vec::new(),
                })
                .collect();
            for r in &ricos {
                let t = r.tramos(&Tema::claro());
                assert!(t.windows(2).all(|w| w[0].0.end <= w[1].0.start));
            }
            ricos
                .iter()
                .flat_map(|r| r.marcas.iter().map(move |m| (r, m)))
                .filter_map(|(r, (x, m))| match m {
                    Marca::Ruta(d) => Some((r.texto[x.clone()].to_owned(), d.linea)),
                    _ => None,
                })
                .collect()
        };
        let uno = |s: &str, l| vec![(s.to_owned(), l)];
        assert_eq!(
            vistas("Ñandú: mira **src/a.rs:3** ya"),
            uno("src/a.rs:3", Some(3))
        );
        assert_eq!(vistas("mira `src/a.rs:3`, ya"), uno("src/a.rs:3", Some(3)));
        assert_eq!(vistas("mira [esto](src/a.rs#L3)"), uno("esto", Some(3)));
        assert_eq!(vistas("|x|y|\n|-|-|\n|`a.rs`|b|"), uno("a.rs", None));
        assert!(vistas("[a.rs](https://x.y/a.rs) `cat a.rs`").is_empty());
        assert!(vistas("```\nsrc/a.rs\n```").is_empty());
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
