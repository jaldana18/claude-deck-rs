//! Una terminal pintada sobre `deck-pty`: la usan las consolas del panel de
//! abajo y las pestañas que corren la TUI de `claude`.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use deck_pty::{Color, Estilo, EventoTerminal, OpcionesTerminal, Pantalla, Terminal, Tramo};
use gpui::{prelude::*, *};

use crate::componentes::*;
use crate::tema::{Tema, espacio, fuente, radio};

pub const CONTEXTO: &str = "Terminal";
const LETRA: f32 = 12.5;
const ALTO: f32 = 18.;
const MARGEN: f32 = 12.;
/// Tras cada cambio se espera un cuadro: un programa que escupe miles de
/// líneas no debe repintar una vez por línea.
const CUADRO: Duration = Duration::from_millis(12);

pub enum EventoVista {
    Titulo(String),
    Terminada,
}

type Celda = (usize, usize);

pub struct VistaTerminal {
    /// Con el que se guarda su historial.
    pub id: String,
    opciones: OpcionesTerminal,
    term: Option<Terminal>,
    pub error: Option<String>,
    pub terminada: bool,
    pantalla: Rc<Pantalla>,
    foco: FocusHandle,
    /// Composición en curso (tilde muerta, IME), aún sin enviar.
    marcado: String,
    caja: Bounds<Pixels>,
    celda: Size<Pixels>,
    seleccion: Option<(Celda, Celda)>,
    arrastrando: bool,
    rueda: f32,
    /// Hay algo que no está en el historial guardado.
    pub sucia: bool,
}

impl EventEmitter<EventoVista> for VistaTerminal {}

impl Focusable for VistaTerminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.foco.clone()
    }
}

impl VistaTerminal {
    pub fn nueva(id: String, opciones: OpcionesTerminal, cx: &mut Context<Self>) -> Self {
        let mut v = VistaTerminal {
            id,
            opciones,
            term: None,
            error: None,
            terminada: false,
            pantalla: Rc::new(vacia()),
            foco: cx.focus_handle(),
            marcado: String::new(),
            caja: Bounds::default(),
            celda: size(px(7.5), px(ALTO)),
            seleccion: None,
            arrastrando: false,
            rueda: 0.,
            sucia: false,
        };
        v.lanzar(cx);
        v
    }

    fn lanzar(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded();
        self.terminada = false;
        self.error = None;
        match Terminal::abrir(&self.opciones, tx) {
            Ok(t) => self.term = Some(t),
            Err(e) => {
                self.term = None;
                log::error!("consola {}: {e}", self.id);
                self.error = Some(e.to_string());
                return cx.notify();
            }
        }
        cx.spawn(async move |this, cx| {
            while let Ok(e) = rx.recv().await {
                let mut lote = vec![e];
                while let Ok(e) = rx.try_recv() {
                    lote.push(e);
                }
                let r = this.update(cx, |v, cx| {
                    for e in lote {
                        v.evento(e, cx);
                    }
                });
                if r.is_err() {
                    break;
                }
                cx.background_executor().timer(CUADRO).await;
            }
        })
        .detach();
    }

    fn evento(&mut self, e: EventoTerminal, cx: &mut Context<Self>) {
        match e {
            EventoTerminal::Cambio => {
                self.sucia = true;
                self.releer(cx);
            }
            EventoTerminal::Titulo(t) => cx.emit(EventoVista::Titulo(t)),
            EventoTerminal::Copiar(t) => cx.write_to_clipboard(ClipboardItem::new_string(t)),
            EventoTerminal::Campana => {}
            EventoTerminal::Terminada { .. } => {
                self.releer(cx);
                self.terminada = true;
                cx.emit(EventoVista::Terminada);
            }
        }
    }

    fn releer(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = &self.term {
            let p = t.pantalla();
            if p.filas != self.pantalla.filas {
                self.seleccion = None;
            }
            self.pantalla = Rc::new(p);
            cx.notify();
        }
    }

