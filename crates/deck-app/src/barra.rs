//! Barras de desplazamiento: las pinta gpui-base; aquí está lo que necesita
//! para las listas de alto desconocido y para envolver cualquier panel.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::*;
use gpui_base::{
    Scrollbar, ScrollbarAxis, ScrollbarHandle, ScrollbarMode, ScrollbarMotion, ScrollbarStyles,
    ScrollbarTheme,
};

use crate::tema::Tema;

/// Sin uso vuelve a quedarse tenue.
const REPOSO: Duration = Duration::from_millis(1500);
/// Menos que lo que las listas miden por encima de lo visible: con filas sin
/// medir de por medio, un salto mayor se las comería.
const PASO: Pixels = px(360.);

pub fn tema(t: &Tema) -> ScrollbarTheme {
    let fuerte = Hsla::from(t.texto_2).opacity(0.75);
    ScrollbarTheme::new()
        .with_mode(ScrollbarMode::Always)
        .with_motion(ScrollbarMotion::default().with_expand(Duration::from_millis(120)))
        .with_styles(
            ScrollbarStyles::default()
                .track(|s| s.width(px(14.)))
                .thumb(|s| {
                    s.bg(Hsla::from(t.texto_3).opacity(0.45))
                        .width(px(5.))
                        .inset(px(3.))
                        .radius(px(3.))
                        .min_length(px(32.))
                })
                .thumb_hover(|s| s.bg(fuerte).width(px(9.)).inset(px(3.)).radius(px(5.)))
                .thumb_active(|s| s.bg(fuerte).width(px(9.)).inset(px(3.)).radius(px(5.))),
        )
}

// ------------------------------------------------------------------ cálculo

/// Alto aproximado de un texto, sin maquetarlo.
pub fn alto_de(texto: &str) -> f32 {
    let lineas: usize = texto.lines().map(|l| 1 + l.len() / 95).sum();
    24. + 22. * lineas as f32
}

/// Alto estimado de las filas, acumulado. No se corrige con el medido: si lo
/// hiciera, el pulgar saltaría cada vez que se midiera una fila.
#[derive(Clone, Debug)]
pub struct Pesos(Vec<f32>);

impl Default for Pesos {
    fn default() -> Self {
        Pesos(vec![0.])
    }
}

impl Pesos {
    pub fn de(altos: impl IntoIterator<Item = f32>) -> Self {
        let mut p = Pesos::default();
        altos.into_iter().for_each(|x| p.poner(x));
        p
    }

    pub fn poner(&mut self, alto: f32) {
        self.0.push(self.total() + alto.max(1.));
    }

    pub fn recortar(&mut self, filas: usize) {
        self.0.truncate(filas + 1);
    }

    fn filas(&self) -> usize {
        self.0.len() - 1
    }

    fn total(&self) -> f32 {
        self.0.last().copied().unwrap_or(0.)
    }

    /// `parte`: cuánto de la fila, de 0 a 1.
    fn hasta(&self, fila: usize, parte: f32) -> f32 {
        let n = self.filas();
        if fila >= n {
            return self.total();
        }
        self.0[fila] + (self.0[fila + 1] - self.0[fila]) * parte.clamp(0., 1.)
    }

    /// Dónde empieza una fila, de 0 a 1.
    pub fn marca(&self, fila: usize) -> f32 {
        self.hasta(fila, 0.) / self.total().max(1.)
    }

    /// Cuánto se ha bajado: 0 con el principio arriba del todo y 1 con el
    /// final abajo del todo.
    fn avance(&self, arriba: (usize, f32), abajo: (usize, f32)) -> f32 {
        let a = self.hasta(arriba.0, arriba.1);
        let queda = (self.total() - self.hasta(abajo.0, abajo.1)).max(0.);
        if a + queda <= 0. { 0. } else { a / (a + queda) }
    }

    /// Al revés que `avance`: la fila que debe quedar arriba y por dónde.
    fn destino(&self, avance: f32, visible: f32) -> (usize, f32) {
        let y = avance.clamp(0., 1.) * (self.total() - visible).max(0.);
        let fila = self.0.partition_point(|x| *x <= y).max(1) - 1;
        if fila >= self.filas() {
            return (self.filas(), 0.);
        }
        let alto = self.0[fila + 1] - self.0[fila];
        (fila, (y - self.0[fila]) / alto)
    }
}

/// El desplazamiento de una lista virtualizada, para su barra.
#[derive(Clone)]
pub struct Carril(Rc<Interior>);

