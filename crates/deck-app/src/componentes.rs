//! Piezas visuales compartidas por las vistas.

use std::rc::Rc;
use std::time::Duration;

use gpui::{prelude::*, *};

use crate::barra::lista_con_barra;
use crate::presentacion::{Linea, Signo, Tipo};
use crate::tema::{Estado, Tema, codigo, fuente};
use crate::texto_sel::{LINEA, PARRAFO, pieza};

pub fn icono(ruta: &'static str, lado: f32, color: impl Into<Hsla>) -> Svg {
    svg()
        .path(ruta)
        .size(px(lado))
        .flex_none()
        .text_color(color.into())
}

/// Símbolo del estado. Gira o late mientras hay trabajo en curso, salvo que
/// Windows pida reducir el movimiento.
pub fn simbolo(e: Estado, lado: f32, t: &Tema, cx: &App) -> Svg {
    let s = icono(e.icono(), lado, t.estado(e));
    if cx.reduce_motion() {
        return s;
    }
    match e {
        Estado::Ejecutando => s.with_timed_transformation(
            TimedTransformation::rotation(Duration::from_millis(1400), Transformation::default())
                .with_max_fps(30.),
        ),
        Estado::Pensando => s.with_timed_transformation(
            TimedTransformation::new(Duration::from_millis(800))
                .from(Transformation::alpha(1.))
                .to(Transformation::alpha(0.35))
                .alternate()
                .with_max_fps(30.),
        ),
        _ => s,
    }
}

pub fn color_tipo(tipo: Tipo, t: &Tema) -> Rgba {
    match tipo {
        Tipo::Mcp => t.mcp,
        Tipo::Api => t.api,
        _ => t.texto,
    }
}

/// Cuadro de color con el icono de la herramienta.
pub fn ficha(tipo: Tipo, lado: f32, t: &Tema) -> Div {
    let (fondo, color) = match tipo {
        Tipo::Mcp => (t.mcp, t.sobre_color),
        Tipo::Api => (t.api, t.sobre_color),
        Tipo::Bash => (t.codigo_fondo, rgb(codigo::TEXTO)),
        _ => (t.reposo, t.sobre_color),
    };
    div()
        .size(px(lado))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px((lado * 0.22).clamp(4., 8.)))
        .bg(fondo)
        .child(icono(tipo.icono(), lado * 0.56, color))
}

fn boton(id: impl Into<ElementId>, texto: impl Into<SharedString>, alto: f32) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(alto))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .px(px(12.))
        .rounded(px(6.))
        .whitespace_nowrap()
        .cursor_pointer()
        .child(texto.into())
}

pub fn boton_primario(
    id: impl Into<ElementId>,
    texto: impl Into<SharedString>,
    alto: f32,
    t: &Tema,
) -> Stateful<Div> {
    boton(id, texto, alto)
        .bg(t.acento)
        .text_color(t.sobre_color)
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|s| s.opacity(0.9))
}

pub fn boton_secundario(
    id: impl Into<ElementId>,
    texto: impl Into<SharedString>,
    alto: f32,
    t: &Tema,
) -> Stateful<Div> {
    let hover = t.hover;
    boton(id, texto, alto)
        .border_1()
        .border_color(t.borde_fuerte)
        .bg(t.superficie)
        .font_weight(FontWeight::MEDIUM)
        .hover(move |s| s.bg(hover))
}

pub fn boton_icono(
    id: impl Into<ElementId>,
    ruta: &'static str,
    lado: f32,
    pista: &'static str,
    t: &Tema,
) -> Stateful<Div> {
    let hover = t.hover;
    div()
        .id(id)
        .size(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icono(ruta, lado, t.texto_2))
        .tooltip(pista_de(pista))
}

struct Pista(SharedString);

impl Render for Pista {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Tema>();
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .shadow_md()
            .text_color(t.texto)
            .font_family(fuente::INTERFAZ)
            .text_size(px(12.))
            .line_height(px(16.))
            .child(self.0.clone())
    }
}

pub fn pista_de(
    texto: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let texto = texto.into();
    move |_, cx| {
        let texto = texto.clone();
        cx.new(|_| Pista(texto)).into()
    }
}

