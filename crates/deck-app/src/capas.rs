//! Lo que se abre por encima de la ventana: paleta, sesiones, hoja de atajos y
//! autocompactado.

use std::path::PathBuf;
use std::rc::Rc;

use deck_core::{Comando, OrigenTitulo, SesionEnDisco};
use gpui::{prelude::*, *};

use crate::app::{AUTOCOMPACTAR, Capa, Deck, ahora_ms};
use crate::barra::{Desplazable as _, con_barra};
use crate::componentes::*;
use crate::ordenes::{self, Orden};
use crate::pestanas::carpeta;
use crate::presentacion::{self as pr, plural};
use crate::registro::EnFondo;
use crate::tema::{Tema, espacio, radio, texto};

const ALTO_FILA: f32 = 40.;
const SESIONES_EN_PALETA: usize = 30;
const UMBRALES: [(f64, &str); 7] = [
    (0.5, "50"),
    (0.6, "60"),
    (0.7, "70"),
    (0.8, "80"),
    (0.85, "85"),
    (0.9, "90"),
    (0.95, "95"),
];

#[derive(Clone, Debug, PartialEq)]
pub enum FilaCapa {
    /// Título y nota; no se puede elegir.
    Grupo(String, String),
    Orden(Orden),
    Pestana(usize),
    /// Índice en `Deck::sesiones`.
    Sesion(usize),
    /// Índice en `Rastreo::hallazgos`.
    Hallazgo(usize),
    /// Id del snippet.
    Snippet(String),
}

impl FilaCapa {
    fn elegible(&self) -> bool {
        !matches!(self, FilaCapa::Grupo(..))
    }
}

impl Deck {
    pub fn alternar_capa(&mut self, capa: Capa, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.renombrando = None;
        cx.notify();
        if self.capa == Some(capa) {
            self.capa = None;
            return self.enfocar(window, cx);
        }
        if matches!(capa, Capa::Autocompactado | Capa::Config) && self.actual().is_none() {
            return;
        }
        self.capa = Some(capa);
        if matches!(capa, Capa::Paleta | Capa::Sesiones) {
            self.buscador.update(cx, |c, cx| c.poner("", cx));
            self.rehacer_capa(cx);
            self.cargar_sesiones(cx);
            window.focus(&self.buscador.focus_handle(cx), cx);
        } else {
            window.focus(&self.foco, cx);
        }
    }

    pub fn capa_con_foco_propio(&self) -> bool {
        matches!(
            self.capa,
            Some(Capa::Atajos | Capa::Autocompactado | Capa::Config | Capa::Asociaciones)
        )
    }