    pub fn volcado(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.sucia) {
            return None;
        }
        self.term.as_ref().map(Terminal::volcado)
    }

    /// Con qué volver a abrir cuando se pida: la sesión de `claude` puede haber
    /// cambiado desde que se abrió.
    pub fn al_relanzar(&mut self, o: OpcionesTerminal) {
        self.opciones = OpcionesTerminal {
            columnas: self.opciones.columnas,
            filas: self.opciones.filas,
            ..o
        };
    }

    /// Vuelve a lanzar el programa conservando lo que había en pantalla.
    pub fn relanzar(&mut self, cx: &mut Context<Self>) {
        let previo = self.term.take().map(|t| t.volcado());
        self.opciones.previo = previo.or(self.opciones.previo.take());
        self.lanzar(cx);
        cx.notify();
    }

    pub fn escribir(&mut self, b: impl Into<Vec<u8>>, cx: &mut Context<Self>) {
        if self.terminada {
            return;
        }
        self.seleccion = None;
        if let Some(t) = &self.term {
            t.escribir(b);
        }
        if self.pantalla.desplazamiento > 0 {
            self.releer(cx);
        }
        cx.notify();
    }

    fn ajustar(&mut self, caja: Bounds<Pixels>, celda: Size<Pixels>, cx: &mut Context<Self>) {
        self.caja = caja;
        self.celda = celda;
        let c = (caja.size.width / celda.width).floor() as u16;
        let f = (caja.size.height / celda.height).floor() as u16;
        if (c, f) != (self.opciones.columnas, self.opciones.filas) && c > 4 && f > 0 {
            (self.opciones.columnas, self.opciones.filas) = (c, f);
            if let Some(t) = &self.term {
                t.redimensionar(c, f);
            }
            // Se está pintando: la lectura espera al siguiente cuadro.
            cx.spawn(async move |this, cx| {
                this.update(cx, |v, cx| v.releer(cx)).ok();
            })
            .detach();
        }
    }

    fn celda_en(&self, p: Point<Pixels>) -> Celda {
        let d = p - self.caja.origin;
        let f = (d.y / self.celda.height).floor().max(0.) as usize;
        let c = (d.x / self.celda.width).round().max(0.) as usize;
        (
            f.min(self.pantalla.filas.len().saturating_sub(1)),
            c.min(self.pantalla.columnas),
        )
    }

    fn texto_elegido(&self) -> Option<String> {
        let (a, b) = self.seleccion?;
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        if a == b {
            return None;
        }
        let lineas: Vec<String> = (a.0..=b.0)
            .filter_map(|f| {
                let fila = self.pantalla.filas.get(f)?;
                let desde = if f == a.0 { a.1 } else { 0 };
                let hasta = if f == b.0 { b.1 } else { usize::MAX };
                Some(recorte(fila, desde, hasta).trim_end().to_owned())
            })
            .collect();
        Some(lineas.join("\n")).filter(|t| !t.is_empty())
    }

    fn copiar(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(t) = self.texto_elegido() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(t));
        self.seleccion = None;
        cx.notify();
        true
    }

    fn pegar(&mut self, cx: &mut Context<Self>) {
        let texto = cx.read_from_clipboard().and_then(|c| c.text());
        if let (Some(t), Some(x)) = (&self.term, texto)
            && !self.terminada
        {
            t.pegar(&x);
        }
        cx.notify();
    }

    fn tecla(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        let ctrl = m.control && !m.alt;
        match k.key.as_str() {
            "c" if ctrl && self.copiar(cx) => {}
            "c" if ctrl && m.shift => {}
            "v" if ctrl => self.pegar(cx),
            "insert" if m.shift => self.pegar(cx),
            "pageup" if m.shift => self.desplazar(self.pantalla.filas.len() as i32 - 1, cx),
            "pagedown" if m.shift => self.desplazar(1 - self.pantalla.filas.len() as i32, cx),
            "enter" if self.terminada => self.relanzar(cx),
            _ => match bytes_de(k, self.pantalla.flechas_de_aplicacion) {
                Some(b) => self.escribir(b, cx),
                // Lo que escribe texto llega después, ya compuesto.
                None => return,
            },
        }
        cx.stop_propagation();
    }

    fn desplazar(&mut self, lineas: i32, cx: &mut Context<Self>) {
        if let Some(t) = &self.term {
            t.desplazar_lineas(lineas);
        }
        self.releer(cx);
    }

    fn girar(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.rueda += e.delta.pixel_delta(px(ALTO)).y / px(ALTO);
        let n = self.rueda.trunc() as i32;
        if n == 0 {
            return;
        }
        self.rueda -= n as f32;
        if self.pantalla.captura_raton {
            let (f, c) = self.celda_en(e.position);
            let boton = if n > 0 { 64 } else { 65 };
            let uno = format!("\x1b[<{boton};{};{}M", c + 1, f + 1);
            if let Some(t) = &self.term {
                t.escribir(uno.repeat(n.unsigned_abs() as usize));
            }
        } else {
            self.desplazar(n, cx);
        }
    }

    fn pulsar(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.foco, cx);
        let c = self.celda_en(e.position);
        self.seleccion = Some(match e.click_count {
            2 => self.palabra(c),
            3 => ((c.0, 0), (c.0, self.pantalla.columnas)),
            _ => (c, c),
        });
        self.arrastrando = e.click_count == 1;
        cx.notify();
    }

    fn palabra(&self, c: Celda) -> (Celda, Celda) {
        let Some(fila) = self.pantalla.filas.get(c.0) else {
            return (c, c);
        };
        let es = |n: usize| !recorte(fila, n, n + 1).trim().is_empty();
        let mut a = c.1;
        while a > 0 && es(a - 1) {
            a -= 1;
        }
        let mut b = c.1;
        while b < self.pantalla.columnas && es(b) {
            b += 1;
        }
        ((c.0, a), (c.0, b))
    }
}