/// Selector de segmentos sobre fondo hundido.
pub fn segmentos<V: Copy + PartialEq + 'static>(
    id: &'static str,
    opciones: &[(V, &'static str)],
    activo: V,
    t: &Tema,
    elegir: impl Fn(V, &mut Window, &mut App) + 'static,
) -> Div {
    let elegir = Rc::new(elegir);
    div()
        .flex()
        .flex_none()
        .p(px(2.))
        .rounded(px(7.))
        .bg(t.hundido)
        .children(opciones.iter().enumerate().map(|(i, (v, nombre))| {
            let (v, elegir) = (*v, elegir.clone());
            let es = v == activo;
            div()
                .id((id, i))
                .h(px(26.))
                .flex()
                .items_center()
                .px(px(12.))
                .rounded(px(5.))
                .cursor_pointer()
                .text_color(if es { t.texto } else { t.texto_2 })
                .when(es, |d| d.bg(t.superficie).font_weight(FontWeight::SEMIBOLD))
                .child(*nombre)
                .on_click(move |_, w, cx| elegir(v, w, cx))
        }))
}

pub fn mono(texto: impl Into<SharedString>) -> Div {
    div().font_family(fuente::CODIGO).child(texto.into())
}

/// Bloque oscuro con desplazamiento propio.
pub fn bloque_texto(
    id: impl Into<ElementId>,
    texto: impl Into<SharedString>,
    apagado: bool,
    t: &Tema,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id(id)
        .overflow_y_scroll()
        .rounded(px(6.))
        .bg(t.codigo_fondo)
        .text_color(rgb(if apagado {
            codigo::TEXTO_2
        } else {
            codigo::TEXTO
        }))
        .font_family(fuente::CODIGO)
        .text_size(px(12.))
        .line_height(px(18.))
        .px(px(10.))
        .py(px(7.))
        .child(pieza(texto).oscura().pintar(t, cx).w_full())
}

/// `primera` empieza bloque en el texto que se copia.
pub fn fila_diff(l: &Linea, primera: bool, t: &Tema, cx: &App) -> Div {
    let (fondo, color, signo) = match l.signo {
        Signo::Mas => (Some(codigo::FILA_AGREGADA), codigo::VERDE, " +"),
        Signo::Menos => (Some(codigo::FILA_QUITADA), codigo::ROJO, " -"),
        Signo::Igual | Signo::Salto => (None, codigo::TEXTO_2, "  "),
    };
    let numero = l.numero.map(|n| n.to_string()).unwrap_or_default();
    div()
        .h(px(19.))
        .min_w_full()
        .flex()
        .pr(px(14.))
        .whitespace_nowrap()
        .when_some(fondo, |d, f| d.bg(rgb(f)))
        .child(
            div()
                .w(px(58.))
                .flex_none()
                .pr(px(12.))
                .text_right()
                .text_color(rgb(color))
                .child(format!("{numero}{signo}")),
        )
        .child(
            div()
                .flex_none()
                .when(l.signo == Signo::Salto, |d| {
                    d.text_color(rgb(codigo::TEXTO_2))
                })
                .child(
                    pieza(l.texto.clone())
                        .oscura()
                        .tras(if primera { PARRAFO } else { LINEA }, String::new())
                        .pintar(t, cx),
                ),
        )
}

fn caja_codigo(t: &Tema) -> Div {
    div()
        .bg(t.codigo_fondo)
        .text_color(rgb(codigo::TEXTO))
        .font_family(fuente::CODIGO)
        .text_size(px(12.))
        .line_height(px(19.))
        .py(px(6.))
        .overflow_hidden()
}

/// Diff o archivo completo; solo se pintan las filas visibles.
pub fn bloque_diff(id: impl Into<ElementId> + 'static, lineas: Rc<Vec<Linea>>, t: &Tema) -> Div {
    let mas_ancha = lineas
        .iter()
        .enumerate()
        .max_by_key(|(_, l)| l.texto.chars().count())
        .map(|(i, _)| i);
    let n = lineas.len();
    let t = *t;
    let id = id.into();
    caja_codigo(&t).rounded(px(7.)).child(lista_con_barra(
        ElementId::from((id.clone(), "barra")),
        move |mango| {
            uniform_list(id, n, move |r, _, cx| {
                r.map(|i| fila_diff(&lineas[i], i == 0, &t, cx))
                    .collect::<Vec<_>>()
            })
            .with_width_from_item(mas_ancha)
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .track_scroll(mango)
            .size_full()
            .into_any_element()
        },
    ))
}

pub fn diff_corto(lineas: &[Linea], max: usize, t: &Tema, cx: &App) -> Div {
    let filas = lineas.iter().take(max).enumerate();
    caja_codigo(t).children(filas.map(|(i, l)| fila_diff(l, i == 0, t, cx)))
}

pub fn mas_menos(mas: usize, menos: usize, t: &Tema) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(8.))
        .font_family(fuente::CODIGO)
        .text_size(px(12.))
        .child(div().text_color(t.terminado).child(format!("+{mas}")))
        .child(div().text_color(t.error).child(format!("-{menos}")))
}

/// Cuántos terminaron, en segmentos.
pub fn avance(hechos: usize, total: usize, t: &Tema) -> Div {
    // Con muchos agentes los segmentos serían invisibles: pasan a ser
    // proporcionales.
    let n = total.min(14);
    let llenos = hechos * n / total.max(1);
    div()
        .w(px(64.))
        .flex_none()
        .flex()
        .gap(px(2.))
        .children((0..n).map(|i| {
            div().flex_1().h(px(6.)).rounded(px(1.)).bg(if i < llenos {
                t.terminado
            } else {
                t.borde
            })
        }))
}