    fn cargar_sesiones(&mut self, cx: &mut Context<Self>) {
        if self.cargando_sesiones {
            return;
        }
        self.cargando_sesiones = true;
        let g = self.gestor.clone();
        let tarea = cx
            .background_executor()
            .en_fondo(async move { g.listar_sesiones() });
        cx.spawn(async move |this, cx| {
            let r = tarea.await;
            this.update(cx, |d, cx| {
                d.cargando_sesiones = false;
                match r {
                    Ok(s) => d.sesiones = Rc::new(s),
                    Err(e) => d.aviso = Some(format!("No se pudieron leer las sesiones: {e}")),
                }
                d.rastrear(cx);
                d.rehacer_capa_en_su_sitio(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Para lo que llega tarde: no se le quita la elección a quien ya se estaba
    /// moviendo por la lista.
    pub fn rehacer_capa_en_su_sitio(&mut self, cx: &mut Context<Self>) {
        let primera = self.filas_capa.iter().position(FilaCapa::elegible);
        let antes = self
            .filas_capa
            .get(self.elegida)
            .filter(|_| primera != Some(self.elegida))
            .cloned();
        let deslizado = self.lista_capa.0.borrow().base_handle.offset();
        self.rehacer_capa(cx);
        if let Some(i) = antes.and_then(|f| self.filas_capa.iter().position(|x| *x == f)) {
            self.elegida = i;
            self.lista_capa.0.borrow_mut().deferred_scroll_to_item = None;
            self.lista_capa.0.borrow().base_handle.set_offset(deslizado);
        }
    }

    pub fn rehacer_capa(&mut self, cx: &mut Context<Self>) {
        let q = pr::plano(self.buscador.read(cx).texto());
        let mut filas = match self.capa {
            Some(Capa::Paleta) => self.filas_paleta(&q),
            Some(Capa::Sesiones) => filas_sesiones(&self.sesiones, &q),
            _ => Vec::new(),
        };
        filas.extend(self.filas_rastreo());
        self.elegida = filas.iter().position(FilaCapa::elegible).unwrap_or(0);
        self.filas_capa = Rc::new(filas);
        self.lista_capa.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn filas_paleta(&self, q: &str) -> Vec<FilaCapa> {
        let grupo = |n: &str| FilaCapa::Grupo(n.to_owned(), String::new());
        let mut r = Vec::new();
        let pestanas: Vec<_> = self
            .pestanas
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                *i != self.activa
                    && pr::coincide(
                        &format!(
                            "{} {} {}",
                            p.titulo,
                            carpeta(p),
                            p.tema.as_deref().unwrap_or_default()
                        ),
                        q,
                    )
            })
            .map(|(i, _)| FilaCapa::Pestana(i))
            .collect();
        if !pestanas.is_empty() {
            r.push(grupo("Pestañas abiertas"));
            r.extend(pestanas);
        }
        if self.actual().is_some() {
            let s: Vec<_> = self
                .snippets_de_aqui()
                .into_iter()
                .filter(|s| pr::coincide(&format!("snippet {} {}", s.nombre, s.texto), q))
                .map(|s| FilaCapa::Snippet(s.id))
                .collect();
            if !s.is_empty() {
                r.push(grupo("Snippets"));
                r.extend(s);
            }
        }
        let mut anterior = "";
        let con_editor = self.actual().is_some_and(|p| p.documento.is_some());
        for x in ordenes::todas().filter(|x| {
            let sobra = match x.orden {
                Orden::Editor(_) => !con_editor,
                Orden::Paleta | Orden::Cerrar => true,
                Orden::Pestana(_) => q.is_empty(),
                _ => false,
            };
            !sobra && pr::coincide(&format!("{} {}", x.titulo, x.grupo), q)
        }) {
            if x.grupo != anterior {
                anterior = x.grupo;
                r.push(grupo(x.grupo));
            }
            r.push(FilaCapa::Orden(x.orden));
        }
        // Sin buscar, las sesiones tienen su propio panel.
        if !q.is_empty() {
            let s: Vec<_> = (0..self.sesiones.len())
                .filter(|i| coincide_sesion(&self.sesiones[*i], q))
                .take(SESIONES_EN_PALETA)
                .map(FilaCapa::Sesion)
                .collect();
            if !s.is_empty() {
                r.push(grupo("Sesiones"));
                r.extend(s);
            }
        }
        r
    }

    fn filas_rastreo(&self) -> Vec<FilaCapa> {
        let mut r: Vec<_> = (0..self.rastreo.hallazgos.len())
            .map(FilaCapa::Hallazgo)
            .collect();
        if !r.is_empty() {
            let titulo = "Dicho en las conversaciones".to_owned();
            r.insert(0, FilaCapa::Grupo(titulo, String::new()));
        }
        r
    }

    fn sesion_hallada(&self, n: usize) -> Option<usize> {
        let id = &self.rastreo.hallazgos.get(n)?.session_id;
        self.sesiones.iter().position(|s| s.session_id == *id)
    }

    pub fn mover_en_capa(&mut self, n: i32, cx: &mut Context<Self>) {
        let total = self.filas_capa.len() as i32;
        let mut i = self.elegida as i32;
        for _ in 0..total {
            i = (i + n).rem_euclid(total);
            if self.filas_capa[i as usize].elegible() {
                break;
            }
        }
        self.elegida = i.max(0) as usize;
        self.lista_capa
            .scroll_to_item(self.elegida, ScrollStrategy::Nearest);
        cx.notify();
    }

    pub fn elegir_en_capa(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.filas_capa.get(i).cloned() else {
            return;
        };
        match f {
            FilaCapa::Grupo(..) => {}
            FilaCapa::Pestana(i) => {
                self.capa = None;
                self.elegir_pestana(i, window, cx)
            }
            FilaCapa::Sesion(k) => self.abrir_sesion(k, None, window, cx),
            FilaCapa::Snippet(id) => self.usar_snippet(&id, window, cx),
            FilaCapa::Hallazgo(n) => {
                if let Some(k) = self.sesion_hallada(n) {
                    let q = self.buscador.read(cx).texto().trim().to_owned();
                    self.abrir_sesion(k, Some(q), window, cx)
                }
            }
            FilaCapa::Orden(o) => {
                self.capa = None;
                self.enfocar(window, cx);
                self.ejecutar(o, window, cx);
                cx.notify();
            }
        }
    }

    // ------------------------------------------------------------ pintado

    pub fn vista_capa(&self, t: &Tema, cx: &mut Context<Self>) -> Option<AnyElement> {
        let capa = self.capa?;
        let panel = match capa {
            Capa::Paleta | Capa::Sesiones => self.panel_lista(capa, t, cx),
            Capa::Atajos => self.panel_atajos(t, cx),
            Capa::Autocompactado => self.panel_autocompactado(t, cx)?,
            Capa::Config => self.panel_config(t, cx)?,
            Capa::Snippets => self.panel_snippets(t, cx)?,
            Capa::Asociaciones => self.panel_asociaciones(t, cx),
            Capa::EnUso => self.panel_en_uso(t, cx)?,
        };
        Some(
            velo(t)
                .id("velo")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|d, _, w, cx| {
                        d.capa = None;
                        d.enfocar(w, cx);
                        cx.notify();
                    }),
                )
                .child(
                    panel
                        .occlude()
                        // El velo se cierra con cualquier clic que le llegue.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
                .into_any_element(),
        )
    }

    fn panel_lista(&self, capa: Capa, t: &Tema, cx: &mut Context<Self>) -> Div {
        let filas = self.filas_capa.clone();
        let n = filas.len();
        let sesiones = capa == Capa::Sesiones;
        let pie = match (sesiones, self.cargando_sesiones) {
            (_, true) => "Leyendo las sesiones del disco…".to_owned(),
            _ if self.rastreo.buscando => format!(
                "Buscando en las conversaciones: {} de {}",
                self.rastreo.revisadas, self.rastreo.total
            ),
            (true, _) => plural(self.sesiones.len(), "sesión", "sesiones"),
            _ => String::new(),
        };
        let vacio = if self.cargando_sesiones {
            "Leyendo las sesiones…"
        } else if self.rastreo.buscando {
            "Buscando en las conversaciones…"
        } else {
            "Nada coincide con la búsqueda"
        };
        marco(if sesiones { 860. } else { 640. }, t)
            .mt(px(if sesiones { 70. } else { 100. }))
            .child(
                div()
                    .flex_none()
                    .px(espacio::E6)
                    .py(espacio::E5)
                    .flex()
                    .items_center()
                    .gap(espacio::E4)
                    .border_b_1()
                    .border_color(t.borde)
                    .child(icono("ui/buscar.svg", 14., t.texto_2))
                    .child(div().flex_1().min_w_0().child(self.buscador.clone()))
                    .when(sesiones, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(texto::META.0))
                                .text_color(t.texto_2)
                                .child("Todas las sesiones"),
                        )
                    }),
            )
            .child(if n == 0 {
                div()
                    .py(px(36.))
                    .flex()
                    .justify_center()
                    .text_color(t.texto_2)
                    .child(vacio)
                    .into_any_element()
            } else {
                let filas = uniform_list(
                    "filas-capa",
                    n,
                    cx.processor(move |d: &mut Deck, r: std::ops::Range<usize>, _, cx| {
                        r.filter_map(|i| Some(d.fila_capa(i, d.filas_capa.get(i)?, cx)))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.lista_capa)
                .h(px((n as f32 * ALTO_FILA).min(if sesiones {
                    620.
                } else {
                    460.
                })))
                .mx(espacio::E2)
                .my(espacio::E2);
                con_barra("barra-capa", self.lista_capa.clone(), filas).into_any_element()
            })
            .child(
                div()
                    .h(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(espacio::E6)
                    .px(espacio::E6)
                    .border_t_1()
                    .border_color(t.borde_suave)
                    .text_size(px(texto::ATAJO.0))
                    .text_color(t.texto_2)
                    .child("Flechas para moverte, Enter para abrir, Esc para cerrar")
                    .child(div().flex_1())
                    .child(pie),
            )
    }

    fn fila_capa(&self, i: usize, f: &FilaCapa, cx: &mut Context<Self>) -> AnyElement {
        let t = *cx.global::<Tema>();
        let elegida = i == self.elegida;
        let hover = t.hover;
        if let FilaCapa::Grupo(nombre, nota) = f {
            return div()
                .h(px(ALTO_FILA))
                .w_full()
                .flex()
                .items_end()
                .gap(espacio::E3)
                .px(espacio::E4)
                .pb(espacio::E2)
                .text_size(px(texto::META.0))
                .text_color(t.texto_2)
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(nombre.clone()),
                )
                .child(mono(nota.clone()).min_w_0().truncate().text_size(px(11.)))
                .into_any_element();
        }
        let fila = div()
            .id(("fila-capa", i))
            .h(px(ALTO_FILA))
            .w_full()
            .flex()
            .items_center()
            .gap(espacio::E4)
            .px(espacio::E4)
            .rounded(radio::BOTON)
            .cursor_pointer()
            .when(elegida, |d| d.bg(t.acento_suave))
            .when(!elegida, |d| d.hover(move |s| s.bg(hover)))
            .on_click(cx.listener(move |d, _, w, cx| d.elegir_en_capa(i, w, cx)));
        let nota = |s: String| {
            div()
                .flex_none()
                .text_size(px(texto::META.0))
                .text_color(t.texto_2)
                .child(s)
        };
        let principal = |s: String| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(s)
        };
        match f {
            FilaCapa::Grupo(..) => unreachable!(),
            FilaCapa::Orden(o) => {
                let titulo = ordenes::todas()
                    .find(|x| x.orden == *o)
                    .map_or("", |x| x.titulo);
                let valor = match o {
                    Orden::SoloChatNuevas => Some(self.solo_chat_nuevas),
                    Orden::ModoBandeja => Some(crate::bandeja::activa()),
                    _ => None,
                }
                .map(|si| if si { "Sí" } else { "No" }.to_owned())
                .or_else(|| {
                    (*o == Orden::UmbralAgentes)
                        .then(|| crate::antiguos::nombre_umbral(self.horas_antiguos))
                });
                fila.child(principal(titulo.into()))
                    .children(valor.map(nota))
                    .children(ordenes::tecla_de(*o).map(|k| tecla(k, &t)))
            }
            FilaCapa::Pestana(i) => {
                let Some(p) = self.pestanas.get(*i) else {
                    return div().into_any_element();
                };
                let (e, nombre) = p.estado();
                fila.child(simbolo(e, 14., &t, cx))
                    .child(principal(p.titulo.clone()))
                    .children(p.tema.clone().map(|x| nota(pr::acortar(&x, 60))))
                    .child(nota(nombre.into()).text_color(t.estado(e)))
            }
            FilaCapa::Snippet(id) => {
                let Some(s) = self.snippets.iter().find(|s| s.id == *id) else {
                    return div().into_any_element();
                };
                fila.child(principal(s.nombre.clone()).flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(texto::META.0))
                            .text_color(t.texto_2)
                            .child(s.texto.split_whitespace().collect::<Vec<_>>().join(" ")),
                    )
                    .child(nota(if s.enviar { "Enviar" } else { "Insertar" }.into()))
            }
            FilaCapa::Hallazgo(n) => {
                let (Some(h), Some(s)) = (
                    self.rastreo.hallazgos.get(*n),
                    self.sesion_hallada(*n).and_then(|k| self.sesiones.get(k)),
                ) else {
                    return div().into_any_element();
                };
                let marca = HighlightStyle {
                    color: Some(t.texto.into()),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                };
                fila.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .line_height(px(17.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(if s.titulo.is_empty() {
                                    "Sin título".into()
                                } else {
                                    s.titulo.clone()
                                }),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(texto::META.0))
                                .line_height(px(15.))
                                .text_color(t.texto_2)
                                .child(
                                    StyledText::new(h.fragmento.clone())
                                        .with_highlights([(h.marca.clone(), marca)]),
                                ),
                        ),
                )
                .child(nota(proyecto(s)))
                .child(
                    nota(pr::hace(s.modificada_ms, ahora_ms()))
                        .w(px(96.))
                        .text_right(),
                )
            }
            FilaCapa::Sesion(k) => {
                let Some(s) = self.sesiones.get(*k) else {
                    return div().into_any_element();
                };
                let abierta = self.gestor.pestana_de_sesion(&s.session_id).is_some();
                let sin_titulo = s.origen_titulo == OrigenTitulo::SinTitulo;
                let en_paleta = self.capa == Some(Capa::Paleta);
                fila.child(
                    principal(if sin_titulo {
                        "Sin título".into()
                    } else {
                        s.titulo.clone()
                    })
                    .when(sin_titulo, |d| d.text_color(t.texto_2)),
                )
                .when(abierta, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .px(espacio::E2)
                            .rounded(radio::CONTROL)
                            .bg(t.terminado_suave)
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.terminado)
                            .child("Abierta"),
                    )
                })
                .when(en_paleta, |d| d.child(nota(proyecto(s))))
                .children(s.rama.clone().filter(|_| !en_paleta).map(|r| {
                    mono(r)
                        .flex_none()
                        .max_w(px(160.))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(t.texto_2)
                }))
                .when(!en_paleta, |d| {
                    d.child(
                        nota(plural(s.mensajes_aprox as usize, "mensaje", "mensajes"))
                            .w(px(104.))
                            .text_right(),
                    )
                })
                .child(
                    nota(pr::hace(s.modificada_ms, ahora_ms()))
                        .w(px(96.))
                        .text_right(),
                )
            }
        }
        .into_any_element()
    }

    fn panel_atajos(&self, t: &Tema, cx: &mut Context<Self>) -> Div {
        let linea = |titulo: String, teclas: Vec<String>| {
            div()
                .min_h(px(28.))
                .flex()
                .items_center()
                .gap(espacio::E3)
                .child(div().flex_1().min_w_0().child(titulo))
                .children(teclas.into_iter().map(|k| tecla(k, t)))
        };
        let seccion = |nombre: &'static str| {
            div()
                .pt(espacio::E4)
                .pb(espacio::E1)
                .text_size(px(texto::META.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.texto_2)
                .child(nombre)
        };
        let mut columnas =
            [div(), div()].map(|d| d.flex_1().min_w_0().flex().flex_col().pb(espacio::E6));
        let mut anterior = "";
        for x in ordenes::todas().filter(|x| !x.teclas.is_empty()) {
            // Las nueve posiciones se resumen en una línea.
            let (titulo, teclas) = match x.orden {
                Orden::Pestana(0) => ("Ir a la pestaña 1 a 8".into(), vec!["Ctrl 1…8".into()]),
                Orden::Pestana(n) if n < 8 => continue,
                _ => (
                    x.titulo.to_owned(),
                    x.teclas.iter().map(|k| ordenes::tecla_visible(k)).collect(),
                ),
            };
            let c = usize::from(ordenes::segunda_columna(x.grupo));
            let col = std::mem::replace(&mut columnas[c], div());
            columnas[c] = col
                .when(x.grupo != anterior, |d| d.child(seccion(x.grupo)))
                .child(linea(titulo, teclas));
            anterior = x.grupo;
        }
        let [a, b] = columnas;
        let a = a.child(seccion("En el campo de mensaje")).children(
            ordenes::DEL_CAMPO
                .iter()
                .map(|(n, k)| linea((*n).into(), vec![(*k).into()])),
        );
        let b = b.children(
            ordenes::GESTOS_DEL_EDITOR
                .iter()
                .map(|(n, k)| linea((*n).into(), vec![(*k).into()])),
        );
        marco(900., t)
            .track_focus(&self.foco)
            .mt(px(60.))
            .child(titulo_capa("Atajos de teclado", t, cx))
            .child(
                div()
                    .id("hoja-atajos")
                    .max_h(px(700.))
                    .overflow_y_scroll()
                    .px(espacio::E7)
                    .flex()
                    .gap(px(40.))
                    .child(a)
                    .child(b)
                    .con_barra(),
            )
    }

    fn panel_autocompactado(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.actual()?;
        let umbral = self.gestor.estado().prefs(&p.cwd).autocompactar;
        let (ventana, usado) = p.sesion.as_ref().map_or((None, 0), |s| {
            let a = s.actividad();
            (a.salud.ventana_contexto, a.salud.contexto_usado)
        });
        let deck = cx.weak_entity();
        let fraccion = ventana
            .filter(|v| *v > 0)
            .map(|v| (usado as f64 / v as f64).clamp(0., 1.));
        let explicacion = match (umbral, ventana) {
            (None, _) => "Apagado: el contexto solo se compacta cuando lo pides, o cuando Claude \
                          Code llega a su propio límite."
                .to_owned(),
            (Some(u), Some(v)) => format!(
                "Al terminar un turno con {} o más de contexto ({} de {}), se envía /compact.",
                pr::porcentaje(u),
                pr::tokens((v as f64 * u) as u64),
                pr::tokens(v)
            ),
            (Some(u), None) => format!(
                "Al terminar un turno con {} o más de contexto, se envía /compact. \
                 El equivalente en tokens se sabe tras el primer turno.",
                pr::porcentaje(u)
            ),
        };
        Some(
            marco(520., t)
                .track_focus(&self.foco)
                .mt(px(140.))
                .child(titulo_capa("Autocompactado", t, cx))
                .child(
                    div()
                        .px(espacio::E7)
                        .pb(espacio::E7)
                        .flex()
                        .flex_col()
                        .gap(espacio::E6)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(espacio::E5)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("Compactar solo"),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(texto::META.0))
                                                .text_color(t.texto_2)
                                                .child(format!(
                                                    "Para todas las sesiones de {}",
                                                    carpeta(p)
                                                )),
                                        ),
                                )
                                .child(
                                    interruptor("auto-interruptor", umbral.is_some(), t).on_click(
                                        cx.listener(|d, _, _, cx| d.alternar_autocompactar(cx)),
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(espacio::E3)
                                .when(umbral.is_none(), |d| d.opacity(0.5))
                                .child(
                                    div()
                                        .text_size(px(texto::META.0))
                                        .text_color(t.texto_2)
                                        .child("Umbral, en % de la ventana de contexto"),
                                )
                                .child(div().flex().child(segmentos(
                                    "umbral",
                                    &UMBRALES,
                                    umbral.unwrap_or(-1.),
                                    t,
                                    move |u, _, cx| {
                                        deck.update(cx, |d, cx| d.fijar_autocompactar(Some(u), cx))
                                            .ok();
                                    },
                                )))
                                .child(barra_contexto(fraccion, umbral, t)),
                        )
                        .child(
                            div()
                                .text_size(px(texto::META.0))
                                .line_height(px(18.))
                                .text_color(t.texto_2)
                                .child(explicacion),
                        ),
                ),
        )
    }

    pub fn alternar_autocompactar(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.actual() else { return };
        let activo = self.gestor.estado().prefs(&p.cwd).autocompactar.is_some();
        self.fijar_autocompactar((!activo).then_some(AUTOCOMPACTAR), cx);
    }

    /// Se guarda para el proyecto y se aplica ya a sus sesiones abiertas.
    pub fn fijar_autocompactar(&mut self, umbral: Option<f64>, cx: &mut Context<Self>) {
        let Some(cwd) = self.actual().map(|p| p.cwd.clone()) else {
            return;
        };
        self.persistir(|e| e.prefs_mut(&cwd).autocompactar = umbral);
        for s in self
            .pestanas
            .iter()
            .filter(|p| p.cwd == cwd)
            .filter_map(|p| p.sesion.as_ref())
        {
            s.enviar(Comando::CambiarAutocompactado { umbral });
        }
        cx.notify();
    }
}