impl Render for VistaTerminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Oscura también con el tema claro.
        let t = Tema::oscuro();
        let vista = cx.entity();
        let foco = self.foco.clone();
        let enfocada = foco.is_focused(window);
        let pantalla = self.pantalla.clone();
        let (seleccion, marcado) = (self.seleccion, self.marcado.clone());
        let (viva, arrastrando) = (!self.terminada, self.arrastrando);
        let trazo = canvas(
            |_, _, _| {},
            move |caja, _, window, cx| {
                window.handle_input(&foco, ElementInputHandler::new(caja, vista.clone()), cx);
                let letra = font(fuente::CODIGO);
                let ancho = {
                    let s = window.text_system();
                    let id = s.resolve_font(&letra);
                    s.advance(id, px(LETRA), 'm').map_or(px(7.5), |a| a.width)
                };
                let celda = size(ancho, px(ALTO));
                vista.update(cx, |v, cx| v.ajustar(caja, celda, cx));
                pintar(
                    &pantalla,
                    caja,
                    celda,
                    seleccion,
                    &marcado,
                    enfocada && viva,
                    &t,
                    window,
                    cx,
                );
            },
        )
        .size_full();
        div()
            .size_full()
            .relative()
            .bg(t.codigo_fondo)
            .text_color(t.texto)
            .key_context(CONTEXTO)
            .track_focus(&self.foco)
            .cursor_text()
            .on_key_down(cx.listener(Self::tecla))
            .on_scroll_wheel(cx.listener(Self::girar))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pulsar))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|v, _, _, cx| {
                    if !v.copiar(cx) {
                        v.pegar(cx)
                    }
                }),
            )
            .when(arrastrando, |d| {
                d.on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        let c = v.celda_en(e.position);
                        if let Some(s) = &mut v.seleccion {
                            s.1 = c;
                        }
                        cx.notify();
                    }
                }))
            })
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    v.arrastrando = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(8.))
                    .bottom(px(6.))
                    .left(px(MARGEN))
                    .right(px(MARGEN))
                    .overflow_hidden()
                    .child(trazo),
            )
            .when(self.pantalla.desplazamiento > 0, |d| {
                d.child(
                    boton_secundario("term-final", "Ir al final", 28., &t)
                        .absolute()
                        .right(px(16.))
                        .bottom(px(12.))
                        .on_click(cx.listener(|v, _, _, cx| {
                            if let Some(t) = &v.term {
                                t.ir_al_final();
                            }
                            v.releer(cx);
                        })),
                )
            })
            .when(self.terminada || self.error.is_some(), |d| {
                let texto = match &self.error {
                    Some(e) => format!("No se pudo abrir la terminal: {e}"),
                    None => "La consola terminó. Enter la vuelve a abrir.".into(),
                };
                d.child(
                    div()
                        .absolute()
                        .left(px(MARGEN))
                        .right(px(MARGEN))
                        .bottom(px(10.))
                        .flex()
                        .items_center()
                        .gap(espacio::E4)
                        .px(espacio::E5)
                        .py(espacio::E3)
                        .rounded(radio::BOTON)
                        .border_1()
                        .border_color(t.borde_fuerte)
                        .bg(t.superficie)
                        .child(div().flex_1().min_w_0().child(texto))
                        .child(
                            boton_secundario("term-otra-vez", "Volver a abrir", 28., &t).on_click(
                                cx.listener(|v, _, w, cx| {
                                    v.relanzar(cx);
                                    w.focus(&v.foco, cx);
                                }),
                            ),
                        ),
                )
            })
    }
}