pub fn flecha(abierto: bool) -> &'static str {
    if abierto {
        "ui/abajo.svg"
    } else {
        "ui/derecha.svg"
    }
}

// ---------------------------------------------------------------- copiar

/// Lo último que se copió, mientras el botón lo confirma.
#[derive(Default)]
pub struct Copiado {
    clave: Option<SharedString>,
    vez: u64,
}

impl Global for Copiado {}

const CONFIRMACION: Duration = Duration::from_millis(1500);

pub fn copiar(clave: impl Into<SharedString>, texto: String, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(texto));
    let c = cx.default_global::<Copiado>();
    c.clave = Some(clave.into());
    c.vez += 1;
    let vez = c.vez;
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(CONFIRMACION).await;
        cx.update(|cx| {
            let c = cx.default_global::<Copiado>();
            if c.vez == vez {
                c.clave = None;
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

pub fn se_copio(clave: &str, cx: &App) -> bool {
    cx.try_global::<Copiado>()
        .and_then(|c| c.clave.as_ref())
        .is_some_and(|c| c.as_ref() == clave)
}

/// Botón que confirma con «Copiado». `oscuro` es para los bloques de código.
pub fn boton_copiar(
    clave: impl Into<SharedString>,
    texto: impl Into<SharedString>,
    oscuro: bool,
    t: &Tema,
    cx: &App,
) -> Stateful<Div> {
    let (clave, texto) = (clave.into(), texto.into());
    let hecho = se_copio(&clave, cx);
    let (color, fondo, borde): (Hsla, Hsla, Hsla) = if oscuro {
        (
            rgb(if hecho {
                codigo::VERDE
            } else {
                codigo::TEXTO_2
            })
            .into(),
            t.codigo_barra.into(),
            t.codigo_borde.into(),
        )
    } else {
        (
            if hecho { t.terminado } else { t.texto_2 }.into(),
            t.superficie.into(),
            t.borde.into(),
        )
    };
    div()
        .id(ElementId::Name(clave.clone()))
        .h(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(7.))
        .rounded(px(5.))
        .border_1()
        .border_color(borde)
        .bg(fondo)
        .cursor_pointer()
        .font_family(fuente::INTERFAZ)
        .text_size(px(11.))
        .line_height(px(16.))
        .font_weight(FontWeight::NORMAL)
        .text_color(color)
        .child(icono(
            if hecho {
                Estado::Terminado.icono()
            } else {
                "ui/copiar.svg"
            },
            11.,
            color,
        ))
        .child(if hecho { "Copiado" } else { "Copiar" })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            copiar(clave.clone(), texto.to_string(), cx)
        })
}

// ---------------------------------------------------------------- capas

/// Oscurece la ventana bajo lo que se abre encima. Usa el fondo del tema: no
/// hay un color propio para esto en el diseño.
pub fn velo(t: &Tema) -> Div {
    let mut fondo: Hsla = t.fondo.into();
    fondo.a = 0.72;
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .flex_col()
        .items_center()
        .bg(fondo)
}

pub fn tecla(texto: impl Into<SharedString>, t: &Tema) -> Div {
    mono(texto)
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(4.))
        .border_1()
        .border_color(t.borde)
        .bg(t.panel)
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(t.texto_2)
}

pub fn interruptor(id: impl Into<ElementId>, activo: bool, t: &Tema) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(32.))
        .h(px(18.))
        .flex_none()
        .p(px(2.))
        .rounded(px(9.))
        .cursor_pointer()
        .flex()
        .when(activo, |d| d.justify_end().bg(t.acento))
        .when(!activo, |d| d.bg(t.borde_fuerte))
        .child(div().size(px(14.)).rounded(px(7.)).bg(t.sobre_color))
}

/// Contexto usado, con una marca en el umbral de autocompactado.
pub fn barra_contexto(fraccion: Option<f64>, umbral: Option<f64>, t: &Tema) -> Div {
    let f = fraccion.unwrap_or(0.).clamp(0., 1.) as f32;
    let alto = umbral.is_some_and(|u| f64::from(f) >= u);
    div()
        .relative()
        .h(px(10.))
        .flex_none()
        .my(px(3.))
        .rounded(px(3.))
        .bg(t.borde)
        .child(div().h_full().rounded(px(3.)).w(relative(f)).bg(if alto {
            t.espera
        } else {
            t.reposo
        }))
        .children(umbral.map(|u| {
            div()
                .absolute()
                .left(relative(u as f32))
                .top(px(-3.))
                .w(px(2.))
                .h(px(16.))
                .bg(t.texto)
        }))
}
