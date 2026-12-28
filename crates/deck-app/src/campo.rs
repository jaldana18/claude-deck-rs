//! Campo de texto de varias líneas con IME (teclas muertas incluidas),
//! selección, portapapeles y deshacer.
//!
//! El manejo de `EntityInputHandler` parte del ejemplo `input.rs` de GPUI
//! (Apache-2.0).

use std::ops::Range;

use deck_core::Adjunto;
use gpui::{prelude::*, *};
use unicode_segmentation::UnicodeSegmentation;

use crate::tema::Tema;

actions!(
    campo,
    [
        Borrar,
        Suprimir,
        BorrarPalabra,
        Izquierda,
        Derecha,
        Arriba,
        Abajo,
        PalabraIzquierda,
        PalabraDerecha,
        SeleccionarIzquierda,
        SeleccionarDerecha,
        SeleccionarArriba,
        SeleccionarAbajo,
        SeleccionarPalabraIzquierda,
        SeleccionarPalabraDerecha,
        SeleccionarTodo,
        SeleccionarInicio,
        SeleccionarFin,
        Inicio,
        Fin,
        Pegar,
        Cortar,
        Copiar,
        Deshacer,
        SaltoDeLinea,
        Aceptar,
        Completar,
    ]
);

/// Combinaciones del campo: los atajos de la ventana no pueden repetirlas.
#[cfg(test)]
pub const TECLAS: &[&str] = &[
    "backspace",
    "shift-backspace",
    "delete",
    "ctrl-backspace",
    "left",
    "right",
    "up",
    "down",
    "ctrl-left",
    "ctrl-right",
    "shift-left",
    "shift-right",
    "shift-up",
    "shift-down",
    "ctrl-shift-left",
    "ctrl-shift-right",
    "shift-home",
    "shift-end",
    "ctrl-a",
    "home",
    "end",
    "ctrl-v",
    "ctrl-x",
    "ctrl-c",
    "ctrl-z",
    "shift-enter",
    "enter",
    "tab",
];

pub fn atajos() -> Vec<KeyBinding> {
    let c = Some("Campo");
    vec![
        KeyBinding::new("backspace", Borrar, c),
        KeyBinding::new("shift-backspace", Borrar, c),
        KeyBinding::new("delete", Suprimir, c),
        KeyBinding::new("ctrl-backspace", BorrarPalabra, c),
        KeyBinding::new("left", Izquierda, c),
        KeyBinding::new("right", Derecha, c),
        KeyBinding::new("up", Arriba, c),
        KeyBinding::new("down", Abajo, c),
        KeyBinding::new("ctrl-left", PalabraIzquierda, c),
        KeyBinding::new("ctrl-right", PalabraDerecha, c),
        KeyBinding::new("shift-left", SeleccionarIzquierda, c),
        KeyBinding::new("shift-right", SeleccionarDerecha, c),
        KeyBinding::new("shift-up", SeleccionarArriba, c),
        KeyBinding::new("shift-down", SeleccionarAbajo, c),
        KeyBinding::new("ctrl-shift-left", SeleccionarPalabraIzquierda, c),
        KeyBinding::new("ctrl-shift-right", SeleccionarPalabraDerecha, c),
        KeyBinding::new("shift-home", SeleccionarInicio, c),
        KeyBinding::new("shift-end", SeleccionarFin, c),
        KeyBinding::new("ctrl-a", SeleccionarTodo, c),
        KeyBinding::new("home", Inicio, c),
        KeyBinding::new("end", Fin, c),
        KeyBinding::new("ctrl-v", Pegar, c),
        KeyBinding::new("ctrl-x", Cortar, c),
        KeyBinding::new("ctrl-c", Copiar, c),
        KeyBinding::new("ctrl-z", Deshacer, c),
        KeyBinding::new("shift-enter", SaltoDeLinea, c),
        KeyBinding::new("enter", Aceptar, c),
        KeyBinding::new("tab", Completar, c),
    ]
}

