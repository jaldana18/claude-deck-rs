//! Barra de pestañas: reparto del ancho, renombrar en el sitio, menú contextual y
//! cambio con el teclado.

use std::path::Path;
use std::time::{Duration, Instant};

use deck_store::PestanaGuardada;
use gpui::{prelude::*, *};

use crate::app::{Capa, Deck, Menu, Pestana, Renombrando};
use crate::barra::Desplazable as _;
use crate::campo::{Campo, EventoCampo};
use crate::componentes::*;
use crate::orden_pestanas::{Arrastrada, Fantasma};
use crate::presentacion as pr;
use crate::tema::{Estado, Tema, radio, texto};

const ANCHO_MAX: f32 = 180.;
const ANCHO_MIN: f32 = 90.;
const HUECO: f32 = 2.;
/// Desde aquí la activa enseña siempre su botón de cerrar.
const CON_CERRAR: f32 = 140.;
/// El botón «+N» con su hueco.
const ANCHO_MAS: f32 = 48.;
pub const TITULO_MAX: usize = 80;

#[derive(Debug, PartialEq)]
pub struct Reparto {
    pub ancho: f32,
    pub desde: usize,
    pub cuantas: usize,
}

impl Reparto {
    fn se_ve(&self, i: usize) -> bool {
        (self.desde..self.desde + self.cuantas).contains(&i)
    }
}

/// Encoge las pestañas hasta que quepan todas; si ni al mínimo caben, enseña
/// una tanda que siempre incluye la activa y se mueve lo menos posible desde
/// `primera`.
pub fn repartir(disponible: f32, total: usize, activa: usize, primera: usize) -> Reparto {
    let cada = disponible / total.max(1) as f32 - HUECO;
    if cada >= ANCHO_MIN || total <= 1 {
        return Reparto {
            ancho: cada.clamp(ANCHO_MIN, ANCHO_MAX).floor(),
            desde: 0,
            cuantas: total,
        };
    }
    let sitio = disponible - ANCHO_MAS;
    let cuantas = ((sitio / (ANCHO_MIN + HUECO)) as usize).clamp(1, total - 1);
    Reparto {
        ancho: (sitio / cuantas as f32 - HUECO)
            .clamp(ANCHO_MIN, ANCHO_MAX)
            .floor(),
        desde: primera
            .clamp((activa + 1).saturating_sub(cuantas), activa)
            .min(total - cuantas),
        cuantas,
    }
}

/// «factura», «factura · 2»… por antigüedad, para que mover una pestaña no le
/// cambie el número. Las que tienen nombre propio (`None`) no cuentan.
fn numerar(carpetas: &[(Option<String>, u64)]) -> Vec<Option<String>> {
    carpetas
        .iter()
        .enumerate()
        .map(|(i, (c, creada))| {
            let c = c.as_ref()?;
            let igual = c.to_lowercase();
            let antes = carpetas
                .iter()
                .enumerate()
                .filter(|(j, (x, ms))| {
                    (ms, *j) < (creada, i) && x.as_ref().is_some_and(|x| x.to_lowercase() == igual)
                })
                .count();
            Some(match antes {
                0 => c.clone(),
                n => format!("{c} · {}", n + 1),
            })
        })
        .collect()
}

/// El título deducido que quedó guardado. Los que solo repiten la carpeta, con
/// o sin número, no dicen de qué va.
pub fn tema_guardado(g: &PestanaGuardada) -> Option<String> {
    let base = nombre_carpeta(&g.cwd);
    let resto = g.titulo.strip_prefix(&base).unwrap_or(&g.titulo);
    let numero = resto.trim().chars().all(|c| c.is_ascii_digit());
    (!g.titulo_manual && !numero).then(|| g.titulo.clone())
}

