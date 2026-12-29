//! Panel de Ramas: el grafo de commits del repositorio de la pestaña.

use std::path::PathBuf;
use std::rc::Rc;

use deck_git::{Commit, InfoGit};
use gpui::{prelude::*, *};

use crate::app::{Deck, Panel, Pestana};
use crate::componentes::*;
use crate::presentacion::plural;
use crate::registro::EnFondo;
use crate::salud::{cabecera_panel, panel_lateral};
use crate::tema::{Tema, espacio, texto};

const PASO: f32 = 13.;
const CARRILES_VISIBLES: usize = 7;
const FILA: f32 = 26.;
const FILA_CON_RAMA: f32 = 40.;
/// Segundos entre lecturas con el panel abierto.
pub const REFRESCO: u64 = 8;

pub struct Repositorio {
    pub cwd: PathBuf,
    pub info: Rc<InfoGit>,
}

impl Deck {
    pub fn leer_ramas(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.actual().map(|p| p.cwd.clone()) else {
            return;
        };
        if self.panel != Some(Panel::Ramas) || self.leyendo_ramas {
            return;
        }
        self.leyendo_ramas = true;
        let c = cwd.clone();
        let tarea = cx
            .background_executor()
            .en_fondo(async move { deck_git::info(&c) });
        cx.spawn(async move |this, cx| {
            let info = tarea.await;
            this.update(cx, |d, cx| {
                d.leyendo_ramas = false;
                let otra = d.actual().is_some_and(|p| p.cwd != cwd);
                let igual = d
                    .repositorio
                    .as_ref()
                    .is_some_and(|r| r.cwd == cwd && *r.info == info);
                if !igual {
                    d.repositorio = Some(Repositorio {
                        cwd,
                        info: Rc::new(info),
                    });
                    cx.notify();
                }
                // Se cambió de pestaña mientras git respondía.
                if otra {
                    d.leer_ramas(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn panel_ramas(&self, p: &Pestana, t: &Tema) -> Stateful<Div> {
        let panel = panel_lateral("panel-ramas", t);
        let info = self
            .repositorio
            .as_ref()
            .filter(|r| r.cwd == p.cwd)
            .map(|r| r.info.clone());
        let vacio = |texto: String| div().pt(espacio::E3).text_color(t.texto_2).child(texto);
        let Some(info) = info else {
            return panel
                .child(cabecera_panel("Ramas", "", t))
                .child(vacio("Leyendo el repositorio…".into()));
        };
        if !info.es_repo {
            return panel
                .child(cabecera_panel("Ramas", "", t))
                .child(vacio("Esta carpeta no es un repositorio de git.".into()));
        }
        // Sin ningún commit, git no resuelve HEAD y contesta con un error.
        if info
            .error
            .as_ref()
            .is_some_and(|e| e.contains("ambiguous argument 'HEAD'"))
        {
            return panel
                .child(cabecera_panel("Ramas", "", t))
                .child(vacio("Este repositorio aún no tiene commits.".into()));
        }
        let nota = match info.cambios {
            0 => "Todo confirmado".to_owned(),
            n => plural(n, "archivo sin confirmar", "archivos sin confirmar"),
        };
        let panel = panel.child(cabecera_panel("Ramas", &nota, t));
        if let Some(e) = &info.error {
            return panel.child(div().text_color(t.error).child(e.clone()));
        }
        if info.commits.is_empty() {
            return panel.child(vacio(format!(
                "La rama {} aún no tiene commits.",
                if info.rama.is_empty() {
                    "actual"
                } else {
                    &info.rama
                }
            )));
        }
        let carriles = info
            .commits
            .iter()
            .flat_map(|c| c.activos_despues.iter().chain([&c.carril]))
            .max()
            .map_or(1, |m| m + 1)
            .min(CARRILES_VISIBLES);
        let ancho = carriles as f32 * PASO + 8.;
        let cabeza = info
            .commits
            .iter()
            .position(|c| c.refs.contains(&info.rama))
            .unwrap_or(0);
        let mut filas = Vec::new();
        let mut vivos: Vec<usize> = Vec::new();
        if info.cambios > 0 {
            let carril = info.commits[cabeza].carril;
            filas.push(sin_confirmar(&info, carril, ancho, t));
            // Solo se puede enlazar con el primero: lo demás ya está dibujado.
            if cabeza == 0 {
                vivos = vec![carril];
            }
        }
        for (i, c) in info.commits.iter().enumerate() {
            filas.push(fila(i, c, &vivos, &info.rama, ancho, t));
            vivos = c.activos_despues.clone();
        }
        panel.child(div().flex().flex_col().children(filas))
    }
}

fn color(carril: usize, t: &Tema) -> Rgba {
    match carril {
        0 => t.reposo,
        n => [t.rama_2, t.rama_3, t.rama_1, t.rama_4][(n - 1) % 4],
    }
}

fn nombre_rama(nombre: String, carril: usize, t: &Tema) -> Div {
    mono(nombre)
        .min_w_0()
        .truncate()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if carril == 0 {
            t.texto
        } else {
            color(carril, t)
        })
}

fn sin_confirmar(info: &InfoGit, carril: usize, ancho: f32, t: &Tema) -> AnyElement {
    let (tono, fondo) = (color(carril, t), t.panel);
    let trazo = canvas(
        |_, _, _| {},
        move |caja, _, window, _| {
            let c = centro(caja, carril);
            linea(c, point(c.x, caja.bottom()), tono, window);
            punto(c, tono, Some(fondo), window);
        },
    );
    div()
        .h(px(FILA_CON_RAMA))
        .flex()
        .items_center()
        .gap(espacio::E3)
        .child(trazo.w(px(ancho)).h_full().flex_none())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(nombre_rama(info.rama.clone(), carril, t))
                .child(
                    div()
                        .truncate()
                        .text_color(t.texto)
                        .child(plural(info.cambios, "cambio", "cambios") + " sin confirmar"),
                ),
        )
        .into_any_element()
}

fn fila(i: usize, c: &Commit, vivos: &[usize], actual: &str, ancho: f32, t: &Tema) -> AnyElement {
    let con_rama = !c.refs.is_empty();
    let hash: String = c.hash.chars().take(7).collect();
    let tonos: Vec<Rgba> = (0..64).map(|n| color(n, t)).collect();
    let (antes, k) = (vivos.to_vec(), c.clone());
    let trazo = canvas(
        |_, _, _| {},
        move |caja, _, window, _| {
            let en = |l: usize| centro(caja, l).x;
            let tono = |l: usize| tonos[l % tonos.len()];
            let c = centro(caja, k.carril);
            for &l in &antes {
                let arriba = point(en(l), caja.top());
                if l == k.carril || k.cierra.contains(&l) {
                    curva(arriba, c, tono(l), window);
                } else {
                    linea(arriba, point(en(l), caja.bottom()), tono(l), window);
                }
            }
            for &l in &k.activos_despues {
                let abajo = point(en(l), caja.bottom());
                if l == k.carril {
                    linea(c, abajo, tono(l), window);
                } else if k.carriles_merge.contains(&l) {
                    curva(c, abajo, tono(l), window);
                }
            }
            punto(c, tono(k.carril), None, window);
        },
    );
    let pista = format!("{}\n{}, {}", c.asunto, c.autor, c.fecha);
    let asunto = div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_color(if con_rama { t.texto } else { t.texto_2 })
        .child(c.asunto.clone());
    let marca = mono(hash.clone())
        .flex_none()
        .text_size(px(texto::ATAJO.0))
        .text_color(t.texto_3);
    let hover = t.hover;
    let clave = c.hash.clone();
    div()
        .id(("commit", i))
        .h(px(if con_rama { FILA_CON_RAMA } else { FILA }))
        .flex()
        .items_center()
        .gap(espacio::E3)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(trazo.w(px(ancho)).h_full().flex_none())
        .child(if con_rama {
            let refs = c.refs.join(", ");
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .gap(espacio::E3)
                        .child(
                            nombre_rama(refs, c.carril, t)
                                .flex_1()
                                .when(c.refs.iter().any(|r| r == actual), |d| {
                                    d.font_weight(FontWeight::BOLD)
                                }),
                        )
                        .child(marca),
                )
                .child(div().flex().child(asunto))
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .gap(espacio::E3)
                .child(asunto)
                .child(marca)
        })
        .tooltip(pista_de(pista + "\nClic para copiar el hash"))
        .on_click(move |_, _, cx| copiar("hash", clave.clone(), cx))
        .into_any_element()
}

fn centro(caja: Bounds<Pixels>, carril: usize) -> Point<Pixels> {
    point(caja.left() + px(6. + carril as f32 * PASO), caja.center().y)
}

fn linea(a: Point<Pixels>, b: Point<Pixels>, tono: Rgba, window: &mut Window) {
    let mut p = PathBuilder::stroke(px(2.));
    p.move_to(a);
    p.line_to(b);
    if let Ok(p) = p.build() {
        window.paint_path(p, tono);
    }
}

fn curva(a: Point<Pixels>, b: Point<Pixels>, tono: Rgba, window: &mut Window) {
    if a.x == b.x {
        return linea(a, b, tono, window);
    }
    let medio = (a.y + b.y) / 2.;
    let mut p = PathBuilder::stroke(px(2.));
    p.move_to(a);
    p.cubic_bezier_to(b, point(a.x, medio), point(b.x, medio));
    if let Ok(p) = p.build() {
        window.paint_path(p, tono);
    }
}

fn punto(c: Point<Pixels>, tono: Rgba, hueco: Option<Rgba>, window: &mut Window) {
    let r = px(4.5);
    let caja = Bounds::from_corners(point(c.x - r, c.y - r), point(c.x + r, c.y + r));
    window.paint_quad(quad(
        caja,
        r,
        hueco.unwrap_or(tono),
        px(2.),
        tono,
        BorderStyle::Solid,
    ));
}