pub enum EventoCampo {
    /// Flecha con una lista abierta.
    Mover(i32),
    /// Tab o Enter con una lista abierta.
    Elegir,
    /// Flecha en el borde del texto: -1 más antiguo, 1 más nuevo.
    Historial(i32),
    /// Se pegó una imagen o archivos.
    Adjuntar(Vec<Adjunto>),
    Enviar,
    Cambio,
}

pub struct Campo {
    foco: FocusHandle,
    texto: String,
    marcador: SharedString,
    seleccion: Range<usize>,
    /// El cursor está en `seleccion.start`.
    invertida: bool,
    marcado: Option<Range<usize>>,
    disposicion: Option<TextLayout>,
    caja: Option<Bounds<Pixels>>,
    arrastrando: bool,
    historial: Vec<(String, usize)>,
    scroll: ScrollHandle,
    una_linea: bool,
    con_lista: bool,
    recorriendo: bool,
}

const ALTO_LINEA: f32 = 21.;
const LINEAS_MAX: f32 = 8.;
const DESHACER_MAX: usize = 200;

fn adjuntos_de(c: ClipboardItem) -> Vec<Adjunto> {
    c.into_entries()
        .flat_map(|e| match e {
            ClipboardEntry::Image(i) => {
                vec![Adjunto::imagen(
                    "Imagen pegada",
                    i.format.mime_type(),
                    &i.bytes,
                )]
            }
            ClipboardEntry::ExternalPaths(r) => r
                .paths()
                .iter()
                .map(|r| Adjunto::Archivo { ruta: r.clone() })
                .collect(),
            ClipboardEntry::String(_) => Vec::new(),
        })
        .collect()
}

impl EventEmitter<EventoCampo> for Campo {}

impl Focusable for Campo {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.foco.clone()
    }
}

impl Campo {
    pub fn nuevo(marcador: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Campo {
            foco: cx.focus_handle(),
            texto: String::new(),
            marcador: marcador.into(),
            seleccion: 0..0,
            invertida: false,
            marcado: None,
            disposicion: None,
            caja: None,
            arrastrando: false,
            historial: Vec::new(),
            scroll: ScrollHandle::new(),
            una_linea: false,
            con_lista: false,
            recorriendo: false,
        }
    }

    /// Para buscar y renombrar: sin saltos de línea.
    pub fn de_una_linea(marcador: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Campo {
            una_linea: true,
            ..Campo::nuevo(marcador, cx)
        }
    }

    /// Con una lista abierta, las flechas, Tab y Enter son de la lista.
    pub fn con_lista(&mut self, lista: bool) {
        self.con_lista = lista;
    }

    /// Deja `texto` como si viniera del historial: las flechas lo siguen
    /// recorriendo hasta que el usuario lo edite.
    pub fn poner_del_historial(&mut self, texto: &str, cx: &mut Context<Self>) {
        self.poner(texto, cx);
        self.recorriendo = true;
    }

    pub fn seleccionar_todo(&mut self, cx: &mut Context<Self>) {
        self.invertida = false;
        self.seleccion = 0..self.texto.len();
        cx.notify();
    }

    pub fn hay_seleccion(&self) -> bool {
        !self.seleccion.is_empty()
    }

    /// El cursor se queda donde está.
    pub fn sin_seleccion(&mut self, cx: &mut Context<Self>) {
        if self.hay_seleccion() {
            self.mover(self.cursor(), cx);
        }
    }

    /// Texto hasta el cursor.
    pub fn antes_del_cursor(&self) -> &str {
        &self.texto[..self.cursor()]
    }

    /// Cambia lo que hay entre `desde` y el cursor.
    pub fn completar(&mut self, desde: usize, nuevo: &str, cx: &mut Context<Self>) {
        let r = desde.min(self.cursor())..self.cursor();
        self.reemplazar(r, nuevo, cx);
    }