/// Agrupadas por proyecto; el proyecto con la sesión más reciente va primero y
/// dentro de cada uno se conserva el orden por fecha.
fn filas_sesiones(sesiones: &[SesionEnDisco], q: &str) -> Vec<FilaCapa> {
    let mut grupos: Vec<(&PathBuf, Vec<usize>)> = Vec::new();
    for (i, s) in sesiones.iter().enumerate() {
        if !coincide_sesion(s, q) {
            continue;
        }
        match grupos.iter_mut().find(|(c, _)| **c == s.cwd) {
            Some((_, v)) => v.push(i),
            None => grupos.push((&s.cwd, vec![i])),
        }
    }
    grupos
        .into_iter()
        .flat_map(|(cwd, v)| {
            let nombre = proyecto(&sesiones[v[0]]);
            std::iter::once(FilaCapa::Grupo(nombre, cwd.display().to_string()))
                .chain(v.into_iter().map(FilaCapa::Sesion))
        })
        .collect()
}

fn proyecto(s: &SesionEnDisco) -> String {
    s.cwd.file_name().map_or_else(
        || s.cwd.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn coincide_sesion(s: &SesionEnDisco, q: &str) -> bool {
    q.is_empty()
        || pr::coincide(
            &format!(
                "{} {} {}",
                s.titulo,
                s.cwd.display(),
                s.rama.as_deref().unwrap_or_default()
            ),
            q,
        )
}

pub fn marco(ancho: f32, t: &Tema) -> Div {
    div()
        .w(px(ancho))
        .max_w(relative(0.94))
        .flex()
        .flex_col()
        .rounded(radio::BLOQUE)
        .border_1()
        .border_color(t.borde_fuerte)
        .bg(t.superficie)
        .shadow_lg()
}

pub fn titulo_capa(titulo: impl Into<SharedString>, t: &Tema, cx: &mut Context<Deck>) -> Div {
    div()
        .h(px(52.))
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .pl(espacio::E7)
        .pr(espacio::E5)
        .child(
            div()
                .text_size(px(texto::TITULO_2.0))
                .line_height(px(texto::TITULO_2.1))
                .font_weight(FontWeight::SEMIBOLD)
                .child(titulo.into()),
        )
        .child(
            boton_icono("cerrar-capa", "ui/cerrar.svg", 10., "Cerrar (Esc)", t).on_click(
                cx.listener(|d, _, w, cx| {
                    d.capa = None;
                    d.enfocar(w, cx);
                    cx.notify();
                }),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn sesion(titulo: &str, cwd: &str) -> SesionEnDisco {
        SesionEnDisco {
            session_id: titulo.into(),
            cwd: cwd.into(),
            titulo: titulo.into(),
            origen_titulo: OrigenTitulo::Automatico,
            modificada_ms: 0,
            mensajes_aprox: 1,
            rama: None,
            pestana: None,
        }
    }

    #[test]
    fn las_sesiones_se_agrupan_sin_perder_el_orden() {
        let s = [
            sesion("Migración", "C:/a"),
            sesion("Otra", "C:/b"),
            sesion("Vieja", "C:/a"),
        ];
        let f = filas_sesiones(&s, "");
        assert_eq!(f[0], FilaCapa::Grupo("a".into(), "C:/a".into()));
        assert_eq!(f[1..3], [FilaCapa::Sesion(0), FilaCapa::Sesion(2)]);
        assert_eq!(f.len(), 5);
        // Sin tildes y con las palabras en cualquier orden.
        assert_eq!(filas_sesiones(&s, "a migracion").len(), 2);
    }
}
