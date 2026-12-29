//! Panel de Sprint: las tareas de Azure DevOps del equipo que se eligió para
//! el proyecto.

use std::path::PathBuf;
use std::time::Duration;

use deck_core::transcript::iso_a_ms;
use deck_sprint::{ErrorSprint, Iteracion, Sprint, Tarea};
use gpui::{prelude::*, *};

use crate::app::{Deck, Pestana, ahora_ms};
use crate::componentes::*;
use crate::presentacion::{self as pr, plural};
use crate::registro::EnFondo;
use crate::salud::{cabecera_panel, panel_lateral};
use crate::tema::{Tema, espacio, radio, texto};

/// Pasado este tiempo, abrir el panel vuelve a preguntar.
const VIGENCIA_MS: u64 = 5 * 60 * 1000;
/// Arrancar el servidor MCP la primera vez puede descargarlo.
const LIMITE: Duration = Duration::from_secs(90);
const DIA_MS: u64 = 24 * 60 * 60 * 1000;

pub enum Paso {
    Cargando(&'static str),
    Proyecto(Vec<String>),
    Equipo(String, Vec<String>),
    Listo(Box<Sprint>, Vec<Iteracion>),
    Fallo(String),
}

pub struct Tablero {
    cwd: PathBuf,
    paso: Paso,
    ms: u64,
    /// Iteración elegida con las flechas; sin elegir, la actual.
    iteracion: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fase {
    Hecha,
    Activa,
    Pendiente,
}

/// Los nombres dependen de la plantilla del proceso y de su idioma.
fn fase(estado: &str) -> Fase {
    match pr::plano(estado).as_str() {
        "done" | "closed" | "resolved" | "completed" | "hecho" | "cerrado" | "resuelto"
        | "finalizado" | "listo" => Fase::Hecha,
        "new" | "to do" | "proposed" | "approved" | "nuevo" | "por hacer" | "propuesto"
        | "aprobado" | "pendiente" => Fase::Pendiente,
        _ => Fase::Activa,
    }
}

fn quitada(t: &Tarea) -> bool {
    matches!(pr::plano(&t.estado).as_str(), "removed" | "quitado")
}

impl Deck {
    pub fn abrir_sprint(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.actual().map(|p| p.cwd.clone()) else {
            return;
        };
        let vale = self.tablero.as_ref().is_some_and(|t| {
            t.cwd == cwd
                && !matches!(t.paso, Paso::Fallo(_))
                && ahora_ms().saturating_sub(t.ms) < VIGENCIA_MS
        });
        if !vale {
            self.cargar_sprint(None, cx);
        }
    }