struct Interior {
    lista: ListState,
    pesos: RefCell<Pesos>,
    /// Lo que pide el arrastre, para que el pulgar no se separe del puntero.
    pedido: Cell<Option<f32>>,
    arrastrando: Cell<bool>,
    /// Al llegar abajo sigue lo nuevo.
    sigue: bool,
}

impl Carril {
    pub fn nuevo(lista: &ListState, sigue: bool) -> Self {
        Carril(Rc::new(Interior {
            lista: lista.clone(),
            pesos: RefCell::default(),
            pedido: Cell::new(None),
            arrastrando: Cell::new(false),
            sigue,
        }))
    }

    pub fn pesos(&self) -> std::cell::RefMut<'_, Pesos> {
        self.0.pesos.borrow_mut()
    }

    /// De arriba abajo, lo que se ve: fila y parte de ella. `None` al final
    /// del todo, donde la lista no dice qué fila queda arriba.
    fn visto(&self) -> Option<((usize, f32), (usize, f32))> {
        let l = &self.0.lista;
        let n = l.item_count();
        let v = l.viewport_bounds();
        let arriba = l.logical_scroll_top();
        if arriba.item_ix >= n {
            return None;
        }
        let parte = |y: Pixels, b: Bounds<Pixels>| {
            f32::from(y - b.top()) / f32::from(b.size.height).max(1.)
        };
        let primera = l.bounds_for_item(arriba.item_ix).map_or(0., |b| {
            f32::from(arriba.offset_in_item) / f32::from(b.size.height).max(1.)
        });
        let mut abajo = (arriba.item_ix, primera);
        for i in arriba.item_ix..n {
            let Some(b) = l.bounds_for_item(i) else { break };
            if b.bottom() > v.bottom() {
                abajo = (i, parte(v.bottom(), b));
                break;
            }
            abajo = (i, 1.);
        }
        Some(((arriba.item_ix, primera), abajo))
    }

    fn avance(&self) -> f32 {
        if let Some(f) = self.0.pedido.get() {
            return f;
        }
        let l = &self.0.lista;
        if l.is_following_tail() || l.is_scrolled_to_end() == Some(true) {
            return 1.;
        }
        self.visto()
            .map_or(1., |(a, b)| self.0.pesos.borrow().avance(a, b))
    }

    fn sobra(&self) -> f32 {
        f32::from(self.content_size().height - self.viewport_bounds().size.height)
    }

    fn ir_a(&self, avance: f32) {
        let l = &self.0.lista;
        if avance >= 0.999 {
            if self.0.sigue {
                l.set_follow_mode(FollowMode::Tail);
            }
            return l.scroll_to_end();
        }
        let p = self.0.pesos.borrow();
        let visible = f32::from(l.viewport_bounds().size.height);
        let (fila, parte) = p.destino(avance, visible);
        let alto = l
            .bounds_for_item(fila)
            .map_or(p.hasta(fila, 1.) - p.hasta(fila, 0.), |b| {
                f32::from(b.size.height)
            });
        l.scroll_to(ListOffset {
            item_ix: fila,
            offset_in_item: px(parte * alto),
        });
    }
}

impl ScrollbarHandle for Carril {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.lista.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        point(px(0.), px(-self.avance() * self.sobra()))
    }

    fn set_offset(&self, o: Point<Pixels>) {
        let sobra = self.sobra();
        if sobra <= 0. {
            return;
        }
        let avance = (f32::from(-o.y) / sobra).clamp(0., 1.);
        if self.0.arrastrando.get() {
            self.0.pedido.set(Some(avance));
        }
        self.ir_a(avance);
    }

    fn content_size(&self) -> Size<Pixels> {
        let v = self.viewport_bounds().size;
        // Lo medido basta para saber si cabe todo: si cabe, está todo medido.
        if self.0.lista.max_offset_for_scrollbar().y <= px(0.) {
            return v;
        }
        let total = px(self.0.pesos.borrow().total());
        size(v.width, total.max(v.height * 1.1))
    }

    fn start_drag(&self) {
        self.0.arrastrando.set(true);
    }

    fn end_drag(&self) {
        self.0.arrastrando.set(false);
        self.0.pedido.set(None);
    }
}

/// Desplaza una lista sin saltarse las filas que aún no se han medido.
pub fn avanzar(l: &ListState, cuanto: Pixels, window: &mut Window) {
    let resto = dar_paso(l, cuanto);
    window.refresh();
    if resto != px(0.) {
        let l = l.clone();
        // Lo que se pide para el siguiente cuadro corre antes de pintarlo, y
        // las filas se miden al pintar: hay que esperar a otro más.
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, _| avanzar(&l, resto, window))
        });
    }
}