/// Solo interesa el texto que se escribe: la terminal no tiene un campo que
/// consultar.
impl EntityInputHandler for VistaTerminal {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marcado.is_empty()).then(|| 0..self.marcado.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marcado.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        texto: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marcado.clear();
        self.escribir(texto.as_bytes(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        texto: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marcado = texto.to_owned();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        caja: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let c = self.pantalla.cursor.as_ref()?;
        Some(Bounds::new(
            caja.origin
                + point(
                    self.celda.width * c.columna as f32,
                    self.celda.height * c.fila as f32,
                ),
            self.celda,
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn vacia() -> Pantalla {
    Pantalla {
        columnas: 0,
        filas: Vec::new(),
        cursor: None,
        desplazamiento: 0,
        historial: 0,
        flechas_de_aplicacion: false,
        captura_raton: false,
    }
}

/// Texto entre dos columnas. Un tramo sin caracteres anchos tiene uno por
/// columna; en los demás se aproxima al reparto.
fn recorte(fila: &[Tramo], desde: usize, hasta: usize) -> String {
    let mut r = String::new();
    let mut col = 0;
    for x in fila {
        if x.columna > col {
            let a = col.max(desde);
            let b = x.columna.min(hasta);
            r.extend(std::iter::repeat_n(' ', b.saturating_sub(a)));
        }
        let n = x.texto.chars().count().max(1);
        let por_caracter = (x.ancho / n).max(1);
        for (i, c) in x.texto.chars().enumerate() {
            let en = x.columna + i * por_caracter;
            if en >= desde && en < hasta {
                r.push(c);
            }
        }
        col = x.columna + x.ancho;
    }
    r
}

#[allow(clippy::too_many_arguments)]
fn pintar(
    p: &Pantalla,
    caja: Bounds<Pixels>,
    celda: Size<Pixels>,
    seleccion: Option<(Celda, Celda)>,
    marcado: &str,
    enfocada: bool,
    t: &Tema,
    window: &mut Window,
    cx: &mut App,
) {
    let en =
        |f: usize, c: usize| caja.origin + point(celda.width * c as f32, celda.height * f as f32);
    let tramo = |f: usize, c: usize, ancho: usize| {
        Bounds::new(en(f, c), size(celda.width * ancho as f32, celda.height))
    };
    let escribir = |f: usize,
                    c: usize,
                    ancho: usize,
                    texto: &str,
                    e: &Estilo,
                    color,
                    w: &mut Window,
                    cx: &mut App| {
        let mut letra = font(fuente::CODIGO);
        if e.negrita {
            letra.weight = FontWeight::BOLD;
        }
        if e.cursiva {
            letra.style = FontStyle::Italic;
        }
        let run = TextRun {
            len: texto.len(),
            font: letra,
            color,
            background_color: None,
            underline: e.subrayado.then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(color),
                wavy: false,
            }),
            strikethrough: e.tachado.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(color),
            }),
        };
        let por_caracter = (ancho / texto.chars().count().max(1)).max(1);
        let linea = w.text_system().shape_line(
            texto.to_owned().into(),
            px(LETRA),
            &[run],
            Some(celda.width * por_caracter as f32),
        );
        linea
            .paint(en(f, c), celda.height, TextAlign::Left, None, w, cx)
            .ok();
    };
    for (f, fila) in p.filas.iter().enumerate() {
        for x in fila {
            let (_, fondo) = colores(&x.estilo, t);
            if let Some(b) = fondo {
                window.paint_quad(fill(tramo(f, x.columna, x.ancho), b));
            }
        }
    }
    if let Some((a, b)) = seleccion {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        for f in a.0..=b.0 {
            let desde = if f == a.0 { a.1 } else { 0 };
            let hasta = if f == b.0 { b.1 } else { p.columnas };
            if hasta > desde {
                window.paint_quad(fill(tramo(f, desde, hasta - desde), t.acento_suave));
            }
        }
    }
    for (f, fila) in p.filas.iter().enumerate() {
        for x in fila.iter().filter(|x| !x.texto.trim().is_empty()) {
            let (color, _) = colores(&x.estilo, t);
            escribir(
                f,
                x.columna,
                x.ancho,
                &x.texto,
                &x.estilo,
                color.into(),
                window,
                cx,
            );
        }
    }
    let Some(c) = &p.cursor else { return };
    let liso = Estilo {
        texto: Color::Defecto,
        fondo: Color::Defecto,
        negrita: false,
        tenue: false,
        cursiva: false,
        subrayado: !marcado.is_empty(),
        tachado: false,
        invertido: false,
    };
    if !marcado.is_empty() {
        let n = marcado.chars().count();
        window.paint_quad(fill(tramo(c.fila, c.columna, n), t.codigo_barra));
        return escribir(
            c.fila,
            c.columna,
            n,
            marcado,
            &liso,
            t.texto.into(),
            window,
            cx,
        );
    }
    let sitio = tramo(c.fila, c.columna, 1);
    if !enfocada {
        return window.paint_quad(outline(sitio, t.acento, BorderStyle::Solid));
    }
    window.paint_quad(fill(sitio, t.acento));
    if let Some(fila) = p.filas.get(c.fila) {
        let debajo = recorte(fila, c.columna, c.columna + 1);
        if !debajo.trim().is_empty() {
            escribir(
                c.fila,
                c.columna,
                1,
                &debajo,
                &liso,
                t.sobre_color.into(),
                window,
                cx,
            );
        }
    }
}

fn colores(e: &Estilo, t: &Tema) -> (Rgba, Option<Rgba>) {
    let texto = color(e.texto, t);
    let fondo = color(e.fondo, t);
    let (texto, fondo) = if e.invertido {
        (
            fondo.unwrap_or(t.codigo_fondo),
            Some(texto.unwrap_or(t.texto)),
        )
    } else {
        (texto.unwrap_or(t.texto), fondo)
    };
    let texto = if e.tenue {
        Rgba { a: 0.65, ..texto }
    } else {
        texto
    };
    (texto, fondo)
}

/// Los dieciséis colores con nombre salen de los tokens; el resto de la
/// paleta es la estándar de xterm.
fn color(c: Color, t: &Tema) -> Option<Rgba> {
    let de = |r: u8, g: u8, b: u8| rgb((r as u32) << 16 | (g as u32) << 8 | b as u32);
    Some(match c {
        Color::Defecto => return None,
        Color::Rgb(r, g, b) => de(r, g, b),
        Color::Paleta(n) => match n {
            0 => t.codigo_borde,
            1 | 9 => t.error,
            2 | 10 => t.terminado,
            3 | 11 => t.espera,
            4 | 12 => t.ejecutando,
            5 | 13 => t.pensando,
            6 | 14 => t.mcp,
            7 => t.texto_2,
            8 => t.borde_fuerte,
            15 => t.texto,
            16..=231 => {
                let n = n - 16;
                let v = |x: u8| if x == 0 { 0 } else { 55 + x * 40 };
                de(v(n / 36), v(n / 6 % 6), v(n % 6))
            }
            232.. => {
                let g = 8 + (n - 232) * 10;
                de(g, g, g)
            }
        },
    })
}

/// Lo que envía cada tecla que no escribe texto. `None`: es texto y llega
/// compuesto por la entrada del sistema.
fn bytes_de(k: &Keystroke, aplicacion: bool) -> Option<Vec<u8>> {
    let m = k.modifiers;
    // AltGr llega como Ctrl Alt.
    if m.control && m.alt {
        return None;
    }
    let mods = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
    let csi = |letra: char| match (mods, aplicacion) {
        (1, true) => format!("\x1bO{letra}"),
        (1, false) => format!("\x1b[{letra}"),
        _ => format!("\x1b[1;{mods}{letra}"),
    };
    let tilde = |n: u8| match mods {
        1 => format!("\x1b[{n}~"),
        _ => format!("\x1b[{n};{mods}~"),
    };
    let r = match k.key.as_str() {
        // Salto de línea sin enviar, como lo entiende la TUI de Claude.
        "enter" if m.shift || m.alt => "\x1b\r".into(),
        "enter" => "\r".into(),
        "backspace" if m.control => "\x17".into(),
        "backspace" if m.alt => "\x1b\x7f".into(),
        "backspace" => "\x7f".into(),
        "tab" if m.shift => "\x1b[Z".into(),
        "tab" => "\t".into(),
        "escape" => "\x1b".into(),
        "up" => csi('A'),
        "down" => csi('B'),
        "right" => csi('C'),
        "left" => csi('D'),
        "home" => csi('H'),
        "end" => csi('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => "\x1bOP".into(),
        "f2" => "\x1bOQ".into(),
        "f3" => "\x1bOR".into(),
        "f4" => "\x1bOS".into(),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => "\0".into(),
        x if m.control && x.len() == 1 => {
            let c = x.as_bytes()[0].to_ascii_uppercase();
            if !(b'@'..=b'_').contains(&c) {
                return None;
            }
            return Some(vec![c & 0x1f]);
        }
        x if m.alt && x.chars().count() == 1 => {
            format!("\x1b{}", if m.shift { x.to_uppercase() } else { x.into() })
        }
        _ => return None,
    };
    Some(r.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn b(t: &'static str, aplicacion: bool) -> Option<String> {
        bytes_de(&Keystroke::parse(t).unwrap(), aplicacion).map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn las_teclas_se_traducen_como_xterm() {
        assert_eq!(b("up", false).unwrap(), "\x1b[A");
        assert_eq!(b("up", true).unwrap(), "\x1bOA");
        assert_eq!(b("ctrl-right", true).unwrap(), "\x1b[1;5C");
        assert_eq!(b("ctrl-c", false).unwrap(), "\x03");
        assert_eq!(b("shift-enter", false).unwrap(), "\x1b\r");
        assert_eq!(b("alt-v", false).unwrap(), "\x1bv");
        assert_eq!(b("a", false), None);
        assert_eq!(b("ctrl-alt-q", false), None);
    }

    #[test]
    fn se_copia_por_columnas_respetando_huecos() {
        let tramo = |columna, ancho, texto: &str| Tramo {
            columna,
            ancho,
            texto: texto.into(),
            estilo: Estilo {
                texto: Color::Defecto,
                fondo: Color::Defecto,
                negrita: false,
                tenue: false,
                cursiva: false,
                subrayado: false,
                tachado: false,
                invertido: false,
            },
        };
        let f = [tramo(0, 3, "abc"), tramo(5, 4, "日本"), tramo(9, 1, "z")];
        assert_eq!(recorte(&f, 1, usize::MAX), "bc  日本z");
        assert_eq!(recorte(&f, 7, 10), "本z");
    }
}