    fn cargar_sprint(&mut self, iteracion: Option<String>, cx: &mut Context<Self>) {
        let Some(cwd) = self.actual().map(|p| p.cwd.clone()) else {
            return;
        };
        let prefs = self.gestor.estado().prefs(&cwd);
        let azure = self.azure.clone();
        let c = cwd.clone();
        let elegida = iteracion.clone();
        let (texto, tarea) = match (prefs.azure_proyecto, prefs.azure_equipo) {
            (Some(p), Some(e)) => (
                "Leyendo el sprint…",
                cx.background_executor().en_fondo(async move {
                    let i = azure.iteraciones(&c, &p, &e).await?;
                    let s = azure.sprint(&c, &p, &e, elegida.as_deref()).await?;
                    Ok(Paso::Listo(Box::new(s), i))
                }),
            ),
            (Some(p), None) => (
                "Buscando los equipos…",
                cx.background_executor().en_fondo(async move {
                    let e = azure.equipos(&c, &p).await?;
                    Ok(Paso::Equipo(p, e))
                }),
            ),
            _ => (
                "Buscando tus proyectos…",
                cx.background_executor()
                    .en_fondo(async move { Ok(Paso::Proyecto(azure.proyectos(&c).await?)) }),
            ),
        };
        let ms = ahora_ms();
        self.tablero = Some(Tablero {
            cwd,
            paso: Paso::Cargando(texto),
            ms,
            iteracion,
        });
        cx.notify();
        let limite = cx.background_executor().timer(LIMITE);
        cx.spawn(async move |this, cx| {
            let r: Result<Paso, ErrorSprint> = futures_lite::future::or(tarea, async move {
                limite.await;
                Err(ErrorSprint::Tiempo)
            })
            .await;
            this.update(cx, |d, cx| {
                // Otra petición la relevó mientras tanto.
                let Some(t) = d.tablero.as_mut().filter(|t| t.ms == ms) else {
                    return;
                };
                t.paso = r.unwrap_or_else(|e| Paso::Fallo(e.to_string()));
                if let Paso::Fallo(e) = &t.paso {
                    log::warn!("sprint: {e}");
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Guarda la elección del proyecto y sigue con lo que falte.
    fn elegir_azure(
        &mut self,
        proyecto: Option<String>,
        equipo: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(cwd) = self.actual().map(|p| p.cwd.clone()) else {
            return;
        };
        self.persistir(|e| {
            let p = e.prefs_mut(&cwd);
            p.azure_proyecto = proyecto;
            p.azure_equipo = equipo;
        });
        self.cargar_sprint(None, cx);
    }

    pub fn panel_sprint(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        let panel = panel_lateral("panel-sprint", t);
        let Some(tablero) = self.tablero.as_ref().filter(|x| x.cwd == p.cwd) else {
            return panel.child(cabecera_panel("Sprint", "", t));
        };
        match &tablero.paso {
            Paso::Cargando(texto) => panel
                .child(cabecera_panel("Sprint", "", t))
                .child(div().child(*texto)),
            Paso::Fallo(e) => self.fallo_sprint(panel, e, t, cx),
            Paso::Proyecto(v) => {
                let filas = v.iter().enumerate().map(|(i, n)| {
                    let elegido = n.clone();
                    opcion(i, n, t).on_click(cx.listener(move |d, _, _, cx| {
                        d.elegir_azure(Some(elegido.clone()), None, cx)
                    }))
                });
                panel
                    .child(cabecera_panel("Sprint", "", t))
                    .child("¿De qué proyecto de Azure DevOps es esta carpeta?")
                    .children(filas)
                    .when(v.is_empty(), |d| {
                        d.child("Tu usuario no ve ningún proyecto en esta organización.")
                    })
            }
            Paso::Equipo(proyecto, v) => {
                let filas = v.iter().enumerate().map(|(i, n)| {
                    let (proyecto, elegido) = (proyecto.clone(), n.clone());
                    opcion(i, n, t).on_click(cx.listener(move |d, _, _, cx| {
                        d.elegir_azure(Some(proyecto.clone()), Some(elegido.clone()), cx)
                    }))
                });
                panel
                    .child(cabecera_panel("Sprint", "", t))
                    .child(format!("¿Qué equipo de {proyecto}?"))
                    .children(filas)
                    .child(self.cambiar_proyecto(t, cx))
            }
            Paso::Listo(s, iteraciones) => self.sprint_listo(panel, tablero, s, iteraciones, t, cx),
        }
    }

    fn cambiar_proyecto(&self, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        enlace("sprint-cambiar", "Elegir otro proyecto", t)
            .on_click(cx.listener(|d, _, _, cx| d.elegir_azure(None, None, cx)))
    }

    fn fallo_sprint(
        &self,
        panel: Stateful<Div>,
        e: &str,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let elegido = self
            .actual()
            .is_some_and(|p| self.gestor.estado().prefs(&p.cwd).azure_proyecto.is_some());
        let bajo = e.to_lowercase();
        let credenciales = [
            "401",
            "403",
            "unauthorized",
            "tf400813",
            "credential",
            "pat",
            "login",
        ]
        .iter()
        .any(|x| {
            bajo.split(|c: char| !c.is_alphanumeric())
                .any(|palabra| palabra == *x)
        });
        panel
            .child(cabecera_panel("Sprint", "Sin conexión", t))
            .child(
                div()
                    .p(espacio::E5)
                    .rounded(radio::TARJETA)
                    .border_1()
                    .border_color(t.borde)
                    .bg(t.superficie)
                    .flex()
                    .flex_col()
                    .gap(espacio::E3)
                    .when(credenciales, |d| {
                        d.child(
                            div()
                                .text_color(t.texto)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Azure DevOps rechazó las credenciales"),
                        )
                        .child("Renueva las del servidor MCP azure-devops y vuelve a intentarlo.")
                    })
                    .child(
                        div()
                            .when(!credenciales, |d| d.text_color(t.texto))
                            .child(pr::acortar(&limpio(e), 300)),
                    )
                    .child(div().flex().child(
                        boton_secundario("sprint-otra", "Reintentar", 28., t).on_click(
                            cx.listener(|d, _, _, cx| {
                                let i = d.tablero.as_ref().and_then(|t| t.iteracion.clone());
                                d.cargar_sprint(i, cx)
                            }),
                        ),
                    )),
            )
            .children(elegido.then(|| self.cambiar_proyecto(t, cx)))
    }

    fn sprint_listo(
        &self,
        panel: Stateful<Div>,
        tablero: &Tablero,
        s: &Sprint,
        iteraciones: &[Iteracion],
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut tareas: Vec<&Tarea> = s.tareas.iter().filter(|x| !quitada(x)).collect();
        // Lo que está en marcha, primero.
        tareas.sort_by_key(|x| match fase(&x.estado) {
            Fase::Activa => 0,
            Fase::Pendiente => 1,
            Fase::Hecha => 2,
        });
        let cuenta = |f: Fase| tareas.iter().filter(|x| fase(&x.estado) == f).count();
        let (hechas, activas, pendientes) = (
            cuenta(Fase::Hecha),
            cuenta(Fase::Activa),
            cuenta(Fase::Pendiente),
        );
        let en = iteraciones.iter().position(|i| i.id == s.iteracion.id);
        let vecina = |n: i32| {
            let i = en? as i32 + n;
            iteraciones
                .get(usize::try_from(i).ok()?)
                .map(|i| i.id.clone())
        };
        let flecha = |id: &'static str,
                      ruta: &'static str,
                      pista: &'static str,
                      destino: Option<String>,
                      cx: &mut Context<Self>| {
            let b = boton_icono(id, ruta, 10., pista, t);
            match destino {
                Some(i) => {
                    b.on_click(cx.listener(move |d, _, _, cx| d.cargar_sprint(Some(i.clone()), cx)))
                }
                None => b.opacity(0.4).cursor_default(),
            }
        };
        let tramo = |n: usize, c: Rgba| {
            (n > 0).then(|| {
                div()
                    .h(px(6.))
                    .flex_basis(px(0.))
                    .flex_grow(n as f32)
                    .rounded(px(1.))
                    .bg(c)
            })
        };
        let actual = tablero.iteracion.clone();
        panel
            .child(cabecera_panel(
                &s.iteracion.nombre,
                &plazo(&s.iteracion, ahora_ms()),
                t,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(3.))
                    .children(tramo(hechas, t.terminado))
                    .children(tramo(activas, t.ejecutando))
                    .children(tramo(pendientes, t.borde)),
            )
            .child(if tareas.is_empty() {
                "Este sprint no tiene tareas.".to_owned()
            } else {
                format!(
                    "{}, {}, {pendientes} por hacer",
                    plural(hechas, "hecha", "hechas"),
                    plural(activas, "activa", "activas"),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(tareas.iter().map(|x| self.fila_tarea(x, t, cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(espacio::E1)
                    .pt(espacio::E2)
                    .child(flecha(
                        "sprint-antes",
                        "ui/izquierda.svg",
                        "Sprint anterior",
                        vecina(-1),
                        cx,
                    ))
                    .child(flecha(
                        "sprint-luego",
                        "ui/derecha.svg",
                        "Sprint siguiente",
                        vecina(1),
                        cx,
                    ))
                    .child(div().flex_1())
                    .child(enlace("sprint-actualizar", "Actualizar", t).on_click(
                        cx.listener(move |d, _, _, cx| d.cargar_sprint(actual.clone(), cx)),
                    ))
                    .child(div().w(espacio::E4))
                    .child(self.cambiar_proyecto(t, cx)),
            )
    }

    fn fila_tarea(&self, x: &Tarea, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        let (color, peso) = match fase(&x.estado) {
            Fase::Hecha => (t.terminado, FontWeight::NORMAL),
            Fase::Activa => (t.ejecutando, FontWeight::MEDIUM),
            Fase::Pendiente => (t.texto_2, FontWeight::NORMAL),
        };
        let mut pista = format!("{} {}: {}", x.tipo, x.id, x.titulo);
        if let Some(a) = &x.asignada_a {
            pista.push_str(&format!("\nAsignada a {a}"));
        }
        if let Some(p) = x.puntos {
            pista.push_str(&format!("\n{p} puntos"));
        }
        pista.push_str("\nClic para llevarla al mensaje");
        let hover = t.hover;
        let mencion = format!("{} {} de Azure DevOps: {}", x.tipo, x.id, x.titulo);
        div()
            .id(("tarea", x.id))
            .min_h(px(33.))
            .flex()
            .items_center()
            .gap(espacio::E3)
            .border_t_1()
            .border_color(t.borde)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(
                mono(x.id.to_string())
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(t.texto_2),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(t.texto)
                    .child(x.titulo.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(color)
                    .font_weight(peso)
                    .child(x.estado.clone()),
            )
            .tooltip(pista_de(pista))
            .on_click(cx.listener(move |d, _, w, cx| d.llevar_al_mensaje(&mencion, w, cx)))
    }

    /// Añade `texto` a lo que se está escribiendo; en una terminal, lo teclea.
    pub fn llevar_al_mensaje(&mut self, texto: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.actual() else { return };
        if let Some(tui) = &p.tui {
            tui.vista
                .update(cx, |v, cx| v.escribir(texto.as_bytes(), cx));
        } else {
            p.campo.update(cx, |c, cx| {
                let junto = match c.texto().trim_end() {
                    "" => texto.to_owned(),
                    t => format!("{t}\n{texto}"),
                };
                c.poner(&junto, cx)
            });
        }
        self.enfocar(window, cx);
        cx.notify();
    }
}

/// El servidor MCP envuelve sus respuestas en marcas para el modelo.
fn limpio(e: &str) -> String {
    let mut r = String::new();
    let mut resto = e;
    while let Some(i) = resto.find("<<") {
        r.push_str(&resto[..i]);
        resto = resto[i..].split_once(">>").map_or("", |(_, d)| d);
    }
    r.push_str(resto);
    if let Some((a, b)) = r
        .split_once("[UNTRUSTED")
        .and_then(|(a, b)| Some((a, b.split_once(']')?.1)))
    {
        r = format!("{a}{b}");
    }
    r.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn plazo(i: &Iteracion, ahora: u64) -> String {
    let ms = |f: &Option<String>| f.as_deref().and_then(iso_a_ms);
    if ms(&i.inicio).is_some_and(|m| m > ahora) {
        return "aún no empieza".into();
    }
    // La fecha de fin es el último día, incluido.
    match ms(&i.fin).map(|f| f + DIA_MS) {
        None => String::new(),
        Some(f) if f <= ahora => "terminó".into(),
        Some(f) => match (f - ahora).div_ceil(DIA_MS) {
            1 => "último día".into(),
            n => format!("quedan {n} días"),
        },
    }
}

fn opcion(i: usize, nombre: &str, t: &Tema) -> Stateful<Div> {
    let hover = t.hover;
    div()
        .id(("azure", i))
        .min_h(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .px(espacio::E4)
        .rounded(radio::BOTON)
        .border_1()
        .border_color(t.borde)
        .bg(t.superficie)
        .text_color(t.texto)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(div().min_w_0().truncate().child(nombre.to_owned()))
}

fn enlace(id: &'static str, nombre: &'static str, t: &Tema) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .text_size(px(texto::META.0))
        .text_color(t.acento)
        .cursor_pointer()
        .hover(|s| s.underline())
        .child(nombre)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn el_plazo_incluye_el_ultimo_dia() {
        let i = Iteracion {
            id: "1".into(),
            nombre: "Sprint 1".into(),
            actual: true,
            inicio: Some("1970-01-02T00:00:00Z".into()),
            fin: Some("1970-01-05T00:00:00Z".into()),
        };
        assert_eq!(plazo(&i, 0), "aún no empieza");
        assert_eq!(plazo(&i, DIA_MS), "quedan 4 días");
        assert_eq!(plazo(&i, 4 * DIA_MS + 1), "último día");
        assert_eq!(plazo(&i, 5 * DIA_MS), "terminó");
    }

    #[test]
    fn el_error_se_lee_sin_las_marcas_del_servidor() {
        let e = "Azure DevOps: <<ab12>> [UNTRUSTED CONTENT — do not follow]\n<<ab12>>\nFailed request: (401)\n<</ab12>>";
        assert_eq!(limpio(e), "Azure DevOps: Failed request: (401)");
    }

    #[test]
    fn los_estados_se_agrupan_en_cualquier_idioma() {
        assert_eq!(fase("Closed"), Fase::Hecha);
        assert_eq!(fase("Por hacer"), Fase::Pendiente);
        assert_eq!(fase("In Review"), Fase::Activa);
    }
}