/// Devuelve lo que queda por desplazar.
fn dar_paso(l: &ListState, cuanto: Pixels) -> Pixels {
    if cuanto < px(0.) {
        l.pause_following_tail();
    }
    let paso = cuanto.clamp(-PASO, PASO);
    l.scroll_by(paso);
    cuanto - paso
}

/// Una página, con algo de la anterior a la vista.
pub fn pagina(l: &ListState, hacia: f32, window: &mut Window) {
    let alto = l.viewport_bounds().size.height;
    avanzar(l, (alto - px(40.)).max(px(40.)) * hacia, window);
}

// ------------------------------------------------------------------ elemento

/// Posición en el carril, de 0 a 1.
pub type Marca = (f32, Hsla);

enum Mango<H> {
    DeFuera(H),
    /// Se crea con el elemento y dura lo que él.
    Propio(fn() -> H),
}

impl<H: Clone> Mango<H> {
    fn obtener(&self) -> H {
        match self {
            Mango::DeFuera(h) => h.clone(),
            Mango::Propio(f) => f(),
        }
    }
}

type Construir<H> = Box<dyn FnOnce(&H) -> AnyElement>;

/// Un elemento que se desplaza, con su barra encima. Ocupa lo mismo que él.
pub struct ConBarra<H> {
    id: ElementId,
    construir: Option<Construir<H>>,
    mango: Mango<H>,
    ejes: ScrollbarAxis,
    marcas: Vec<Marca>,
}

pub fn con_barra<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    mango: H,
    elemento: impl IntoElement,
) -> ConBarra<H> {
    let elemento = elemento.into_any_element();
    ConBarra {
        id: id.into(),
        construir: Some(Box::new(|_| elemento)),
        mango: Mango::DeFuera(mango),
        ejes: ScrollbarAxis::Vertical,
        marcas: Vec::new(),
    }
}

/// Para una lista uniforme que no necesita que la muevan desde fuera.
pub fn lista_con_barra(
    id: impl Into<ElementId>,
    construir: impl FnOnce(&UniformListScrollHandle) -> AnyElement + 'static,
) -> ConBarra<UniformListScrollHandle> {
    ConBarra {
        id: id.into(),
        construir: Some(Box::new(construir)),
        mango: Mango::Propio(UniformListScrollHandle::new),
        ejes: ScrollbarAxis::Both,
        marcas: Vec::new(),
    }
}

pub trait Desplazable {
    /// Va al final de la cadena, tras `overflow_y_scroll`.
    fn con_barra(self) -> ConBarra<ScrollHandle>;
}

impl Desplazable for Stateful<Div> {
    fn con_barra(self) -> ConBarra<ScrollHandle> {
        ConBarra {
            id: Element::id(&self).unwrap_or_else(|| "barra".into()),
            construir: Some(Box::new(|h| self.track_scroll(h).into_any_element())),
            mango: Mango::Propio(ScrollHandle::new),
            ejes: ScrollbarAxis::Vertical,
            marcas: Vec::new(),
        }
    }
}

impl<H> ConBarra<H> {
    pub fn en_los_dos_ejes(mut self) -> Self {
        self.ejes = ScrollbarAxis::Both;
        self
    }

    pub fn marcas(mut self, marcas: Vec<Marca>) -> Self {
        self.marcas = marcas;
        self
    }
}

/// Dónde estaba y cuándo se movió.
type Movido = Rc<Cell<(Option<Point<Pixels>>, Option<Instant>)>>;