/// Un punto basta en la barra: el estado con palabras va en la pista.
fn punto(e: Estado, t: &Tema, cx: &App) -> Svg {
    let (lado, color) = match e {
        Estado::Ejecutando | Estado::Pensando => (8., t.ejecutando),
        Estado::EsperaPermiso | Estado::Error => (9., t.estado(e)),
        Estado::Terminado => (7., t.terminado),
        Estado::EnCola => (7., t.borde_fuerte),
    };
    let s = icono("ui/punto.svg", lado, color);
    let late = matches!(
        e,
        Estado::Ejecutando | Estado::Pensando | Estado::EsperaPermiso
    );
    if !late || cx.reduce_motion() {
        return s;
    }
    s.with_timed_transformation(
        TimedTransformation::new(Duration::from_millis(900))
            .from(Transformation::alpha(1.))
            .to(Transformation::alpha(0.4))
            .alternate()
            .with_max_fps(30.),
    )
}

/// Segundos que tarda en asentarse el cambio de pestaña.
pub const DURACION: f32 = 0.14;

pub struct Transicion {
    inicio: Option<Instant>,
    /// De dónde sale el indicador; nada si no estaba a la vista.
    desde: Option<f32>,
}

impl Transicion {
    pub fn desde(desde: Option<f32>) -> Self {
        Self {
            inicio: None,
            desde,
        }
    }
}

/// Arranca rápido y frena al llegar.
pub fn suavizar(x: f32) -> f32 {
    1. - (1. - x.clamp(0., 1.)).powi(3)
}

impl Deck {
    /// Anota de qué va la conversación, por su primer mensaje.
    pub fn titular(&mut self, id: &str) {
        let Some(p) = self.pestanas.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if p.tema.is_some() {
            return;
        }
        let tema = p
            .sesion
            .as_ref()
            .and_then(|s| pr::titulo_sesion(&s.actividad()));
        if let Some(t) = tema {
            self.fijar_tema(id, pr::acortar(&t, TITULO_MAX));
        }
    }

    pub fn fijar_tema(&mut self, id: &str, tema: String) {
        // No hace nada en el estado guardado si el título es del usuario.
        if let Err(e) = self.gestor.titulo_automatico(id, &tema) {
            self.aviso = Some(e.to_string());
        }
        if let Some(p) = self.pestana_de(id) {
            p.tema = Some(tema);
        }
    }

    /// Pone a cada pestaña su nombre en la barra; depende de las demás.
    pub fn nombrar(&mut self) {
        let carpetas: Vec<_> = self
            .pestanas
            .iter()
            .map(|p| ((!p.titulo_manual).then(|| carpeta(p)), p.creada_ms))
            .collect();
        for (p, n) in self.pestanas.iter_mut().zip(numerar(&carpetas)) {
            if let Some(n) = n {
                p.titulo = n;
            }
        }
    }

    pub fn empezar_a_renombrar(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.pestanas.get(i) else {
            return;
        };
        let (id, titulo) = (p.id.clone(), p.titulo.clone());
        self.menu = None;
        let campo = cx.new(|cx| Campo::de_una_linea("Nombre de la sesión", cx));
        campo.update(cx, |c, cx| {
            c.poner(&titulo, cx);
            c.seleccionar_todo(cx);
        });
        let foco = campo.focus_handle(cx);
        let avisos = [
            cx.subscribe_in(&campo, window, |d, _, e, window, cx| {
                if matches!(e, EventoCampo::Enviar) {
                    d.guardar_nombre(cx);
                    d.enfocar(window, cx);
                }
            }),
            // Esc quita `renombrando` antes de mover el foco, así que aquí solo
            // llega quien hizo clic en otra parte.
            cx.on_blur(&foco, window, |d, _, cx| d.guardar_nombre(cx)),
        ];
        self.renombrando = Some(Renombrando::nuevo(id, campo, avisos));
        window.focus(&foco, cx);
        cx.notify();
    }

    fn guardar_nombre(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.renombrando.take() else {
            return;
        };
        let titulo = r.campo.read(cx).texto().trim().to_owned();
        // Confirmar sin cambiar nada no convierte en propio el automático.
        if self
            .pestana_de(&r.id)
            .is_some_and(|p| !p.titulo_manual && p.titulo == titulo)
        {
            return cx.notify();
        }
        if let Err(e) = self.gestor.renombrar(&r.id, &titulo) {
            self.aviso = Some(e.to_string());
        }
        if let Some(p) = self.pestanas.iter_mut().find(|p| p.id == r.id) {
            p.titulo_manual = !titulo.is_empty();
            if p.titulo_manual {
                p.titulo = titulo;
            }
        }
        // Un nombre vacío devuelve el automático, que pone `nombrar`.
        cx.notify();
    }

