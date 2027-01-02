//! Seleccionar con el ratón el texto de la conversación y copiarlo.
//!
//! Cada texto seleccionable es una `Pieza` y las piezas de un mensaje o de una
//! tarjeta forman una fila. Las filas se registran al pintarlas, en el orden en
//! que se construyen, y ese orden es el del texto copiado.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{prelude::*, *};
use unicode_segmentation::UnicodeSegmentation;

use crate::app::{Deck, Menu, Pestana};
use crate::campo;
use crate::componentes::copiar as al_portapapeles;
use crate::tema::{Tema, radio};

/// Cada zona es un intervalo de filas: una selección no sale de la suya.
const ZONA: usize = 1 << 28;
pub const CHAT: usize = 0;
pub const DETALLE: usize = ZONA;
pub const FLUJO: usize = 2 * ZONA;
/// Última fila de la vista de un agente.
pub const FLUJO_FIN: usize = LLAMADA - 1;
pub const LLAMADA: usize = 3 * ZONA;
pub const DOCUMENTO: usize = 4 * ZONA;

pub const PARRAFO: &str = "\n\n";
pub const LINEA: &str = "\n";
pub const CELDA: &str = "\t";

/// Distancia a un texto a la que un clic todavía empieza a seleccionarlo.
const CERCA: Pixels = px(6.);
/// Lo que se mueve el puntero en un clic sin que cuente como arrastre.
const HOLGURA: f32 = 4.;
pub const LATIDO: Duration = Duration::from_millis(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Pos {
    fila: usize,
    pieza: usize,
    byte: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Texto {
    texto: SharedString,
    /// Lo que lo separa de la pieza anterior de su fila.
    antes: &'static str,
    /// Viñeta o nombre del argumento: se ve, pero no es parte del texto.
    prefijo: String,
}

impl Texto {
    pub fn nuevo(texto: impl Into<SharedString>, antes: &'static str, prefijo: String) -> Self {
        Texto {
            texto: texto.into(),
            antes,
            prefijo,
        }
    }

    pub fn texto(&self) -> &str {
        &self.texto
    }
}

/// Lo encontrado al buscar, por fila y pieza.
#[derive(Default)]
pub struct Hallazgos {
    pub de: HashMap<(usize, usize), Vec<Range<usize>>>,
    pub actual: Option<(usize, usize, Range<usize>)>,
}

struct Visible {
    trazo: TextLayout,
    /// Solo la parte que no tapa ningún recorte.
    caja: Bounds<Pixels>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Unidad {
    #[default]
    Caracter,
    Palabra,
    Parrafo,
}

#[derive(Default)]
struct Estado {
    de: String,
    filas: BTreeMap<usize, Vec<Texto>>,
    visibles: BTreeMap<(usize, usize), Visible>,
    en: Option<usize>,
    ancla: Option<Range<Pos>>,
    rango: Option<Range<Pos>>,
    unidad: Unidad,
    arrastrando: bool,
    pulsado: Point<Pixels>,
    /// El gesto en curso seleccionó algo: al soltar no es un clic.
    gesto: bool,
    mensaje: Option<usize>,
    por_copiar: bool,
    hallazgos: Option<Rc<Hallazgos>>,
}

#[derive(Clone, Default)]
pub struct Textos(Rc<RefCell<Estado>>);

impl Global for Textos {}

pub struct Pieza {
    texto: SharedString,
    tramos: Vec<(Range<usize>, HighlightStyle)>,
    antes: &'static str,
    prefijo: String,
    oscura: bool,
}

pub fn pieza(texto: impl Into<SharedString>) -> Pieza {
    Pieza {
        texto: texto.into(),
        tramos: Vec::new(),
        antes: PARRAFO,
        prefijo: String::new(),
        oscura: false,
    }
}

impl Pieza {
    /// Ordenados y sin solape.
    pub fn tramos(mut self, tramos: Vec<(Range<usize>, HighlightStyle)>) -> Self {
        self.tramos = tramos;
        self
    }

    pub fn tras(mut self, antes: &'static str, prefijo: String) -> Self {
        self.antes = antes;
        self.prefijo = prefijo;
        self
    }

    /// Sobre el fondo de los bloques de código, oscuro en los dos temas.
    pub fn oscura(mut self) -> Self {
        self.oscura = true;
        self
    }

    pub fn pintar(self, t: &Tema, cx: &App) -> Div {
        self.con(t, cx, |x| x.into_any_element())
    }

    /// `envolver` recibe el texto ya resaltado. Fuera de una fila no se
    /// registra nada y es un texto normal.
    pub fn con(self, t: &Tema, cx: &App, envolver: impl FnOnce(StyledText) -> AnyElement) -> Div {
        let caja = div().relative();
        let registro = cx.try_global::<Textos>().and_then(|x| {
            let mut e = x.0.borrow_mut();
            let fila = e.en?;
            let piezas = e.filas.entry(fila).or_default();
            piezas.push(Texto {
                texto: self.texto.clone(),
                antes: self.antes,
                prefijo: self.prefijo,
            });
            let n = piezas.len() - 1;
            let sel = e
                .rango
                .as_ref()
                .and_then(|r| en_pieza(r, fila, n, &self.texto));
            Some((x.clone(), (fila, n), sel, e.hallazgos.clone()))
        });
        let Some((textos, clave, sel, hallazgos)) = registro else {
            return caja.child(envolver(
                StyledText::new(self.texto).with_highlights(self.tramos),
            ));
        };
        let fondo = if self.oscura {
            Tema::oscuro().acento_suave
        } else {
            t.acento_suave
        };
        let mut tramos = self.tramos;
        if let Some(h) = &hallazgos {
            for r in h.de.get(&clave).into_iter().flatten() {
                let actual = h
                    .actual
                    .as_ref()
                    .is_some_and(|(f, n, x)| (*f, *n) == clave && x == r);
                let fondo = match (actual, self.oscura) {
                    (true, true) => Tema::oscuro().espera_borde,
                    (true, false) => t.espera_borde,
                    (false, true) => Tema::oscuro().espera_suave,
                    (false, false) => t.espera_suave,
                };
                tramos = resaltar(tramos, Some(r.clone()), fondo.into());
            }
        }
        let texto = StyledText::new(self.texto).with_highlights(resaltar(
            tramos,
            sel.filter(|r| !r.is_empty()),
            fondo.into(),
        ));
        let trazo = texto.layout().clone();
        caja.cursor_text().child(envolver(texto)).child(
            canvas(
                move |_, window, _| {
                    let caja = trazo.bounds().intersect(&window.content_mask().bounds);
                    if caja.size.height > px(0.) {
                        textos
                            .0
                            .borrow_mut()
                            .visibles
                            .insert(clave, Visible { trazo, caja });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }
}

/// Lo que se construya hasta `acabar` es la fila `fila`.
pub fn empezar(fila: usize, cx: &App) {
    if let Some(x) = cx.try_global::<Textos>() {
        let mut e = x.0.borrow_mut();
        e.filas.insert(fila, Vec::new());
        e.en = Some(fila);
    }
}

pub fn acabar(cx: &App) {
    if let Some(x) = cx.try_global::<Textos>() {
        x.0.borrow_mut().en = None;
    }
}

/// Si el clic que termina fue en realidad una selección.
pub fn fue_seleccion(cx: &App) -> bool {
    cx.try_global::<Textos>()
        .is_some_and(|x| x.0.borrow().gesto)
}

impl Textos {
    pub fn de(cx: &App) -> Textos {
        cx.try_global::<Textos>().cloned().unwrap_or_default()
    }

    /// Al empezar cada cuadro. Con otra conversación no queda nada de la anterior.
    pub fn cuadro(&self, de: &str) {
        let mut e = self.0.borrow_mut();
        if e.de != de {
            *e = Estado {
                de: de.to_owned(),
                ..Estado::default()
            };
        }
        e.filas.clear();
        e.visibles.clear();
        e.en = None;
        e.hallazgos = None;
    }

    pub fn soltar_seleccion(&self) {
        let mut e = self.0.borrow_mut();
        e.ancla = None;
        e.rango = None;
        e.mensaje = None;
        e.arrastrando = false;
    }

    /// Las filas desde `fila` ya no son las mismas.
    pub fn cambiaron(&self, zona: usize, fila: usize) {
        let toca = self
            .rango()
            .is_some_and(|r| r.end.fila / ZONA == zona / ZONA && r.end.fila >= zona + fila);
        if toca {
            self.soltar_seleccion();
        }
    }

    fn rango(&self) -> Option<Range<Pos>> {
        self.0.borrow().rango.clone().filter(|r| r.start < r.end)
    }

    pub fn hay(&self) -> bool {
        self.rango().is_some()
    }

    /// En el cuadro que se está pintando.
    pub fn poner_hallazgos(&self, h: Option<Rc<Hallazgos>>) {
        self.0.borrow_mut().hallazgos = h;
    }

    /// De la primera a la última fila de una zona.
    pub fn seleccionar_zona(&self, zona: usize, filas: usize) {
        let pos = |fila, pieza| Pos {
            fila: zona + fila,
            pieza,
            byte: 0,
        };
        let mut e = self.0.borrow_mut();
        let r = pos(0, 0)..pos(filas.saturating_sub(1), usize::MAX);
        e.ancla = Some(r.clone());
        e.rango = Some(r).filter(|_| filas > 0);
        e.unidad = Unidad::Caracter;
    }

    #[cfg(test)]
    pub fn fila(&self, fila: usize) -> Option<Vec<Texto>> {
        self.0.borrow().filas.get(&fila).cloned()
    }

    /// Lo seleccionado en una zona cuyas filas se saben sin pintarlas.
    pub fn texto_de(&self, zona: usize, fila: impl Fn(usize) -> Vec<Texto>) -> Option<String> {
        let r = self
            .rango()
            .filter(|r| r.start.fila / ZONA == zona / ZONA)?;
        let filas = (r.start.fila..=r.end.fila)
            .map(|f| (f, fila(f - zona)))
            .collect();
        Some(copiado(&filas, &r)).filter(|s| !s.is_empty())
    }

    pub fn arrastrando(&self) -> bool {
        self.0.borrow().arrastrando
    }

    /// Un gesto nuevo del ratón.
    pub fn gesto_nuevo(&self) {
        self.0.borrow_mut().gesto = false;
    }

    /// Devuelve si había un texto donde se pulsó.
    pub fn pulsar(&self, zona: usize, en: Point<Pixels>, clics: usize, extender: bool) -> bool {
        let mut e = self.0.borrow_mut();
        let Some((clave, lejos)) = e.cercana(zona, en) else {
            return false;
        };
        if lejos > CERCA {
            return false;
        }
        let extiende = extender
            && e.ancla
                .as_ref()
                .is_some_and(|a| a.start.fila / ZONA == zona / ZONA);
        e.arrastrando = true;
        e.pulsado = en;
        e.mensaje = Some(clave.0);
        if extiende {
            e.gesto = true;
        } else {
            e.unidad = match clics {
                0 | 1 => Unidad::Caracter,
                2 => Unidad::Palabra,
                _ => Unidad::Parrafo,
            };
            e.gesto = clics > 1;
            e.ancla = e.unidad_en(clave, en);
            e.rango = e.ancla.clone();
            return true;
        }
        e.extender(clave, en);
        true
    }

    /// Devuelve si la selección cambió.
    pub fn mover(&self, en: Point<Pixels>) -> bool {
        let mut e = self.0.borrow_mut();
        let (true, Some(zona)) = (e.arrastrando, e.ancla.as_ref().map(|a| a.start.fila)) else {
            return false;
        };
        let d = en - e.pulsado;
        if !e.gesto && f32::from(d.x).hypot(f32::from(d.y)) < HOLGURA {
            return false;
        }
        let Some((clave, _)) = e.cercana(zona, en) else {
            return false;
        };
        let antes = e.rango.clone();
        e.extender(clave, en);
        let cambio = e.rango != antes;
        e.gesto |= cambio;
        cambio
    }

    fn soltar(&self) {
        self.0.borrow_mut().arrastrando = false;
    }

    fn apuntar(&self, zona: usize, en: Point<Pixels>) -> bool {
        let mut e = self.0.borrow_mut();
        let Some((clave, lejos)) = e.cercana(zona, en) else {
            return false;
        };
        if lejos <= CERCA {
            e.mensaje = Some(clave.0);
        }
        lejos <= CERCA
    }

    fn mensaje(&self) -> Option<usize> {
        self.0.borrow().mensaje
    }

    pub fn olvidar_mensaje(&self) {
        self.0.borrow_mut().mensaje = None;
    }

    fn seleccionar_mensaje(&self) -> bool {
        let mut e = self.0.borrow_mut();
        let Some(fila) = e.mensaje else { return false };
        let Some(ultima) = e.filas.get(&fila).and_then(|f| f.last()) else {
            return false;
        };
        let fin = Pos {
            fila,
            pieza: e.filas[&fila].len() - 1,
            byte: ultima.texto.len(),
        };
        let r = Pos {
            fila,
            pieza: 0,
            byte: 0,
        }..fin;
        e.ancla = Some(r.clone());
        e.rango = Some(r);
        e.unidad = Unidad::Caracter;
        true
    }

    fn texto(&self) -> Option<String> {
        let r = self.rango()?;
        Some(copiado(&self.0.borrow().filas, &r)).filter(|s| !s.is_empty())
    }
}

impl Estado {
    /// La pieza de la zona más próxima al punto y a qué distancia vertical está.
    fn cercana(&self, zona: usize, en: Point<Pixels>) -> Option<((usize, usize), Pixels)> {
        let zona = zona / ZONA * ZONA;
        let lejos = |v: Pixels, a: Pixels, b: Pixels| (a - v).max(v - b).max(px(0.));
        self.visibles
            .range((zona, 0)..(zona + ZONA, 0))
            .map(|(k, v)| {
                (
                    *k,
                    lejos(en.y, v.caja.top(), v.caja.bottom()),
                    lejos(en.x, v.caja.left(), v.caja.right()),
                )
            })
            .min_by(|a, b| {
                (a.1, a.2)
                    .partial_cmp(&(b.1, b.2))
                    .unwrap_or(Ordering::Equal)
            })
            .map(|(k, y, _)| (k, y))
    }

    fn unidad_en(&self, clave: (usize, usize), en: Point<Pixels>) -> Option<Range<Pos>> {
        let v = self.visibles.get(&clave)?;
        let texto = &self.filas.get(&clave.0)?.get(clave.1)?.texto;
        let cercano = self.unidad == Unidad::Caracter;
        let i = en_limite(texto, indice(v, en, cercano));
        let r = match self.unidad {
            Unidad::Caracter => i..i,
            Unidad::Palabra => palabra(texto, i),
            Unidad::Parrafo => parrafo(texto, i),
        };
        let pos = |byte| Pos {
            fila: clave.0,
            pieza: clave.1,
            byte,
        };
        Some(pos(r.start)..pos(r.end))
    }

    fn extender(&mut self, clave: (usize, usize), en: Point<Pixels>) {
        if let (Some(a), Some(c)) = (self.ancla.clone(), self.unidad_en(clave, en)) {
            self.rango = Some(a.start.min(c.start)..a.end.max(c.end));
        }
    }
}

/// `TextLayout` solo sabe el carácter que hay bajo el punto; para seleccionar
/// hace falta la separación más próxima.
fn indice(v: &Visible, en: Point<Pixels>, cercano: bool) -> usize {
    let real = v.trazo.bounds();
    if en.y < real.top() && v.caja.top() <= real.top() {
        return 0;
    }
    if en.y > real.bottom() && v.caja.bottom() >= real.bottom() {
        return v.trazo.len();
    }
    let en = point(
        en.x.clamp(v.caja.left(), v.caja.right().max(v.caja.left())),
        en.y.min(v.caja.bottom() - px(0.5)).max(v.caja.top()),
    );
    let alto = v.trazo.line_height();
    let mut origen = real.origin;
    let mut desde = 0;
    for l in v.trazo.line_layouts() {
        let bajo = origen.y + l.size(alto).height;
        if en.y < bajo {
            let p = en - origen;
            let r = if cercano {
                l.closest_index_for_position(p, alto)
            } else {
                l.index_for_position(p, alto)
            };
            let i = r.unwrap_or_else(|i| i);
            // GPUI da el final en cuanto el punto entra en el último carácter.
            if cercano && r == Ok(l.len()) {
                let x = |i| l.position_for_index(i, alto).map(|q| q.x);
                if let Ok(j) = l.index_for_position(p, alto)
                    && let (Some(a), Some(b)) = (x(j), x(i))
                    && p.x < (a + b) / 2.
                {
                    return desde + j;
                }
            }
            return desde + i;
        }
        origen.y = bajo;
        desde += l.len() + 1;
    }
    v.trazo.len()
}

fn en_limite(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn palabra(s: &str, i: usize) -> Range<usize> {
    s.split_word_bound_indices()
        .map(|(d, p)| d..d + p.len())
        .find(|r| r.contains(&i))
        .unwrap_or(i..i)
}

fn parrafo(s: &str, i: usize) -> Range<usize> {
    let ini = s[..i].rfind('\n').map_or(0, |p| p + 1);
    ini..s[i..].find('\n').map_or(s.len(), |p| i + p)
}

/// Parte de la pieza que cae dentro de la selección.
fn en_pieza(r: &Range<Pos>, fila: usize, pieza: usize, texto: &str) -> Option<Range<usize>> {
    let yo = (fila, pieza);
    let (a, b) = ((r.start.fila, r.start.pieza), (r.end.fila, r.end.pieza));
    if yo < a || yo > b {
        return None;
    }
    let ini = if yo == a { r.start.byte } else { 0 };
    let fin = if yo == b { r.end.byte } else { texto.len() };
    let (ini, fin) = (en_limite(texto, ini), en_limite(texto, fin));
    Some(ini..fin.max(ini))
}

fn copiado(filas: &BTreeMap<usize, Vec<Texto>>, r: &Range<Pos>) -> String {
    let mut s = String::new();
    let mut anterior = None;
    for (&f, piezas) in filas.range(r.start.fila..=r.end.fila) {
        for (n, p) in piezas.iter().enumerate() {
            let Some(x) = en_pieza(r, f, n, &p.texto) else {
                continue;
            };
            // Un extremo que solo roza la pieza no la incluye.
            let extremo =
                (f, n) == (r.start.fila, r.start.pieza) || (f, n) == (r.end.fila, r.end.pieza);
            if x.is_empty() && extremo && !p.texto.is_empty() {
                continue;
            }
            match anterior {
                None => {}
                Some(a) if a == f => s.push_str(p.antes),
                // Las filas de un documento no son mensajes sueltos.
                Some(_) if f / ZONA == DOCUMENTO / ZONA => s.push_str(p.antes),
                Some(_) => s.push_str(PARRAFO),
            }
            let sigue = (f, n) != (r.end.fila, r.end.pieza);
            if x.start == 0 && (anterior.is_some() || sigue) {
                s.push_str(&p.prefijo);
            }
            s.push_str(&p.texto[x]);
            anterior = Some(f);
        }
    }
    s
}

fn resaltar(
    tramos: Vec<(Range<usize>, HighlightStyle)>,
    sel: Option<Range<usize>>,
    fondo: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(sel) = sel else { return tramos };
    let mut r = Vec::with_capacity(tramos.len() + 3);
    let mut poner = |x: Range<usize>, h: HighlightStyle| {
        if x.start < x.end {
            r.push((x, h));
        }
    };
    let marca = |h: HighlightStyle| HighlightStyle {
        background_color: Some(fondo),
        ..h
    };
    // Hasta dónde está pintada ya la selección.
    let mut hecho = sel.start;
    for (x, h) in tramos {
        if hecho < sel.end && x.start > hecho {
            let hasta = x.start.min(sel.end);
            poner(hecho..hasta, marca(HighlightStyle::default()));
            hecho = hasta;
        }
        poner(x.start..x.end.min(sel.start), h);
        let dentro = x.start.max(sel.start)..x.end.min(sel.end);
        hecho = hecho.max(dentro.end.min(sel.end));
        poner(dentro, marca(h));
        poner(x.start.max(sel.end)..x.end, h);
    }
    poner(hecho..sel.end, marca(HighlightStyle::default()));
    r
}

// ---------------------------------------------------------------- ventana

impl Deck {
    /// Donde se puede empezar a seleccionar.
    pub fn zona_texto<E: InteractiveElement>(
        &self,
        e: E,
        zona: usize,
        cx: &mut Context<Self>,
    ) -> E {
        e.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |d, e: &MouseDownEvent, window, cx| {
                let textos = Textos::de(cx);
                if textos.pulsar(zona, e.position, e.click_count, e.modifiers.shift) {
                    d.empezar_seleccion(window, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |d, e: &MouseDownEvent, _, cx| d.menu_de_texto(zona, e.position, cx)),
        )
    }

    fn empezar_seleccion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Ctrl+C y Ctrl+A son acciones del campo: sin él enfocado no llegan.
        self.enfocar_mensaje(window, cx);
        cx.spawn_in(window, async move |deck, cx| {
            loop {
                cx.background_executor().timer(LATIDO).await;
                let sigue = deck.update_in(cx, |d, window, cx| d.seguir_arrastre(window, cx));
                if !sigue.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn enfocar_mensaje(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.actual() {
            let campo = p.campo.clone();
            campo.update(cx, |c, cx| c.sin_seleccion(cx));
            window.focus(&campo.focus_handle(cx), cx);
        }
    }

    /// Con el puntero fuera del chat, la lista avanza sola.
    fn seguir_arrastre(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let textos = Textos::de(cx);
        if !textos.arrastrando() {
            return false;
        }
        let en_chat = textos
            .0
            .borrow()
            .ancla
            .as_ref()
            .is_some_and(|a| a.start.fila < ZONA);
        let en = window.mouse_position();
        if let (true, Some(p)) = (en_chat, self.actual()) {
            let v = p.lista.viewport_bounds();
            let paso = if en.y < v.top() {
                en.y - v.top()
            } else {
                (en.y - v.bottom()).max(px(0.))
            };
            if paso != px(0.) {
                p.lista.scroll_by((paso * 0.4).clamp(px(-60.), px(60.)));
                textos.mover(en);
                cx.notify();
            }
        }
        true
    }

    /// Escuchas de la raíz: el arrastre sigue fuera de la zona donde empezó.
    pub fn escuchar_seleccion(&self, d: Div, cx: &mut Context<Self>) -> Div {
        d.capture_any_mouse_down(cx.listener(|d, e: &MouseDownEvent, _, cx| {
            let textos = Textos::de(cx);
            textos.gesto_nuevo();
            // Un menú abierto puede ser el que va a copiarla.
            if e.button == MouseButton::Left && !e.modifiers.shift && d.menu.is_none() {
                let habia = textos.hay();
                textos.soltar_seleccion();
                if habia {
                    cx.notify();
                }
            }
        }))
        .on_mouse_move(cx.listener(|_, e: &MouseMoveEvent, _, cx| {
            let textos = Textos::de(cx);
            if e.pressed_button != Some(MouseButton::Left) {
                textos.soltar();
            } else if textos.mover(e.position) {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| Textos::de(cx).soltar()),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| Textos::de(cx).soltar()),
        )
        .capture_action(cx.listener(|d, _: &campo::Copiar, window, cx| {
            if d.manda_el_chat(window, cx) && d.copiar_seleccion(cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|d, _: &campo::SeleccionarTodo, window, cx| {
            if d.manda_el_chat(window, cx) && Textos::de(cx).seleccionar_mensaje() {
                cx.stop_propagation();
                cx.notify();
            }
        }))
    }

    /// El teclado es del campo del mensaje y ahí no hay nada seleccionado.
    fn manda_el_chat(&self, window: &Window, cx: &App) -> bool {
        self.actual().is_some_and(|p| {
            p.campo.focus_handle(cx).is_focused(window) && !p.campo.read(cx).hay_seleccion()
        })
    }

    fn copiar_seleccion(&mut self, cx: &mut Context<Self>) -> bool {
        let textos = Textos::de(cx);
        let Some(r) = textos.rango() else {
            return false;
        };
        if r.start.fila / ZONA == DOCUMENTO / ZONA {
            if let Some(d) = self.actual().and_then(Pestana::documento_activo) {
                d.update(cx, |d, cx| d.copiar(cx));
            }
        } else if r.start.fila < ZONA {
            textos.0.borrow_mut().por_copiar = true;
            cx.notify();
        } else if let Some(s) = textos.texto() {
            al_portapapeles("seleccion", s, cx);
        }
        true
    }

    /// La lista solo construye lo que se ve, así que para copiar el chat hay que
    /// construir el resto. Solo dentro de `render`: fuera de un cuadro, GPUI no
    /// libera los elementos.
    pub fn copiar_pendiente(&mut self, cx: &mut Context<Self>) {
        let textos = Textos::de(cx);
        if !std::mem::take(&mut textos.0.borrow_mut().por_copiar) {
            return;
        }
        let Some(r) = textos.rango() else { return };
        for i in r.start.fila..=r.end.fila {
            let _ = self.fila_chat(i, cx);
        }
        if let Some(s) = textos.texto() {
            cx.defer(move |cx| al_portapapeles("seleccion", s, cx));
        }
    }

    pub fn menu_de_texto(&mut self, zona: usize, en: Point<Pixels>, cx: &mut Context<Self>) {
        let textos = Textos::de(cx);
        if textos.apuntar(zona, en) || textos.hay() {
            self.menu = Some(Menu::Texto(en));
            cx.notify();
        }
    }

    pub fn menu_texto(&self, t: &Tema, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Menu::Texto(en)) = self.menu else {
            return None;
        };
        let textos = Textos::de(cx);
        let hover = t.hover;
        let fila = |id: &'static str, nombre: &'static str, tecla: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .px(px(10.))
                .rounded(radio::CONTROL)
                .child(nombre)
                .child(div().text_size(px(11.)).text_color(t.texto_2).child(tecla))
        };
        let copia = fila("t-copiar", "Copiar", "Ctrl C");
        let copia = if textos.hay() {
            copia
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|d, _, _, cx| {
                    d.menu = None;
                    d.copiar_seleccion(cx);
                    cx.notify();
                }))
        } else {
            copia.text_color(t.texto_3)
        };
        let menu = div()
            .occlude()
            .w(px(260.))
            .p(px(4.))
            .rounded(radio::TARJETA)
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .shadow_lg()
            .child(copia)
            .when_some(textos.mensaje(), |d, m| {
                let documento = m / ZONA == DOCUMENTO / ZONA;
                let nombre = match documento {
                    true => "Seleccionar todo",
                    false => "Seleccionar todo el mensaje",
                };
                d.child(
                    fila("t-todo", nombre, "Ctrl A")
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |d, _, window, cx| {
                            d.menu = None;
                            if let (true, Some(x)) =
                                (documento, d.actual().and_then(Pestana::documento_activo))
                            {
                                return x.update(cx, |x, cx| x.seleccionar_todo(window, cx));
                            }
                            d.enfocar_mensaje(window, cx);
                            Textos::de(cx).seleccionar_mensaje();
                            cx.notify();
                        })),
                )
            });
        Some(
            deferred(anchored().position(en).snap_to_window().child(menu))
                .with_priority(2)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;
    // `gpui::*` trae su propia macro `test`.
    use core::prelude::v1::test;

    const MD: &str = "# Título\n\nHola **ñandú** y `código` con [enlace](https://x.y).\n\n\
        - uno\n- dos\n  - tres\n\n1. a\n2. b\n\n> cita\n\n\
        ```rust\nfn a() {\n    \"é\";\n\n}\n```\n\n|x|y|\n|-|-|\n|1|2|\n";

    enum F {
        Mio(&'static str),
        Suyo(&'static str),
        Salida(&'static str),
    }

    /// Lo mismo que hace la ventana, sin sesión ni portapapeles.
    struct Prueba(Vec<F>);

    impl Render for Prueba {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let t = Tema::claro();
            Textos::de(cx).cuadro("p");
            div()
                .size_full()
                .text_size(px(14.))
                .line_height(px(20.))
                .capture_any_mouse_down(cx.listener(|_, e: &MouseDownEvent, _, cx| {
                    Textos::de(cx).gesto_nuevo();
                    if !e.modifiers.shift {
                        Textos::de(cx).soltar_seleccion();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, e: &MouseDownEvent, _, cx| {
                        Textos::de(cx).pulsar(CHAT, e.position, e.click_count, e.modifiers.shift);
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|_, e: &MouseMoveEvent, _, cx| {
                    Textos::de(cx).mover(e.position);
                    cx.notify();
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| Textos::de(cx).soltar()),
                )
                .children(self.0.iter().enumerate().map(|(i, f)| {
                    empezar(CHAT + i, cx);
                    let d = match f {
                        F::Mio(s) => pieza(*s).pintar(&t, cx),
                        F::Suyo(s) => markdown::pintar(
                            &format!("md-{i}"),
                            &markdown::interpretar(s),
                            &WeakEntity::new_invalid(),
                            &t,
                            cx,
                        ),
                        F::Salida(s) => pieza(*s).oscura().pintar(&t, cx),
                    };
                    acabar(cx);
                    d.mb(px(30.))
                }))
        }
    }

    struct Banco<'a> {
        textos: Textos,
        cx: &'a mut VisualTestContext,
    }

    fn montar(cx: &mut TestAppContext, filas: Vec<F>) -> Banco<'_> {
        let textos = Textos::default();
        cx.update(|cx| {
            cx.set_global(Tema::claro());
            cx.set_global(textos.clone());
        });
        let (_, cx) = cx.add_window_view(|_, _| Prueba(filas));
        cx.simulate_resize(size(px(900.), px(1600.)));
        cx.run_until_parked();
        Banco { textos, cx }
    }

    impl Banco<'_> {
        /// Punto dentro del carácter donde empieza `busca`.
        fn punto(&self, fila: usize, busca: &str) -> Point<Pixels> {
            let e = self.textos.0.borrow();
            let (n, i) = e.filas[&fila]
                .iter()
                .enumerate()
                .find_map(|(n, p)| Some((n, p.texto.find(busca)?)))
                .unwrap();
            let p = e.visibles[&(fila, n)].trazo.position_for_index(i).unwrap();
            p + point(px(1.), px(8.))
        }

        fn bajar(&mut self, en: Point<Pixels>, clics: usize, shift: bool) {
            self.cx.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: en,
                modifiers: Modifiers {
                    shift,
                    ..Default::default()
                },
                click_count: clics,
                first_mouse: false,
            });
        }

        fn soltar(&mut self, en: Point<Pixels>) {
            self.cx
                .simulate_mouse_up(en, MouseButton::Left, Modifiers::default());
        }

        fn arrastrar(&mut self, a: Point<Pixels>, b: Point<Pixels>) -> String {
            self.bajar(a, 1, false);
            self.cx
                .simulate_mouse_move(b, MouseButton::Left, Modifiers::default());
            self.soltar(b);
            self.copia()
        }

        fn copia(&self) -> String {
            self.textos.texto().unwrap_or_default()
        }
    }

    #[test]
    fn todo_el_markdown_se_copia_como_se_ve() {
        let mut cx = TestAppContext::single();
        let mut b = montar(&mut cx, vec![F::Suyo(MD)]);
        let en = b.punto(0, "Hola");
        b.bajar(en, 1, false);
        b.soltar(en);
        assert_eq!(b.copia(), "");
        assert!(b.textos.seleccionar_mensaje());
        assert_eq!(
            b.copia(),
            "Título\n\nHola ñandú y código con enlace.\n\n• uno\n• dos\n  • tres\n1. a\n2. b\n\n\
             cita\n\nfn a() {\n    \"é\";\n\n}\n\nx\ty\n1\t2"
        );
    }

    #[test]
    fn arrastrar_dentro_y_entre_mensajes_en_los_dos_sentidos() {
        let mut cx = TestAppContext::single();
        let mut b = montar(
            &mut cx,
            vec![
                F::Mio("haz esto\ny aquello"),
                F::Suyo("Vale, **voy**.\n\n- uno\n- dos"),
                F::Salida("salida 1\nsalida 2"),
            ],
        );
        let (esto, voy) = (b.punto(0, "esto"), b.punto(1, "voy"));
        let (dos, salida) = (b.punto(1, "dos"), b.punto(2, "2"));
        assert_eq!(b.arrastrar(esto, voy), "esto\ny aquello\n\nVale, ");
        assert_eq!(b.arrastrar(voy, esto), "esto\ny aquello\n\nVale, ");
        assert_eq!(
            b.arrastrar(voy, salida),
            "voy.\n\n• uno\n• dos\n\nsalida 1\nsalida "
        );
        // Mayús+clic mueve el extremo y deja el ancla.
        b.arrastrar(esto, voy);
        b.bajar(dos, 1, true);
        b.soltar(dos);
        assert_eq!(b.copia(), "esto\ny aquello\n\nVale, voy.\n\n• uno");
        // Otro clic la quita.
        b.bajar(voy, 1, false);
        b.soltar(voy);
        assert_eq!(b.copia(), "");
    }

    #[test]
    fn doble_clic_palabra_y_triple_parrafo() {
        let mut cx = TestAppContext::single();
        let mut b = montar(
            &mut cx,
            vec![
                F::Suyo("Hola ñandú, sí.\n\n```\nlet a = 1;\nlet b = 2;\n```"),
                F::Mio("fin"),
            ],
        );
        let (n, l) = (b.punto(0, "ndú"), b.punto(0, "= 1"));
        b.bajar(n, 2, false);
        assert_eq!(b.copia(), "ñandú");
        // Seguir arrastrando añade palabras enteras.
        let si = b.punto(0, "sí");
        b.cx.simulate_mouse_move(si, MouseButton::Left, Modifiers::default());
        b.soltar(si);
        assert_eq!(b.copia(), "ñandú, sí");
        b.bajar(n, 3, false);
        b.soltar(n);
        assert_eq!(b.copia(), "Hola ñandú, sí.");
        b.bajar(l, 3, false);
        b.soltar(l);
        assert_eq!(b.copia(), "let a = 1;");
    }

    #[test]
    fn un_clic_abre_el_enlace_y_un_arrastre_no() {
        let mut cx = TestAppContext::single();
        let mut b = montar(
            &mut cx,
            vec![F::Suyo("ve a [este enlace](https://x.y/z) ya")],
        );
        let (ini, fin) = (b.punto(0, "este"), b.punto(0, "nlace"));
        assert_eq!(b.arrastrar(ini, fin), "este e");
        assert_eq!(b.cx.opened_url(), None);
        // Un temblor de la mano sigue siendo un clic.
        b.bajar(ini, 1, false);
        let cerca = ini + point(px(2.), px(1.));
        b.cx.simulate_mouse_move(cerca, MouseButton::Left, Modifiers::default());
        b.soltar(cerca);
        assert_eq!(b.copia(), "");
        assert_eq!(b.cx.opened_url().as_deref(), Some("https://x.y/z"));
    }

    #[test]
    fn otra_conversacion_o_filas_cambiadas_sueltan_la_seleccion() {
        let mut cx = TestAppContext::single();
        let mut b = montar(&mut cx, vec![F::Mio("uno"), F::Mio("dos")]);
        let (uno, dos) = (b.punto(0, "uno"), b.punto(1, "s"));
        assert_eq!(b.arrastrar(uno, dos), "uno\n\ndo");
        b.textos.cambiaron(CHAT, 2);
        b.textos.cambiaron(DETALLE, 0);
        assert!(b.textos.hay());
        b.textos.cambiaron(CHAT, 1);
        assert!(!b.textos.hay());
        b.arrastrar(uno, dos);
        b.textos.cuadro("otra");
        assert!(!b.textos.hay());
    }

    /// El desplazamiento puede dejar a la vista menos de medio píxel de un texto.
    #[test]
    fn una_rendija_de_texto_no_rompe_el_arrastre() {
        let mut cx = TestAppContext::single();
        let mut b = montar(&mut cx, vec![F::Mio("una línea"), F::Mio("otra")]);
        let en = b.punto(0, "línea");
        for alto in [0.01, 0.3, 0.5, 0.7] {
            b.cx.update(|window, _| window.refresh());
            b.cx.run_until_parked();
            b.bajar(en, 1, false);
            let mut e = b.textos.0.borrow_mut();
            e.visibles.retain(|k, _| k.0 == 0);
            e.visibles.get_mut(&(0, 0)).unwrap().caja.size.height = px(alto);
            drop(e);
            assert!(b.textos.mover(en + point(px(20.), px(-40.))));
            assert!(b.textos.mover(en + point(px(30.), px(300.))));
        }
    }

    #[test]
    fn el_resaltado_no_se_solapa_ni_pierde_estilo() {
        let h = |c: u32| HighlightStyle {
            color: Some(rgb(c).into()),
            ..Default::default()
        };
        let r = resaltar(vec![(2..6, h(1)), (8..12, h(2))], Some(4..10), black());
        let rangos: Vec<_> = r
            .iter()
            .map(|(r, x)| (r.clone(), x.background_color.is_some(), x.color.is_some()))
            .collect();
        assert_eq!(
            rangos,
            [
                (2..4, false, true),
                (4..6, true, true),
                (6..8, true, false),
                (8..10, true, true),
                (10..12, false, true),
            ]
        );
        assert_eq!(resaltar(vec![(5..6, h(1))], Some(0..3), black()).len(), 2);
        assert_eq!(resaltar(vec![(0..9, h(1))], Some(3..5), black()).len(), 3);
        assert_eq!(resaltar(vec![(0..2, h(1))], Some(3..5), black()).len(), 2);
    }
}