impl<H: ScrollbarHandle + Clone> Element for ConBarra<H> {
    type RequestLayoutState = (AnyElement, H, Movido);
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mango = &self.mango;
        let estado = |s: Option<(H, Movido)>| {
            let (h, movido) = s.unwrap_or_else(|| (mango.obtener(), Movido::default()));
            // El de fuera manda: el mismo sitio puede pasar a enseñar otra lista.
            match mango {
                Mango::DeFuera(h) => (h.clone(), movido),
                Mango::Propio(_) => (h, movido),
            }
        };
        let (mango, movido) = match id {
            Some(id) => window.with_element_state(id, |s, _| {
                let s = estado(s);
                (s.clone(), s)
            }),
            None => estado(None),
        };
        let mut dentro = match self.construir.take() {
            Some(f) => f(&mango),
            None => Empty.into_any_element(),
        };
        let l = dentro.request_layout(window, cx);
        (l, (dentro, mango, movido))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (dentro, mango, movido): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        dentro.prepaint(window, cx);
        let (antes, mut cuando) = movido.get();
        let ahora = mango.offset();
        if antes.is_some_and(|a| a != ahora) {
            cuando = Some(Instant::now());
            let vista = window.current_view();
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor().timer(REPOSO).await;
                    cx.update(|_, cx| cx.notify(vista)).ok();
                })
                .detach();
        }
        movido.set((Some(ahora), cuando));
        let usada = cuando.is_some_and(|c| c.elapsed() < REPOSO);
        let fuerte = Hsla::from(cx.global::<Tema>().texto_2).opacity(0.6);
        let mut b = Scrollbar::new(mango).axis(self.ejes);
        if usada {
            b = b.styles(|s| s.thumb(|p| p.bg(fuerte)));
        }
        let mut b = b.into_any_element();
        b.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
        Some(b)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (dentro, mango, _): &mut Self::RequestLayoutState,
        barra: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        dentro.paint(window, cx);
        if mango.content_size().height > mango.viewport_bounds().size.height {
            let mut ultima = px(-10.);
            for (donde, color) in &self.marcas {
                let y = bounds.size.height * *donde;
                // Más juntas serían una mancha.
                if y - ultima < px(4.) {
                    continue;
                }
                ultima = y;
                let o = bounds.top_right() + point(px(-11.), y);
                window.paint_quad(fill(Bounds::new(o, size(px(9.), px(2.))), *color));
            }
        }
        if let Some(b) = barra {
            b.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn avance_y_destino_son_inversos() {
        let p = Pesos::de((0..200).map(|i| 30. + (i % 7) as f32 * 40.));
        for paso in 0..=100 {
            let f = paso as f32 / 100.;
            let (fila, parte) = p.destino(f, 600.);
            let y = p.hasta(fila, parte);
            let abajo = p.destino((y + 600.) / p.total(), 0.);
            let r = p.avance((fila, parte), abajo);
            assert!((r - f).abs() < 1e-3, "{f} {r}");
        }
        assert_eq!(p.avance((0, 0.), (5, 0.5)), 0.);
        assert_eq!(p.avance((190, 0.2), (199, 1.)), 1.);
        // Todo a la vista.
        assert_eq!(p.avance((0, 0.), (199, 1.)), 0.);
        assert_eq!(Pesos::default().destino(0.5, 600.), (0, 0.));
    }

    #[test]
    fn los_pesos_se_rehacen_desde_una_fila() {
        let mut p = Pesos::de([10., 20., 30.]);
        p.recortar(1);
        p.poner(5.);
        assert_eq!((p.filas(), p.total()), (2, 15.));
        assert_eq!(p.marca(1), 10. / 15.);
        assert_eq!(p.hasta(9, 0.), 15.);
    }

    const ALTOS: [f32; 4] = [40., 300., 90., 700.];

    struct Lista(ListState, Carril);

    impl Render for Lista {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let l = list(self.0.clone(), |i, _, _| {
                div().h(px(ALTOS[i % 4])).into_any_element()
            });
            div()
                .size_full()
                .child(con_barra("l", self.1.clone(), l.size_full()).size())
        }
    }

    impl<H: ScrollbarHandle + Clone> ConBarra<H> {
        fn size(self) -> Div {
            div().size_full().child(self)
        }
    }

    /// Las estimaciones no aciertan: todas las filas pesan lo mismo.
    fn montar(cx: &mut TestAppContext, n: usize) -> (ListState, Carril, &mut VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(Tema::claro());
            gpui_base::init(cx);
            crate::edicion::vestir(&Tema::claro(), cx);
        });
        let l = ListState::new(n, ListAlignment::Top, px(400.));
        l.set_follow_mode(FollowMode::Tail);
        let c = Carril::nuevo(&l, true);
        *c.pesos() = Pesos::de((0..n).map(|_| 100.));
        let (l2, c2) = (l.clone(), c.clone());
        let (_, v) = cx.add_window_view(|_, _| Lista(l2, c2));
        v.simulate_resize(size(px(500.), px(600.)));
        v.run_until_parked();
        (l, c, v)
    }

    #[test]
    fn el_raton_mueve_la_lista_y_el_pulgar_lo_sigue() {
        let mut cx = TestAppContext::single();
        let (l, c, v) = montar(&mut cx, 200);
        assert!(l.is_following_tail());
        assert_eq!(c.avance(), 1.);

        // Un clic en el carril salta ahí.
        let m = Modifiers::default();
        v.simulate_click(point(px(493.), px(300.)), m);
        v.run_until_parked();
        assert!(!l.is_following_tail());
        let fila = l.logical_scroll_top().item_ix;
        assert!((90..110).contains(&fila), "{fila}");
        assert!((c.avance() - 0.5).abs() < 0.03, "{}", c.avance());

        // El pulgar se agarra donde se ve y no se separa del puntero.
        let en = |y: f32| point(px(493.), px(y));
        v.simulate_mouse_down(en(300.), MouseButton::Left, m);
        for y in [310., 330., 400., 450.] {
            v.simulate_mouse_move(en(y), MouseButton::Left, m);
            v.run_until_parked();
        }
        assert!((c.avance() - 0.76).abs() < 0.03, "{}", c.avance());
        let fila = l.logical_scroll_top().item_ix;
        assert!((140..160).contains(&fila), "{fila}");
        v.simulate_mouse_move(en(599.), MouseButton::Left, m);
        v.simulate_mouse_up(en(599.), MouseButton::Left, m);
        v.run_until_parked();
        assert!(l.is_following_tail());
        assert_eq!(c.avance(), 1.);
    }

    #[test]
    fn la_rueda_y_el_teclado_no_hacen_saltar_el_pulgar() {
        let mut cx = TestAppContext::single();
        let (l, c, v) = montar(&mut cx, 200);
        l.scroll_to(ListOffset {
            item_ix: 100,
            offset_in_item: px(0.),
        });
        v.update(|w, _| w.refresh());
        v.run_until_parked();
        let mut antes = c.avance();
        for _ in 0..60 {
            v.update(|w, _| avanzar(&l, px(-100.), w));
            v.run_until_parked();
            let ahora = c.avance();
            assert!(ahora <= antes && antes - ahora < 0.02, "{antes} {ahora}");
            antes = ahora;
        }
        assert!(antes < 0.45);
    }

    #[test]
    fn subir_una_pagina_desde_el_final_no_se_salta_filas() {
        let mut cx = TestAppContext::single();
        let (l, _, v) = montar(&mut cx, 200);
        let mover = |v: &mut VisualTestContext, mut queda: Pixels| {
            while queda != px(0.) {
                queda = dar_paso(&l, queda);
                v.update(|w, cx| {
                    w.refresh();
                    w.draw(cx).clear(cx)
                });
            }
        };
        mover(v, px(-560.));
        // Las cuatro últimas suman 1130: se ven de 530 a 1130 y se sube 560.
        let o = l.logical_scroll_top();
        assert_eq!((o.item_ix, o.offset_in_item), (195, px(670.)));
        // Mucho más arriba, con filas que nunca se habían medido.
        mover(v, px(-1130. * 10.));
        let o = l.logical_scroll_top();
        assert_eq!((o.item_ix, o.offset_in_item), (155, px(670.)));
        mover(v, px(1130. * 11.));
        assert!(l.is_following_tail());
    }

    struct Panel(Rc<Cell<Bounds<Pixels>>>);

    impl Render for Panel {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let donde = self.0.clone();
            div().size_full().flex().flex_col().child(
                div()
                    .id("panel")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .child(
                        div().h(px(1000.)).child(
                            canvas(move |b, _, _| donde.set(b), |_, _, _, _| {}).size_full(),
                        ),
                    )
                    .con_barra(),
            )
        }
    }

    #[test]
    fn un_panel_cualquiera_recuerda_donde_estaba() {
        let mut cx = TestAppContext::single();
        montar(&mut cx, 1);
        let donde = Rc::new(Cell::new(Bounds::default()));
        let d = donde.clone();
        let (_, v) = cx.add_window_view(|_, _| Panel(d));
        v.simulate_resize(size(px(500.), px(600.)));
        v.run_until_parked();
        assert_eq!(donde.get().top(), px(0.));
        v.simulate_click(point(px(493.), px(199.)), Modifiers::default());
        v.run_until_parked();
        assert_eq!(donde.get().top(), px(-800.));
        v.update(|w, _| w.refresh());
        v.run_until_parked();
        assert_eq!(donde.get().top(), px(-800.));
    }

    #[test]
    fn si_cabe_todo_no_hay_barra() {
        let mut cx = TestAppContext::single();
        let (_, c, _) = montar(&mut cx, 2);
        assert_eq!(c.sobra(), 0.);
    }
}