    pub fn reabrir_pestana(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.cerradas.pop() else { return };
        if !g.cwd.is_dir() {
            self.aviso = Some(format!("Ya no existe la carpeta {}", g.cwd.display()));
            return cx.notify();
        }
        self.abrir_o_preguntar(g, None, window, cx);
    }

    /// Ctrl Tab: la siguiente en el orden de la barra, dando la vuelta.
    pub fn avanzar_pestana(&mut self, n: i32, window: &mut Window, cx: &mut Context<Self>) {
        let total = self.pestanas.len();
        if total == 0 || self.capa_con_foco_propio() {
            return;
        }
        let i = (self.activa as i32 + n).rem_euclid(total as i32) as usize;
        self.mostrar_pestana(i);
        let id = self.pestanas[i].id.clone();
        self.al_mostrar(&id, false, cx);
        self.enfocar(window, cx);
        cx.notify();
        // Las que solo se cruzan de camino no se guardan ni se lanzan.
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            this.update(cx, |d, cx| {
                if !d.centro && d.actual().is_some_and(|p| p.id == id) {
                    d.asentar_pestana(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn ultima_pestana(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let actual = self.actual().map(|p| p.id.clone());
        let otra = self
            .recientes
            .iter()
            .filter(|id| Some(*id) != actual.as_ref())
            .find_map(|id| self.pestanas.iter().position(|p| p.id == *id));
        if let Some(i) = otra {
            self.elegir_pestana(i, window, cx);
        }
    }

    /// Avance de la transición, de 0 a 1; pide otro cuadro mientras dure.
    pub fn avance_transicion(&mut self, window: &Window, cx: &App) -> f32 {
        let Some(tr) = &mut self.transicion else {
            return 1.;
        };
        // Cuenta desde el primer cuadro: lo que tarde en pintarse no la acorta.
        let inicio = *tr.inicio.get_or_insert_with(Instant::now);
        let x = suavizar(inicio.elapsed().as_secs_f32() / DURACION);
        if x >= 1. || cx.reduce_motion() {
            self.transicion = None;
            return 1.;
        }
        window.request_animation_frame();
        x
    }

    fn reparto(&self, ancho: f32) -> Reparto {
        // La que se está renombrando se ensancha a costa de las demás.
        let ancho = match self.renombrando {
            Some(_) => ancho - (ANCHO_MAX - ANCHO_MIN),
            None => ancho,
        };
        let r = repartir(ancho, self.pestanas.len(), self.activa, self.primera.get());
        self.primera.set(r.desde);
        r
    }

    fn ancho_de(&self, p: &Pestana, r: &Reparto) -> f32 {
        match &self.renombrando {
            Some(n) if n.id == p.id => ANCHO_MAX,
            _ => r.ancho,
        }
    }

    pub fn barra_pestanas(&self, ancho: f32, avance: f32, t: &Tema, cx: &mut Context<Self>) -> Div {
        let r = self.reparto(ancho);
        let ocultas = self.pestanas.len() - r.cuantas;
        let hover = t.hover;
        let destino: f32 = self.pestanas[r.desde..self.activa.max(r.desde)]
            .iter()
            .map(|p| self.ancho_de(p, &r) + HUECO)
            .sum();
        let desde = self.transicion.as_ref().and_then(|x| x.desde);
        let x = desde.map_or(destino, |d| d + (destino - d) * avance)
            + self
                .actual()
                .map_or(0., |p| self.desplazos.de(&p.id) * (r.ancho + HUECO));
        let indicador = self.actual().filter(|_| !self.centro);
        self.indicador.set(indicador.map(|_| x));
        let (paso, primera, cuantas) = (r.ancho + HUECO, r.desde, r.cuantas);
        div()
            .relative()
            .h_full()
            .flex()
            .flex_none()
            .on_drag_move(cx.listener(move |d, e: &DragMoveEvent<Arrastrada>, _, cx| {
                let id = e.drag(cx).0.clone();
                let x = f32::from(e.event.position.x - e.bounds.left());
                let sitio = (x / paso).max(0.) as usize;
                let a = primera + sitio.min(cuantas.saturating_sub(1));
                let Some(de) = d.pestanas.iter().position(|p| p.id == id) else {
                    return;
                };
                if d.arrastrada.as_ref() != Some(&id) {
                    d.arrastrada = Some(id);
                    cx.notify();
                }
                d.mover_pestana(de, a, cx);
            }))
            .items_end()
            .gap(px(HUECO))
            // Se funde con el lienzo tapando la línea de la barra.
            .children(indicador.map(|p| {
                div()
                    .absolute()
                    .left(px(x))
                    .bottom_0()
                    .w(px(self.ancho_de(p, &r)))
                    .h(px(34.))
                    .rounded_t(px(7.))
                    .border_1()
                    .border_b_0()
                    .border_color(t.borde)
                    .bg(t.fondo)
            }))
            .children(
                self.pestanas
                    .iter()
                    .enumerate()
                    .skip(r.desde)
                    .take(r.cuantas)
                    .map(|(i, p)| self.pestana(i, p, self.ancho_de(p, &r), t, cx)),
            )
            .when(ocultas > 0, |d| {
                // Si una oculta te necesita, el botón lo dice.
                let urgente = self
                    .pestanas
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !r.se_ve(*i))
                    .map(|(_, p)| p.estado().0)
                    .find(|e| matches!(e, Estado::EsperaPermiso | Estado::Error));
                d.child(
                    div()
                        .id("mas-pestanas")
                        .h(px(26.))
                        .w(px(ANCHO_MAS - HUECO))
                        .mb(px(4.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(4.))
                        .rounded(radio::BOTON)
                        .border_1()
                        .border_color(t.borde)
                        .bg(t.fondo)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .children(urgente.map(|e| punto(e, t, cx)))
                        .child(format!("+{ocultas}"))
                        .tooltip(pista_de("Las pestañas que no caben"))
                        .on_click(cx.listener(|d, e: &ClickEvent, _, cx| {
                            d.menu = Some(Menu::MasPestanas(e.position()));
                            cx.notify();
                        })),
                )
            })
    }

    pub fn menu_mas_pestanas(
        &self,
        ancho: f32,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(Menu::MasPestanas(en)) = self.menu else {
            return None;
        };
        let r = self.reparto(ancho);
        let hover = t.hover;
        let menu = div()
            .id("menu-mas-pestanas")
            .occlude()
            .w(px(260.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .p(px(4.))
            .rounded(radio::BLOQUE)
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .shadow_lg()
            .children(
                self.pestanas
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !r.se_ve(*i))
                    .map(|(i, p)| {
                        let (e, nombre) = p.estado();
                        div()
                            .id(("oculta", i))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(10.))
                            .rounded(radio::CONTROL)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(punto(e, t, cx))
                            .child(div().flex_1().min_w_0().truncate().child(p.titulo.clone()))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(texto::META.0))
                                    .text_color(t.texto_2)
                                    .child(nombre),
                            )
                            .on_click(cx.listener(move |d, _, w, cx| d.elegir_pestana(i, w, cx)))
                    }),
            );
        Some(
            deferred(
                anchored()
                    .position(en)
                    .snap_to_window()
                    .child(menu.con_barra()),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    fn pestana(
        &self,
        i: usize,
        p: &Pestana,
        ancho: f32,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let activa = i == self.activa && !self.centro;
        let (estado, nombre) = p.estado();
        let grupo = SharedString::from(format!("pestana-{i}"));
        let campo = self
            .renombrando
            .as_ref()
            .filter(|r| r.id == p.id)
            .map(|r| r.campo.clone());
        let editando = campo.is_some();
        let fija = activa && ancho >= CON_CERRAR;
        let en_mano = cx.has_active_drag() && self.arrastrada.as_ref() == Some(&p.id);
        let corrida = self.desplazos.de(&p.id) * (ancho + HUECO);
        let mut pista = p.titulo.clone();
        if let Some(tema) = p.tema.as_ref().filter(|x| **x != p.titulo) {
            pista += &format!("\n{tema}");
        }
        pista += &format!("\n{nombre} · {}", p.cwd.display());
        div()
            .id(("pestana", i))
            .group(grupo.clone())
            .relative()
            .left(px(corrida))
            .h(px(33.))
            .w(px(if editando {
                ancho.max(ANCHO_MAX)
            } else {
                ancho
            }))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(9.))
            .pr(px(if fija { 4. } else { 8. }))
            .cursor_pointer()
            .rounded_t(px(7.))
            .mb(px(1.))
            .text_color(if activa { t.texto } else { t.texto_2 })
            .when(activa, |d| d.font_weight(FontWeight::SEMIBOLD))
            .when(!activa, |d| d.hover(|s| s.bg(t.hover)))
            // El hueco donde caerá la que se arrastra.
            .when(en_mano, |d| {
                d.bg(t.acento_suave)
                    .border_b_2()
                    .border_color(t.acento)
                    .opacity(0.6)
            })
            .child(punto(estado, t, cx))
            .map(|d| match campo {
                Some(c) => d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(4.))
                        .rounded(radio::CONTROL)
                        .border_1()
                        .border_color(t.acento)
                        .bg(t.superficie)
                        .child(c),
                ),
                None => {
                    // El número no se recorta: es lo que las distingue.
                    let (nombre, numero) = match p.titulo.rfind(" · ") {
                        Some(n) if !p.titulo_manual => p.titulo.split_at(n),
                        _ => (p.titulo.as_str(), ""),
                    };
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .child(div().min_w_0().truncate().child(nombre.to_owned()))
                            .child(div().flex_none().child(numero.to_owned())),
                    )
                }
            })
            .when(!editando, |d| {
                let cerrar = boton_icono(
                    ("cerrar-pestana", i),
                    "ui/cerrar.svg",
                    8.,
                    "Cerrar (Ctrl W)",
                    t,
                )
                .size(px(18.))
                .on_click(cx.listener(move |d, _, w, cx| {
                    cx.stop_propagation();
                    d.cerrar_pestana(i, w, cx)
                }));
                // Si no sobra ancho va encima del texto, para no quitarle sitio.
                d.child(if fija {
                    cerrar
                } else {
                    cerrar
                        .absolute()
                        .right(px(4.))
                        .top(px(7.))
                        .bg(if activa { t.fondo } else { t.hover })
                        .invisible()
                        .group_hover(grupo, |s| s.visible())
                })
                .tooltip(pista_de(pista))
                .on_drag(Arrastrada(p.id.clone()), {
                    let titulo = p.titulo.clone();
                    move |_, _, _, cx| {
                        let titulo = titulo.clone();
                        cx.new(|_| Fantasma { titulo, ancho })
                    }
                })
                .on_click(cx.listener(move |d, e: &ClickEvent, w, cx| {
                    if e.click_count() == 2 {
                        d.empezar_a_renombrar(i, w, cx)
                    } else {
                        d.elegir_pestana(i, w, cx)
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |d, e: &MouseDownEvent, _, cx| {
                        d.menu = Some(Menu::Pestana(i, e.position));
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |d, _, w, cx| d.cerrar_pestana(i, w, cx)),
                )
            })
    }

    pub fn menu_pestana(&self, t: &Tema, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Menu::Pestana(i, en)) = self.menu else {
            return None;
        };
        let p = self.pestanas.get(i)?;
        let hover = t.hover;
        let opcion = |id: &'static str, nombre: &'static str, tecla: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(20.))
                .px(px(10.))
                .rounded(radio::CONTROL)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(nombre)
                .child(
                    mono(tecla)
                        .text_size(px(texto::ATAJO.0))
                        .text_color(t.texto_2),
                )
        };
        let ruta = p.cwd.display().to_string();
        let menu = div()
            .occlude()
            .w(px(300.))
            .p(px(4.))
            .flex()
            .flex_col()
            .rounded(radio::TARJETA)
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .shadow_lg()
            .child(
                opcion("m-renombrar", "Renombrar", "F2")
                    .on_click(cx.listener(move |d, _, w, cx| d.empezar_a_renombrar(i, w, cx))),
            )
            .when(i > 0, |d| {
                d.child(
                    opcion("m-izquierda", "Mover a la izquierda", "Ctrl Mayús RePág").on_click(
                        cx.listener(move |d, _, _, cx| {
                            d.menu = None;
                            d.mover_pestana(i, i - 1, cx);
                            cx.notify();
                        }),
                    ),
                )
            })
            .when(i + 1 < self.pestanas.len(), |d| {
                d.child(
                    opcion("m-derecha", "Mover a la derecha", "Ctrl Mayús AvPág").on_click(
                        cx.listener(move |d, _, _, cx| {
                            d.menu = None;
                            d.mover_pestana(i, i + 1, cx);
                            cx.notify();
                        }),
                    ),
                )
            })
            .child(
                opcion(
                    "m-modo",
                    if p.tui.is_some() {
                        "Pasar al chat"
                    } else {
                        "Pasar a la terminal"
                    },
                    "",
                )
                .on_click(cx.listener(move |d, _, w, cx| {
                    d.elegir_pestana(i, w, cx);
                    d.cambiar_de_modo(w, cx)
                })),
            )
            .child(opcion("m-ruta", "Copiar la ruta", "").on_click(cx.listener(
                move |d, _, _, cx| {
                    d.menu = None;
                    copiar("ruta", ruta.clone(), cx);
                    cx.notify();
                },
            )))
            .child(
                opcion("m-config", "Configuración del proyecto", "Ctrl Mayús G").on_click(
                    cx.listener(move |d, _, w, cx| {
                        d.elegir_pestana(i, w, cx);
                        d.abrir_config(w, cx)
                    }),
                ),
            )
            .child(
                opcion("m-sesiones", "Todas las sesiones", "Ctrl Mayús H").on_click(cx.listener(
                    |d, _, w, cx| {
                        d.menu = None;
                        d.alternar_capa(Capa::Sesiones, w, cx)
                    },
                )),
            )
            .child(div().h(px(1.)).my(px(4.)).bg(t.borde_suave))
            .child(
                opcion("m-cerrar", "Cerrar", "Ctrl W")
                    .on_click(cx.listener(move |d, _, w, cx| d.cerrar_pestana(i, w, cx))),
            )
            .when(self.pestanas.len() > 1, |d| {
                d.child(
                    opcion("m-otras", "Cerrar las demás", "").on_click(cx.listener(
                        move |d, _, w, cx| {
                            let (ids, documentos): (Vec<_>, Vec<_>) = (d.pestanas.iter())
                                .enumerate()
                                .filter(|(k, _)| *k != i)
                                .map(|(_, p)| (p.id.clone(), p.documentos.clone()))
                                .unzip();
                            d.antes_de_cerrar(documentos.concat(), w, cx, move |d, w, cx| {
                                for k in (0..d.pestanas.len()).rev() {
                                    if ids.contains(&d.pestanas[k].id) {
                                        d.cerrar_pestana_ya(k, w, cx);
                                    }
                                }
                            });
                        },
                    )),
                )
            })
            .when(!self.cerradas.is_empty(), |d| {
                d.child(
                    opcion("m-reabrir", "Reabrir la última cerrada", "Ctrl Mayús T").on_click(
                        cx.listener(|d, _, w, cx| {
                            d.menu = None;
                            d.reabrir_pestana(w, cx)
                        }),
                    ),
                )
            });
        Some(
            deferred(anchored().position(en).snap_to_window().child(menu))
                .with_priority(2)
                .into_any_element(),
        )
    }

    /// Va a la pestaña que ya tiene la sesión o abre una que la retoma.
    /// Con `buscar`, la conversación se abre por la última vez que se dijo.
    pub fn abrir_sesion(
        &mut self,
        k: usize,
        buscar: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.sesiones.get(k).cloned() else {
            return;
        };
        let abierta = self
            .gestor
            .pestana_de_sesion(&s.session_id)
            .and_then(|id| self.pestanas.iter().position(|p| p.id == id));
        self.capa = None;
        if let Some(i) = abierta {
            self.elegir_pestana(i, window, cx);
            if let Some(q) = buscar {
                let p = &mut self.pestanas[i];
                if p.sesion.is_none() {
                    p.buscar_al_conectar = Some(q);
                } else {
                    let id = p.id.clone();
                    self.poner_busqueda(&id, &q, cx);
                }
            }
            return;
        }
        if !s.cwd.is_dir() {
            self.aviso = Some(format!(
                "No se puede retomar: ya no existe la carpeta {}",
                s.cwd.display()
            ));
            self.enfocar(window, cx);
            return cx.notify();
        }
        self.abrir_o_preguntar(
            PestanaGuardada {
                titulo_manual: s.origen_titulo == deck_core::OrigenTitulo::Manual,
                titulo: pr::acortar(&s.titulo, TITULO_MAX),
                cwd: s.cwd,
                claude_session_id: Some(s.session_id),
                ..Default::default()
            },
            buscar,
            window,
            cx,
        );
    }
}

pub fn carpeta(p: &Pestana) -> String {
    nombre_carpeta(&p.cwd)
}

/// Lo que acompaña al nombre de la pestaña donde hay sitio para más.
pub fn detalle(p: &Pestana) -> String {
    p.tema.clone().unwrap_or_else(|| carpeta(p))
}

pub fn nombre_carpeta(cwd: &Path) -> String {
    cwd.file_name().map_or_else(
        || cwd.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn caben_todas_mientras_se_pueda() {
        // Nueve en una ventana de 1600.
        let r = repartir(1030., 9, 0, 0);
        assert_eq!((r.desde, r.cuantas), (0, 9));
        assert!(r.ancho >= 110. && 9. * (r.ancho + HUECO) <= 1030.);
        assert_eq!(repartir(1030., 2, 1, 0).ancho, ANCHO_MAX);
        assert_eq!(repartir(1030., 0, 0, 0).cuantas, 0);
    }

    #[test]
    fn si_no_caben_la_activa_siempre_se_ve() {
        for activa in 0..9 {
            let r = repartir(420., 9, activa, 0);
            assert!(r.cuantas < 9 && r.ancho >= ANCHO_MIN);
            assert!(r.se_ve(activa), "{activa}: {r:?}");
            assert!(r.cuantas as f32 * (r.ancho + HUECO) + ANCHO_MAS <= 420.);
            assert!(r.desde + r.cuantas <= 9);
        }
        // Elegir otra que ya se ve no mueve la tanda; una de fuera, lo justo.
        assert_eq!(repartir(420., 9, 4, 3).desde, 3);
        assert_eq!(repartir(420., 9, 2, 3).desde, 2);
        // Ni una sola cabe: aun así se enseña la activa.
        assert_eq!(repartir(50., 4, 2, 0).cuantas, 1);
        assert!(repartir(50., 4, 2, 0).se_ve(2));
    }

    #[test]
    fn la_transicion_empieza_deprisa_y_termina_exacta() {
        assert_eq!((suavizar(0.), suavizar(1.), suavizar(3.)), (0., 1., 1.));
        assert!(suavizar(0.3) > 0.6);
    }

    #[test]
    fn las_repetidas_se_numeran() {
        let c = |s: &str, ms| (Some(s.to_owned()), ms);
        let r = numerar(&[
            c("factura", 5),
            c("general", 1),
            (None, 2),
            c("Factura", 3),
            c("factura", 5),
        ]);
        let r: Vec<_> = r.iter().map(|x| x.as_deref().unwrap_or("-")).collect();
        assert_eq!(r, ["factura · 2", "general", "-", "Factura", "factura · 3"]);
    }

    #[test]
    fn el_tema_guardado_no_es_la_carpeta() {
        let g = |titulo: &str, titulo_manual| PestanaGuardada {
            titulo: titulo.into(),
            titulo_manual,
            cwd: r"C:\P\factura".into(),
            ..Default::default()
        };
        for t in ["", "factura", "factura 3"] {
            assert_eq!(tema_guardado(&g(t, false)), None, "{t}");
        }
        let t = Some("revisa el envío".to_owned());
        assert_eq!(tema_guardado(&g("revisa el envío", false)), t);
        assert_eq!(tema_guardado(&g("Mi nombre", true)), None);
    }
}