    fn flecha(&mut self, sentido: i32, cx: &mut Context<Self>) {
        if self.con_lista {
            return cx.emit(EventoCampo::Mover(sentido));
        }
        let al_borde = if sentido < 0 {
            self.cursor() == 0
        } else {
            self.cursor() == self.texto.len()
        };
        if self.recorriendo || (sentido < 0 && al_borde) {
            return cx.emit(EventoCampo::Historial(sentido));
        }
        let a = self.vertical(sentido as f32);
        self.mover(a, cx);
    }

    pub fn texto(&self) -> &str {
        &self.texto
    }

    pub fn poner(&mut self, texto: &str, cx: &mut Context<Self>) {
        self.tomar(cx);
        self.texto = texto.to_owned();
        self.mover(self.texto.len(), cx);
        cx.emit(EventoCampo::Cambio);
    }

    pub fn tomar(&mut self, cx: &mut Context<Self>) -> String {
        self.recorriendo = false;
        self.seleccion = 0..0;
        self.invertida = false;
        self.marcado = None;
        self.historial.clear();
        cx.notify();
        std::mem::take(&mut self.texto)
    }

    fn cursor(&self) -> usize {
        if self.invertida {
            self.seleccion.start
        } else {
            self.seleccion.end
        }
    }

    fn mover(&mut self, a: usize, cx: &mut Context<Self>) {
        self.seleccion = a..a;
        self.invertida = false;
        self.revelar();
        cx.notify();
    }

    fn seleccionar_hasta(&mut self, a: usize, cx: &mut Context<Self>) {
        if self.invertida {
            self.seleccion.start = a;
        } else {
            self.seleccion.end = a;
        }
        if self.seleccion.end < self.seleccion.start {
            self.invertida = !self.invertida;
            self.seleccion = self.seleccion.end..self.seleccion.start;
        }
        self.revelar();
        cx.notify();
    }

    fn revelar(&mut self) {
        if self.cursor() == self.texto.len() {
            self.scroll.scroll_to_bottom();
        }
    }

    fn anterior(&self, i: usize) -> usize {
        self.texto[..i]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(p, _)| p)
    }

    fn siguiente(&self, i: usize) -> usize {
        self.texto[i..]
            .graphemes(true)
            .next()
            .map_or(i, |g| i + g.len())
    }

    fn palabra_anterior(&self, i: usize) -> usize {
        self.texto[..i]
            .unicode_word_indices()
            .next_back()
            .map_or(0, |(p, _)| p)
    }

    fn palabra_siguiente(&self, i: usize) -> usize {
        self.texto[i..]
            .unicode_word_indices()
            .next()
            .map_or(self.texto.len(), |(p, w)| i + p + w.len())
    }

    /// Posición del cursor una línea visual arriba (-1) o abajo (+1).
    fn vertical(&self, sentido: f32) -> usize {
        let fuera = if sentido < 0. { 0 } else { self.texto.len() };
        let (Some(d), Some(caja)) = (&self.disposicion, self.caja) else {
            return fuera;
        };
        let Some(p) = d.position_for_index(self.cursor()) else {
            return fuera;
        };
        let y = p.y + px(ALTO_LINEA * (sentido + 0.5));
        if y < caja.top() || y > caja.bottom() {
            return fuera;
        }
        self.indice_en(point(p.x, y))
    }

    fn indice_en(&self, p: Point<Pixels>) -> usize {
        let (false, Some(d)) = (self.texto.is_empty(), &self.disposicion) else {
            return 0;
        };
        let mut i = match d.index_for_position(p) {
            Ok(i) | Err(i) => i,
        }
        .min(self.texto.len());
        while !self.texto.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    /// Inicio y fin de la línea lógica del cursor.
    fn linea(&self) -> Range<usize> {
        let c = self.cursor();
        let ini = self.texto[..c].rfind('\n').map_or(0, |p| p + 1);
        let fin = self.texto[c..]
            .find('\n')
            .map_or(self.texto.len(), |p| c + p);
        ini..fin
    }

    fn reemplazar(&mut self, r: Range<usize>, nuevo: &str, cx: &mut Context<Self>) {
        self.recorriendo = false;
        self.historial.push((self.texto.clone(), self.cursor()));
        if self.historial.len() > DESHACER_MAX {
            self.historial.remove(0);
        }
        self.texto.replace_range(r.clone(), nuevo);
        self.marcado = None;
        cx.emit(EventoCampo::Cambio);
        self.mover(r.start + nuevo.len(), cx);
    }

    fn borrar_hacia(&mut self, a: usize, cx: &mut Context<Self>) {
        let r = if self.seleccion.is_empty() {
            let c = self.cursor();
            a.min(c)..a.max(c)
        } else {
            self.seleccion.clone()
        };
        if !r.is_empty() {
            self.reemplazar(r, "", cx);
        }
    }

    fn copiar(&self, cx: &mut Context<Self>) {
        if !self.seleccion.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.texto[self.seleccion.clone()].to_owned(),
            ));
        }
    }

    fn de_utf16(&self, r: &Range<usize>) -> Range<usize> {
        a_utf8(&self.texto, r.start)..a_utf8(&self.texto, r.end)
    }

    fn a_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let n = |i: usize| self.texto[..i].encode_utf16().count();
        n(r.start)..n(r.end)
    }
}

fn a_utf8(texto: &str, utf16: usize) -> usize {
    let mut n = 0;
    for (i, c) in texto.char_indices() {
        if n >= utf16 {
            return i;
        }
        n += c.len_utf16();
    }
    texto.len()
}

impl EntityInputHandler for Campo {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        real: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.de_utf16(&r);
        real.replace(self.a_utf16(&r));
        Some(self.texto[r].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.a_utf16(&self.seleccion),
            reversed: self.invertida,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marcado.as_ref().map(|r| self.a_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marcado = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        nuevo: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = r
            .map(|r| self.de_utf16(&r))
            .or(self.marcado.clone())
            .unwrap_or(self.seleccion.clone());
        self.reemplazar(r, nuevo, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        nuevo: &str,
        seleccion: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = r
            .map(|r| self.de_utf16(&r))
            .or(self.marcado.clone())
            .unwrap_or(self.seleccion.clone());
        self.texto.replace_range(r.clone(), nuevo);
        self.marcado = (!nuevo.is_empty()).then(|| r.start..r.start + nuevo.len());
        self.seleccion = match seleccion {
            Some(s) => r.start + a_utf8(nuevo, s.start)..r.start + a_utf8(nuevo, s.end),
            None => r.start + nuevo.len()..r.start + nuevo.len(),
        };
        self.invertida = false;
        cx.emit(EventoCampo::Cambio);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        caja: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = self.de_utf16(&r);
        let origen = if self.texto.is_empty() {
            caja.origin
        } else {
            self.disposicion.as_ref()?.position_for_index(r.start)?
        };
        Some(Bounds::new(origen, size(px(1.), px(ALTO_LINEA))))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let i = self.indice_en(p);
        Some(self.a_utf16(&(i..i)).start)
    }
}

impl Render for Campo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Tema>();
        let vacio = self.texto.is_empty();
        let visible: SharedString = if vacio {
            self.marcador.clone()
        } else {
            self.texto.clone().into()
        };
        let mut texto = StyledText::new(visible);
        if let Some(m) = self.marcado.clone().filter(|m| m.end <= self.texto.len()) {
            texto = texto.with_highlights([(
                m,
                HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )]);
        }
        let disposicion = texto.layout().clone();
        self.disposicion = Some(disposicion.clone());

        let entidad = cx.entity();
        let foco = self.foco.clone();
        let (seleccion, cursor) = (self.seleccion.clone(), self.cursor());
        let horizontal = self.una_linea.then(|| self.scroll.clone());
        let trazo = canvas(
            |_, _, _| {},
            move |caja, _, window, cx| {
                window.handle_input(&foco, ElementInputHandler::new(caja, entidad.clone()), cx);
                entidad.update(cx, |c, _| c.caja = Some(caja));
                let en = |i: usize| {
                    if vacio {
                        Some(caja.origin)
                    } else {
                        disposicion.position_for_index(i)
                    }
                };
                let alto = px(ALTO_LINEA);
                if !seleccion.is_empty()
                    && let (Some(a), Some(b)) = (en(seleccion.start), en(seleccion.end))
                {
                    let mut y = a.y;
                    while y <= b.y {
                        let x0 = if y == a.y { a.x } else { caja.left() };
                        let x1 = if y == b.y { b.x } else { caja.right() };
                        window.paint_quad(fill(
                            Bounds::from_corners(point(x0, y), point(x1, y + alto)),
                            t.acento_suave,
                        ));
                        y += alto;
                    }
                }
                if foco.is_focused(window)
                    && let Some(p) = en(cursor)
                {
                    if let Some(s) = &horizontal {
                        let v = s.bounds();
                        let falta = if p.x > v.right() - px(2.) {
                            v.right() - px(2.) - p.x
                        } else if p.x < v.left() {
                            v.left() - p.x
                        } else {
                            px(0.)
                        };
                        if falta != px(0.) {
                            let o = s.offset();
                            s.set_offset(point((o.x + falta).min(px(0.)), o.y));
                            window.refresh();
                        }
                    }
                    window.paint_quad(fill(
                        Bounds::new(point(p.x, p.y + px(2.)), size(px(1.5), alto - px(4.))),
                        t.acento,
                    ));
                }
            },
        )
        .absolute()
        .size_full();

        macro_rules! accion {
            ($($a:ident => |$s:ident, $cx:ident| $e:expr),* $(,)?) => {
                |d: Stateful<Div>, cx: &mut Context<Self>| {
                    d$(.on_action(cx.listener(|$s: &mut Self, _: &$a, _, $cx| { $e; })))*
                }
            };
        }
        let acciones = accion! {
            Borrar => |s, cx| { let a = s.anterior(s.cursor()); s.borrar_hacia(a, cx) },
            Suprimir => |s, cx| { let a = s.siguiente(s.cursor()); s.borrar_hacia(a, cx) },
            BorrarPalabra => |s, cx| { let a = s.palabra_anterior(s.cursor()); s.borrar_hacia(a, cx) },
            Izquierda => |s, cx| {
                let a = if s.seleccion.is_empty() { s.anterior(s.cursor()) } else { s.seleccion.start };
                s.mover(a, cx)
            },
            Derecha => |s, cx| {
                let a = if s.seleccion.is_empty() { s.siguiente(s.cursor()) } else { s.seleccion.end };
                s.mover(a, cx)
            },
            Arriba => |s, cx| s.flecha(-1, cx),
            Abajo => |s, cx| s.flecha(1, cx),
            PalabraIzquierda => |s, cx| { let a = s.palabra_anterior(s.cursor()); s.mover(a, cx) },
            PalabraDerecha => |s, cx| { let a = s.palabra_siguiente(s.cursor()); s.mover(a, cx) },
            SeleccionarIzquierda => |s, cx| { let a = s.anterior(s.cursor()); s.seleccionar_hasta(a, cx) },
            SeleccionarDerecha => |s, cx| { let a = s.siguiente(s.cursor()); s.seleccionar_hasta(a, cx) },
            SeleccionarArriba => |s, cx| { let a = s.vertical(-1.); s.seleccionar_hasta(a, cx) },
            SeleccionarAbajo => |s, cx| { let a = s.vertical(1.); s.seleccionar_hasta(a, cx) },
            SeleccionarPalabraIzquierda => |s, cx| { let a = s.palabra_anterior(s.cursor()); s.seleccionar_hasta(a, cx) },
            SeleccionarPalabraDerecha => |s, cx| { let a = s.palabra_siguiente(s.cursor()); s.seleccionar_hasta(a, cx) },
            SeleccionarInicio => |s, cx| { let a = s.linea().start; s.seleccionar_hasta(a, cx) },
            SeleccionarFin => |s, cx| { let a = s.linea().end; s.seleccionar_hasta(a, cx) },
            SeleccionarTodo => |s, cx| { s.invertida = false; s.seleccion = 0..s.texto.len(); cx.notify() },
            Inicio => |s, cx| { let a = s.linea().start; s.mover(a, cx) },
            Fin => |s, cx| { let a = s.linea().end; s.mover(a, cx) },
            Pegar => |s, cx| {
                let Some(c) = cx.read_from_clipboard() else { return };
                if let Some(x) = c.text().filter(|x| !x.is_empty()) {
                    let r = s.seleccion.clone();
                    let x = x.replace("\r\n", "\n");
                    let x = if s.una_linea { x.replace('\n', " ") } else { x };
                    s.reemplazar(r, &x, cx);
                } else if !s.una_linea {
                    let a = adjuntos_de(c);
                    if !a.is_empty() { cx.emit(EventoCampo::Adjuntar(a)) }
                }
            },
            Cortar => |s, cx| {
                s.copiar(cx);
                if !s.seleccion.is_empty() { let r = s.seleccion.clone(); s.reemplazar(r, "", cx) }
            },
            Copiar => |s, cx| s.copiar(cx),
            Deshacer => |s, cx| {
                if let Some((x, c)) = s.historial.pop() {
                    s.texto = x;
                    s.marcado = None;
                    cx.emit(EventoCampo::Cambio);
                    s.mover(c, cx);
                }
            },
            SaltoDeLinea => |s, cx| {
                if !s.una_linea { let r = s.seleccion.clone(); s.reemplazar(r, "\n", cx) }
            },
            Aceptar => |s, cx| cx.emit(if s.con_lista { EventoCampo::Elegir } else { EventoCampo::Enviar }),
            Completar => |s, cx| if s.con_lista { cx.emit(EventoCampo::Elegir) } else { cx.propagate() },
        };

        let base = div()
            .id("campo")
            .key_context("Campo")
            .track_focus(&self.foco)
            .track_scroll(&self.scroll)
            .map(|d| {
                if self.una_linea {
                    d.flex().whitespace_nowrap().overflow_x_scroll()
                } else {
                    d.overflow_y_scroll()
                }
            })
            .w_full()
            .min_h(px(ALTO_LINEA))
            .max_h(px(ALTO_LINEA * LINEAS_MAX))
            .text_size(px(14.))
            .line_height(px(ALTO_LINEA))
            .cursor(CursorStyle::IBeam)
            .text_color(if vacio { t.texto_3 } else { t.texto })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, window, cx| {
                    window.focus(&s.foco, cx);
                    let i = s.indice_en(e.position);
                    s.arrastrando = true;
                    match e.click_count {
                        2 => {
                            s.invertida = false;
                            s.seleccion =
                                s.palabra_anterior(s.siguiente(i))..s.palabra_siguiente(i);
                            s.arrastrando = false;
                            cx.notify();
                        }
                        3 => {
                            s.mover(i, cx);
                            s.seleccion = s.linea();
                            s.arrastrando = false;
                        }
                        _ if e.modifiers.shift => s.seleccionar_hasta(i, cx),
                        _ => s.mover(i, cx),
                    }
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if s.arrastrando && e.pressed_button == Some(MouseButton::Left) {
                    let i = s.indice_en(e.position);
                    s.seleccionar_hasta(i, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.arrastrando = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.arrastrando = false),
            )
            .child(
                div()
                    .relative()
                    .map(|d| {
                        if self.una_linea {
                            d.flex_none().min_w_full().pr(px(2.))
                        } else {
                            d.w_full()
                        }
                    })
                    .child(trazo)
                    .child(texto),
            );
        acciones(base, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::a_utf8;

    #[test]
    fn utf16_a_utf8_con_acentos_y_emoji() {
        let s = "añ😀b";
        assert_eq!(a_utf8(s, 0), 0);
        assert_eq!(a_utf8(s, 2), 3);
        assert_eq!(a_utf8(s, 4), 7);
        assert_eq!(a_utf8(s, 99), s.len());
    }
}
