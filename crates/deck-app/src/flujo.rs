//! Vista Flujo: el árbol de agentes con una llamada por agente, un agente
//! abierto con sus últimas llamadas y el visor de archivos.

use std::collections::HashSet;
use std::path::Path;

use deck_core::{Actividad, Agente, EstadoTarjeta, PRINCIPAL, Tarjeta};
use gpui::{prelude::*, *};

use crate::app::{Deck, Pestana, Seleccion, Visor, ahora_ms};
use crate::barra::Desplazable as _;
use crate::componentes::*;
use crate::preferencias::{ZOOM_MAX, ZOOM_MIN};
use crate::presentacion::{self as pr, Tipo};
use crate::tema::{Estado, Tema, fuente};
use crate::texto_sel;

// ---------------------------------------------------------------- disposición

const X_PRINCIPAL: f32 = 14.;
const ANCHO_PRINCIPAL: f32 = 144.;
const ALTO_PRINCIPAL: f32 = 72.;
const X_COLUMNA: f32 = 190.;
const ANCHO_AGENTE: f32 = 208.;
const ANCHO_LLAMADA: f32 = 212.;
const ALTO_NODO: f32 = 70.;
const ALTO_MAS: f32 = 44.;
const HUECO: f32 = 32.;
const PASO: f32 = 84.;
const ARRIBA: f32 = 24.;
/// El principal se centra respecto a sus agentes, pero sin salirse de la
/// primera pantalla cuando son muchos.
const Y_PRINCIPAL_MAX: f32 = 250.;
/// Agentes que se dibujan antes de resumir el resto en un nodo.
const AGENTES_VISIBLES: usize = 6;

#[derive(Debug, PartialEq)]
struct Nodo {
    id: String,
    padre: String,
    x: f32,
    y: f32,
}

#[derive(Debug, PartialEq)]
struct Disposicion {
    y_principal: f32,
    agentes: Vec<Nodo>,
    x_llamadas: f32,
    /// Agentes que no caben y dónde va el nodo que los resume.
    ocultos: usize,
    y_ocultos: f32,
    ancho: f32,
    alto: f32,
}

fn x_nivel(nivel: usize) -> f32 {
    X_COLUMNA + (nivel - 1) as f32 * (ANCHO_AGENTE + HUECO)
}

fn disponer(a: &Actividad, todos: bool, fuera: &HashSet<String>) -> Disposicion {
    let subagentes: Vec<&Agente> = a
        .agentes
        .iter()
        .filter(|g| g.id != PRINCIPAL && !fuera.contains(&g.id))
        .collect();
    // Primero los vivos; los terminados completan el cupo, del más reciente al
    // más viejo. Un hijo visible obliga a mostrar a su padre.
    let mut visibles: HashSet<&str> = HashSet::new();
    let vivos = subagentes.iter().filter(|g| pr::vivo(g));
    let terminados = subagentes.iter().rev().filter(|g| !pr::vivo(g));
    for g in vivos.chain(terminados) {
        if !todos && !pr::vivo(g) && visibles.len() >= AGENTES_VISIBLES {
            break;
        }
        let mut actual = Some(*g);
        while let Some(x) = actual.filter(|x| x.id != PRINCIPAL) {
            if !visibles.insert(&x.id) {
                break;
            }
            actual = x.padre.as_deref().and_then(|p| a.agente(p));
        }
    }

    let mut d = Disposicion {
        y_principal: ARRIBA,
        agentes: Vec::new(),
        x_llamadas: X_COLUMNA,
        ocultos: subagentes.len() - visibles.len(),
        y_ocultos: 0.,
        ancho: 0.,
        alto: 0.,
    };
    let mut y = ARRIBA;
    if pr::llamada_visible(a, PRINCIPAL).is_some() {
        y += PASO;
    }
    let mut nivel_max = 0;
    let mut pila: Vec<(&Agente, usize)> = Vec::new();
    let hijos = |id: &str| -> Vec<&Agente> {
        let mut h: Vec<_> = a
            .agentes
            .iter()
            .filter(|g| g.padre.as_deref() == Some(id) && visibles.contains(g.id.as_str()))
            .collect();
        h.reverse();
        h
    };
    pila.extend(hijos(PRINCIPAL).into_iter().map(|g| (g, 1)));
    while let Some((g, nivel)) = pila.pop() {
        nivel_max = nivel_max.max(nivel);
        d.agentes.push(Nodo {
            id: g.id.clone(),
            padre: g.padre.clone().unwrap_or_else(|| PRINCIPAL.into()),
            x: x_nivel(nivel),
            y,
        });
        y += PASO;
        pila.extend(hijos(&g.id).into_iter().map(|h| (h, nivel + 1)));
    }
    if d.ocultos > 0 {
        d.y_ocultos = y;
        nivel_max = nivel_max.max(1);
        y += ALTO_MAS + (PASO - ALTO_NODO);
    }
    d.x_llamadas = x_nivel(nivel_max + 1);
    let fin = (y - (PASO - ALTO_NODO)).max(ARRIBA + ALTO_NODO);
    d.y_principal = ((ARRIBA + fin - ALTO_PRINCIPAL) / 2.).clamp(ARRIBA - 1., Y_PRINCIPAL_MAX);
    d.ancho = d.x_llamadas + ANCHO_LLAMADA + X_PRINCIPAL;
    d.alto = fin.max(d.y_principal + ALTO_PRINCIPAL) + 60.;
    d
}

struct Arista {
    desde: (f32, f32),
    hasta: (f32, f32),
    /// Hasta dónde llega la curva; el resto es recto. Así una conexión que
    /// salta columnas no pasa por detrás de otros nodos.
    curva: f32,
    color: Rgba,
    trazo: Option<[f32; 2]>,
}

fn pintar_aristas(aristas: Vec<Arista>, z: f32, fondo: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |caja, _, window, _| {
            for a in aristas {
                let p = |(x, y): (f32, f32)| point(caja.left() + px(x * z), caja.top() + px(y * z));
                let (i, f) = (p(a.desde), p(a.hasta));
                let c = point(caja.left() + px(a.curva * z), f.y);
                let medio = (i.x + c.x) / 2.;
                let mut b = PathBuilder::stroke(px(2. * z));
                if let Some([lleno, hueco]) = a.trazo {
                    b = b.dash_array(&[px(lleno * z), px(hueco * z)]);
                }
                b.move_to(i);
                b.cubic_bezier_to(c, point(medio, i.y), point(medio, f.y));
                if f.x > c.x {
                    b.line_to(f);
                }
                if let Ok(camino) = b.build() {
                    window.paint_path(camino, a.color);
                }
                for (c, relleno) in [(i, fondo), (f, a.color)] {
                    let r = px(4. * z);
                    window.paint_quad(quad(
                        Bounds::new(point(c.x - r, c.y - r), size(r * 2., r * 2.)),
                        r,
                        relleno,
                        px(2. * z),
                        a.color,
                        BorderStyle::Solid,
                    ));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

fn puntos(color: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |caja, _, window, _| {
            let mut y = caja.top() + px(0.5);
            while y < caja.bottom() {
                let mut x = caja.left() + px(0.5);
                while x < caja.right() {
                    window.paint_quad(
                        fill(Bounds::new(point(x, y), size(px(2.), px(2.))), color)
                            .corner_radii(px(1.)),
                    );
                    x += px(20.);
                }
                y += px(20.);
            }
        },
    )
    .absolute()
    .size_full()
}

/// Borde, y color y trazo de la conexión, según el estado de la llamada.
fn color_llamada(e: Estado, t: &Tema) -> (Rgba, Rgba, Option<[f32; 2]>) {
    match e {
        Estado::Ejecutando | Estado::Pensando => (t.ejecutando, t.ejecutando, Some([5., 5.])),
        Estado::EsperaPermiso => (t.espera, t.espera, Some([5., 5.])),
        Estado::Error => (t.error, t.error, None),
        Estado::Terminado | Estado::EnCola => (t.borde, t.borde_fuerte, None),
    }
}

fn color_resultado(e: Estado, t: &Tema) -> Rgba {
    match e {
        Estado::Terminado | Estado::EnCola => t.texto_2,
        _ => t.estado(e),
    }
}

/// Primera línea de una llamada: «MCP github», «Bash en tu equipo».
fn etiqueta(tipo: Tipo, destino: String, z: f32, t: &Tema) -> Div {
    div()
        .flex()
        .gap(px(4. * z))
        .min_w_0()
        .text_size(px(12. * z))
        .line_height(px(16. * z))
        .text_color(t.texto_2)
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color_tipo(tipo, t))
                .child(tipo.nombre()),
        )
        .child(div().min_w_0().truncate().child(destino))
}

pub fn puede_ver_archivo(t: &Tarjeta) -> bool {
    pr::ruta_de(&t.entrada).is_some()
}

impl Deck {
    pub fn vista_flujo(&self, p: &Pestana, a: &Actividad, t: &Tema, cx: &mut Context<Self>) -> Div {
        let base = div().flex_1().min_w_0().flex().flex_col();
        if let Some(v) = &p.visor {
            return base.child(self.visor(v, t, cx));
        }
        let abierto = p.agente_abierto.as_deref().and_then(|id| a.agente(id));
        let base = base.child(self.cabecera_flujo(p, a, abierto, t, cx));
        match abierto {
            Some(g) => base.child(self.flujo_agente(p, a, g, t, cx)),
            None => base.child(self.arbol(p, a, t, cx)).children(
                p.seleccion
                    .as_ref()
                    .map(|s| self.panel_llamada(p, a, s, t, cx)),
            ),
        }
    }

    fn cabecera_flujo(
        &self,
        p: &Pestana,
        a: &Actividad,
        abierto: Option<&Agente>,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut camino = div().flex().items_center().gap(px(7.)).min_w_0();
        match abierto {
            None => {}
            Some(g) => {
                let mut cadena = vec![g];
                while let Some(x) = cadena
                    .last()
                    .and_then(|g| g.padre.as_deref())
                    .and_then(|p| a.agente(p))
                    .filter(|x| x.id != PRINCIPAL && cadena.len() < 8)
                {
                    cadena.push(x);
                }
                camino = camino.child(
                    div()
                        .id("miga-sesion")
                        .flex_none()
                        .cursor_pointer()
                        .text_color(t.texto_2)
                        .hover(|s| s.text_color(t.acento))
                        .child("Sesión completa")
                        .on_click(cx.listener(|d, _, _, cx| d.abrir_agente(None, cx))),
                );
                for (i, x) in cadena.iter().enumerate().rev() {
                    let id = x.id.clone();
                    camino = camino.child(icono("ui/derecha.svg", 10., t.texto_2)).child(
                        div()
                            .id(("miga", i))
                            .min_w_0()
                            .truncate()
                            .child(pr::nombre_agente(x))
                            .when(i == 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .when(i > 0, |d| {
                                d.cursor_pointer()
                                    .text_color(t.texto_2)
                                    .on_click(cx.listener(move |d, _, _, cx| {
                                        d.abrir_agente(Some(id.clone()), cx)
                                    }))
                            }),
                    );
                }
            }
        }
        div()
            .h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(18.))
            .px(px(18.))
            .border_b_1()
            .border_color(t.borde)
            .child(self.selector_vista(p, t, cx))
            .child(camino)
            .child(div().flex_1())
            .children(abierto.and_then(|g| self.boton_detener(a, g, t, cx)))
            .when(abierto.is_none(), |d| d.children(self.cifras(p, a, t)))
    }

    /// Totales por tipo. Tras retomar, de las llamadas viejas solo se sabe
    /// cuántas fueron.
    fn cifras(&self, p: &Pestana, a: &Actividad, t: &Tema) -> Option<Stateful<Div>> {
        let cuantas = |tipo: Tipo| p.vistazos.values().filter(|v| v.tipo == tipo).count();
        let total: u64 = a.agentes.iter().map(|g| g.llamadas_totales).sum();
        let total = (total as usize).max(p.vistazos.len());
        if total == 0 {
            return None;
        }
        let mut detalle: Vec<String> = [Tipo::Mcp, Tipo::Api, Tipo::Bash, Tipo::Archivo]
            .into_iter()
            .map(|tipo| (tipo, cuantas(tipo)))
            .filter(|(_, n)| *n > 0)
            .map(|(tipo, n)| format!("{}: {n}", tipo.nombre()))
            .collect();
        if total > p.vistazos.len() {
            detalle.push(format!("Anteriores: {}", total - p.vistazos.len()));
        }
        Some(
            div()
                .id("cifras")
                .flex_none()
                .text_size(px(12.))
                .text_color(t.texto_2)
                .child(pr::plural(total, "llamada", "llamadas"))
                .tooltip(pista_de(detalle.join("\n"))),
        )
    }

    // ------------------------------------------------------------ árbol

    fn arbol(&self, p: &Pestana, a: &Actividad, t: &Tema, cx: &mut Context<Self>) -> Div {
        let z = p.zoom;
        let d = disponer(a, p.todos, &self.agentes_fuera(p, a));
        let ahora = ahora_ms();
        let mut aristas = Vec::new();
        let mut nodos: Vec<AnyElement> = Vec::new();

        let salida_principal = (
            X_PRINCIPAL + ANCHO_PRINCIPAL,
            d.y_principal + ALTO_PRINCIPAL / 2.,
        );
        if let Some(g) = a.agente(PRINCIPAL) {
            nodos.push(self.nodo_principal(p, a, g, d.y_principal, t, cx));
        }
        if let Some(c) = pr::llamada_visible(a, PRINCIPAL) {
            let (estado, _) = pr::estado_tarjeta(c.estado);
            let (_, color, trazo) = color_llamada(estado, t);
            aristas.push(Arista {
                desde: salida_principal,
                hasta: (d.x_llamadas, ARRIBA + ALTO_NODO / 2.),
                curva: X_COLUMNA,
                color,
                trazo,
            });
            nodos.push(self.nodo_llamada(p, c, (d.x_llamadas, ARRIBA), ahora, t, cx));
        }
        for n in &d.agentes {
            let Some(g) = a.agente(&n.id) else { continue };
            let medio = n.y + ALTO_NODO / 2.;
            let desde = match d.agentes.iter().find(|x| x.id == n.padre) {
                Some(x) => (x.x + ANCHO_AGENTE, x.y + ALTO_NODO / 2.),
                None => salida_principal,
            };
            aristas.push(Arista {
                desde,
                hasta: (n.x, medio),
                curva: n.x,
                color: t.borde_fuerte,
                trazo: None,
            });
            nodos.push(self.nodo_agente(p, a, g, (n.x, n.y), t, cx));
            if let Some(c) = pr::llamada_visible(a, &n.id) {
                let (estado, _) = pr::estado_tarjeta(c.estado);
                let (_, color, trazo) = color_llamada(estado, t);
                aristas.push(Arista {
                    desde: (n.x + ANCHO_AGENTE, medio),
                    hasta: (d.x_llamadas, medio),
                    curva: d.x_llamadas,
                    color,
                    trazo,
                });
                nodos.push(self.nodo_llamada(p, c, (d.x_llamadas, n.y), ahora, t, cx));
            }
        }
        if d.ocultos > 0 {
            aristas.push(Arista {
                desde: salida_principal,
                hasta: (X_COLUMNA, d.y_ocultos + ALTO_MAS / 2.),
                curva: X_COLUMNA,
                color: t.borde_fuerte,
                trazo: Some([3., 5.]),
            });
        }
        if d.ocultos > 0 || p.todos {
            let (y, texto) = if p.todos {
                (d.alto - 50., "Mostrar menos".to_owned())
            } else {
                (
                    d.y_ocultos,
                    format!(
                        "{} más",
                        pr::plural(d.ocultos, "agente terminado", "agentes terminados")
                    ),
                )
            };
            nodos.push(
                nodo("mas-agentes", (X_COLUMNA, y), (ANCHO_AGENTE, ALTO_MAS), z)
                    .justify_center()
                    .border(px(1.5 * z))
                    .border_dashed()
                    .border_color(t.borde_fuerte)
                    .bg(t.fondo)
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13. * z))
                    .hover(|s| s.bg(t.hover))
                    .child(texto)
                    .on_click(cx.listener(|d, _, _, cx| {
                        if let Some(p) = d.actual_mut() {
                            p.todos = !p.todos;
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        let solo = a.agentes.len() == 1 && pr::llamada_visible(a, PRINCIPAL).is_none();
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .child(puntos(t.borde))
            .child(
                div()
                    .id("lienzo")
                    .absolute()
                    .inset_0()
                    .overflow_scroll()
                    .child(
                        div()
                            .relative()
                            .w(px(d.ancho * z))
                            .h(px(d.alto * z))
                            .child(pintar_aristas(aristas, z, t.fondo))
                            .children(nodos),
                    ).con_barra().en_los_dos_ejes(),
            )
            .child(
                div()
                    .absolute()
                    .left(px(16.))
                    .bottom(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_size(px(12.))
                    .text_color(t.texto_2)
                    .child(self.control_zoom(z, t, cx))
                    .child(div().px(px(4.)).rounded(px(4.)).bg(t.fondo).map(|d| {
                        match self.linea_antiguos(p, a, t, cx) {
                            Some(l) => d.child(l),
                            None => d.child(if solo {
                                "Aquí aparece cada agente con su última llamada en cuanto empiece a trabajar"
                            } else {
                                "Una llamada por agente: la que hace ahora o la última que hizo"
                            }),
                        }
                    })),
            )
    }

    fn control_zoom(&self, z: f32, t: &Tema, cx: &mut Context<Self>) -> Div {
        let paso = |id: &'static str, texto: &'static str, delta: f32, cx: &mut Context<Self>| {
            div()
                .id(id)
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(15.))
                .cursor_pointer()
                .hover(|s| s.text_color(t.acento))
                .child(texto)
                .on_click(cx.listener(move |d, _, _, cx| {
                    if let Some(p) = d.actual_mut() {
                        let z = ((p.zoom + delta) * 10.).round() / 10.;
                        p.zoom = z.clamp(ZOOM_MIN, ZOOM_MAX);
                    }
                    d.guardar_disposicion(cx);
                    cx.notify();
                }))
        };
        div()
            .flex()
            .items_center()
            .h(px(30.))
            .rounded(px(6.))
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .child(paso("alejar", "−", -0.1, cx))
            .child(mono(format!("{:.0} %", z * 100.)))
            .child(paso("acercar", "+", 0.1, cx))
    }

    fn nodo_principal(
        &self,
        p: &Pestana,
        a: &Actividad,
        g: &Agente,
        y: f32,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let z = p.zoom;
        let (e, nombre) = pr::estado_agente(a, g, p.detenida);
        nodo(
            "nodo-principal",
            (X_PRINCIPAL, y),
            (ANCHO_PRINCIPAL, ALTO_PRINCIPAL),
            z,
        )
        .flex_col()
        .items_start()
        .justify_center()
        .gap(px(2. * z))
        .px(px(12. * z))
        .border(px(1.5 * z))
        .border_color(borde_agente(e, t))
        .bg(t.fondo_celda(e))
        .hover(|s| s.border_color(t.acento))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8. * z))
                .child(simbolo(e, 15. * z, t, cx))
                .child(
                    div()
                        .text_size(px(13. * z))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Principal"),
                ),
        )
        .child(
            div()
                .w_full()
                .truncate()
                .text_size(px(12. * z))
                .line_height(px(16. * z))
                .text_color(color_resultado(e, t))
                .child(nombre),
        )
        .child(
            div()
                .w_full()
                .truncate()
                .text_size(px(12. * z))
                .line_height(px(16. * z))
                .text_color(t.texto_2)
                .child(
                    [
                        a.salud.modelo.as_deref().map(pr::nombre_modelo),
                        (a.salud.turnos > 0)
                            .then(|| pr::plural(a.salud.turnos as usize, "turno", "turnos")),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", "),
                ),
        )
        .on_click(cx.listener(|d, _, _, cx| d.abrir_agente(Some(PRINCIPAL.into()), cx)))
        .into_any_element()
    }

    fn nodo_agente(
        &self,
        p: &Pestana,
        a: &Actividad,
        g: &Agente,
        en: (f32, f32),
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let z = p.zoom;
        let (e, nombre) = pr::estado_agente(a, g, p.detenida);
        let id = g.id.clone();
        let detalle = match &g.tipo {
            Some(x) if g.descripcion.is_some() => format!("{nombre} · {x}"),
            _ => nombre.to_owned(),
        };
        nodo(
            SharedString::from(format!("agente-{}", g.id)),
            en,
            (ANCHO_AGENTE, ALTO_NODO),
            z,
        )
        .flex_col()
        .items_start()
        .justify_center()
        .gap(px(3. * z))
        .px(px(12. * z))
        .border(px(1.5 * z))
        .border_color(borde_agente(e, t))
        .bg(t.superficie)
        .hover(|s| s.border_color(t.acento))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8. * z))
                .child(simbolo(e, 15. * z, t, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13. * z))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(pr::nombre_agente(g)),
                ),
        )
        .child(
            div()
                .w_full()
                .truncate()
                .text_size(px(12. * z))
                .line_height(px(16. * z))
                .text_color(t.texto_2)
                .child(detalle),
        )
        .on_click(cx.listener(move |d, _, _, cx| d.abrir_agente(Some(id.clone()), cx)))
        .into_any_element()
    }

    fn nodo_llamada(
        &self,
        p: &Pestana,
        c: &Tarjeta,
        en: (f32, f32),
        ahora: u64,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let z = p.zoom;
        let (tipo, destino, llamada) = pr::resumir(c, &p.cwd);
        let (e, _) = pr::estado_tarjeta(c.estado);
        let (borde, _, _) = color_llamada(e, t);
        let elegida = p.seleccion.as_ref().is_some_and(|s| s.tarjeta.id == c.id);
        // Recién nacida: la entrada ya se ve, la respuesta aún no existe.
        let naciendo = c.estado == EstadoTarjeta::Preparando
            || (c.estado == EstadoTarjeta::Ejecutando && c.mcp.is_some());
        let id = c.id.clone();
        nodo(
            SharedString::from(format!("llamada-{}", c.id)),
            en,
            (ANCHO_LLAMADA, ALTO_NODO),
            z,
        )
        .gap(px(10. * z))
        .px(px(10. * z))
        .border(px(if naciendo { 2. } else { 1.5 } * z))
        .when(naciendo, |d| d.border_dashed())
        .border_color(borde)
        .bg(t.fondo_celda(match e {
            Estado::EsperaPermiso => e,
            _ => Estado::Terminado,
        }))
        .when(elegida, |d| {
            d.shadow(vec![BoxShadow {
                color: t.acento.into(),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(3.),
                inset: false,
            }])
        })
        .when(!elegida, |d| d.hover(|s| s.border_color(t.acento)))
        .child(ficha(tipo, 32. * z, t))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(etiqueta(tipo, destino, z, t))
                .child(
                    mono(llamada)
                        .truncate()
                        .text_size(px(12. * z))
                        .line_height(px(18. * z))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12. * z))
                        .line_height(px(16. * z))
                        .text_color(color_resultado(e, t))
                        .child(pr::resultado_corto(c, ahora)),
                ),
        )
        .child(simbolo(e, 15. * z, t, cx))
        .on_click(cx.listener(move |d, _, _, cx| d.seleccionar(&id, cx)))
        .into_any_element()
    }

    // ------------------------------------------------------------ panel de una llamada

    fn panel_llamada(
        &self,
        p: &Pestana,
        a: &Actividad,
        s: &Seleccion,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &s.tarjeta;
        let (tipo, destino, llamada) = pr::resumir(c, &p.cwd);
        let quien = a
            .agente(&c.agente)
            .map(pr::nombre_agente)
            .unwrap_or_default();
        let ahora = ahora_ms();
        let abrible = puede_ver_archivo(c);
        texto_sel::empezar(texto_sel::LLAMADA, cx);
        let contenido = match &s.diff {
            Some(l) => bloque_diff("diff-previa", l.clone(), t).flex_1().min_h_0(),
            None => entrada_y_salida(
                ("Entrada: lo que envió", "Salida: lo que recibió"),
                &c.id,
                (s.entrada.clone(), s.salida.clone()),
                !c.estado.terminada(),
                None,
                t,
                cx,
            )
            .flex_1()
            .min_h_0(),
        };
        texto_sel::acabar(cx);
        self.zona_texto(div(), texto_sel::LLAMADA, cx)
            .h(px(216.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(9.))
            .pt(px(10.))
            .px(px(18.))
            .pb(px(14.))
            .bg(t.panel)
            .border_t_1()
            .border_color(t.borde)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_none()
                            .px(px(7.))
                            .rounded(px(5.))
                            .bg(t.acento_suave)
                            .text_color(t.acento)
                            .text_size(px(12.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tipo.nombre()),
                    )
                    .child(
                        mono(match tipo {
                            Tipo::Archivo => format!("{destino} {llamada}"),
                            Tipo::Mcp => format!("{destino} / {llamada}"),
                            _ => llamada,
                        })
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(80.))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(t.texto_2)
                            .child(format!("la invocó {quien}")),
                    )
                    .child(
                        mono(pr::resultado_corto(c, ahora))
                            .flex_none()
                            .max_w(px(260.))
                            .truncate()
                            .text_size(px(12.)),
                    )
                    .when(abrible, |d| {
                        d.child(
                            boton_primario("ver-detalle", "Ver detalle", 28., t)
                                .text_size(px(12.))
                                .on_click(cx.listener(|d, _, _, cx| {
                                    let c = d
                                        .actual()
                                        .and_then(|p| p.seleccion.as_ref())
                                        .map(|s| s.tarjeta.clone());
                                    if let Some(c) = c {
                                        d.abrir_visor(&c, cx)
                                    }
                                })),
                        )
                    })
                    .child(
                        boton_icono("cerrar-llamada", "ui/cerrar.svg", 10., "Cerrar", t).on_click(
                            cx.listener(|d, _, _, cx| {
                                if let Some(p) = d.actual_mut() {
                                    p.seleccion = None;
                                }
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(contenido)
    }

    // ------------------------------------------------------------ un agente

    fn flujo_agente(
        &self,
        p: &Pestana,
        a: &Actividad,
        g: &Agente,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let ahora = ahora_ms();
        let (e, nombre) = pr::estado_agente(a, g, p.detenida);
        let llamadas: Vec<&Tarjeta> = a.llamadas(&g.id).rev().take(self.ultimas).collect();
        let dato = |k: &'static str, v: String, m: bool| {
            div().flex().justify_between().gap(px(8.)).child(k).child(
                div()
                    .text_color(t.texto)
                    .when(m, |d| d.font_family(fuente::CODIGO))
                    .child(v),
            )
        };
        let modelo = g.modelo.as_deref().or(if g.id == PRINCIPAL {
            a.salud.modelo.as_deref()
        } else {
            None
        });
        let id = g.id.clone();
        let frase = pr::frase_agente(a, g, &p.cwd, p.detenida);
        let principal = g.id == PRINCIPAL;

        let ficha_agente = div()
            .w(px(232.))
            .flex_none()
            .border(px(1.5))
            .border_color(borde_agente(e, t))
            .rounded(px(10.))
            .bg(t.superficie)
            .px(px(14.))
            .py(px(13.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(simbolo(e, 16., t, cx))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(pr::nombre_agente(g)),
                    ),
            )
            .child(div().line_height(px(19.)).child(frase))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .border_t_1()
                    .border_color(t.borde_suave)
                    .pt(px(9.))
                    .text_size(px(12.))
                    .text_color(t.texto_2)
                    .child(dato("Estado", nombre.into(), false))
                    .children(g.tipo.clone().map(|x| dato("Tipo", x, false)))
                    .child(dato(
                        "Modelo",
                        modelo.map_or("—".into(), pr::nombre_modelo),
                        false,
                    ))
                    .child(if principal {
                        dato(
                            "Contexto",
                            a.salud
                                .fraccion_contexto()
                                .map_or("—".into(), |f| format!("{:.0} %", f * 100.)),
                            true,
                        )
                    } else {
                        dato("Tokens", pr::tokens(g.tokens), true)
                    })
                    .child(dato("Llamadas", g.llamadas_totales.to_string(), true))
                    .child(if principal {
                        dato("Costo", pr::costo_sesion(a), true)
                    } else {
                        dato("Tiempo", pr::reloj(g.duracion_ms(ahora)), true)
                    }),
            )
            .child(
                boton_secundario("agente-detalle", "Ver en Detalle", 28., t)
                    .text_size(px(12.))
                    .on_click(cx.listener(move |d, _, _, cx| d.ver_detalle(id.clone(), cx))),
            );

        let mut columna = self
            .zona_texto(div(), texto_sel::FLUJO, cx)
            .id("llamadas-agente")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px(px(3.))
            .pt(px(22.))
            .pb(px(16.));
        if llamadas.is_empty() {
            columna = columna.child(
                div()
                    .text_color(t.texto_2)
                    .child("Este agente no tiene llamadas en memoria"),
            );
        }
        for (i, c) in llamadas.iter().enumerate() {
            if i > 0 {
                columna = columna.child(div().ml(px(28.)).w(px(2.)).h(px(16.)).bg(t.borde_fuerte));
            }
            // La más nueva va arriba; contando desde la primera, su fila no cambia al llegar otra.
            texto_sel::empezar(
                texto_sel::FLUJO_FIN - (g.llamadas_totales as usize).saturating_sub(i),
                cx,
            );
            columna = columna.child(self.llamada_de_agente(p, c, i == 0, ahora, t, cx));
            texto_sel::acabar(cx);
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    .child(puntos(t.borde))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_start()
                            .px(px(18.))
                            .child(div().pt(px(22.)).child(ficha_agente))
                            .child(
                                div()
                                    .w(px(41.))
                                    .h(px(66.))
                                    .flex_none()
                                    .children(llamadas.first().map(|c| {
                                        let (e, _) = pr::estado_tarjeta(c.estado);
                                        let (_, color, trazo) = color_llamada(e, t);
                                        pintar_aristas(
                                            vec![Arista {
                                                desde: (0., 56.),
                                                hasta: (44., 56.),
                                                curva: 44.,
                                                color,
                                                trazo,
                                            }],
                                            1.,
                                            t.fondo,
                                        )
                                    }))
                                    .relative(),
                            )
                            .child(columna.con_barra()),
                    ),
            )
            .child(
                div()
                    .id("llamadas-visibles")
                    .h(px(38.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(18.))
                    .text_size(px(12.))
                    .text_color(t.texto_2)
                    .tooltip(pista_de(
                        "Se guardan como máximo 8 llamadas por agente; las más antiguas se descartan",
                    ))
                    .child("Llamadas visibles por agente")
                    .child({
                        let deck = cx.weak_entity();
                        segmentos(
                            "ultimas",
                            &[(3, "3"), (5, "5"), (8, "8")],
                            self.ultimas,
                            t,
                            move |n, _, cx| {
                                deck.update(cx, |d, cx| d.elegir_ultimas(n, cx)).ok();
                            },
                        )
                    }),
            )
    }

    fn llamada_de_agente(
        &self,
        p: &Pestana,
        c: &Tarjeta,
        primera: bool,
        ahora: u64,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let (tipo, destino, llamada) = pr::resumir(c, &p.cwd);
        let (e, nombre) = pr::estado_tarjeta(c.estado);
        let (borde, _, _) = color_llamada(e, t);
        let en_curso = !c.estado.terminada();
        let abierta = p
            .plegado
            .get(&c.id)
            .copied()
            .unwrap_or(primera || en_curso || e == Estado::Error);
        let id = c.id.clone();
        let nota = if en_curso {
            format!("{nombre}, {}", pr::reloj(c.duracion_ms(ahora)))
        } else {
            pr::resultado_corto(c, ahora)
        };
        let cabecera = div()
            .id(SharedString::from(format!("fila-{}", c.id)))
            .h(px(65.))
            .flex()
            .items_center()
            .gap(px(11.))
            .px(px(12.))
            .cursor_pointer()
            .child(ficha(tipo, 34., t))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(etiqueta(tipo, destino, 1., t))
                    .child(
                        mono(llamada)
                            .truncate()
                            .line_height(px(19.))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(260.))
                    .truncate()
                    .text_size(px(12.))
                    .when(en_curso, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .text_color(color_resultado(e, t))
                    .child(nota),
            )
            .child(simbolo(e, 15., t, cx))
            .on_click(cx.listener(move |d, _, _, cx| d.plegar(id.clone(), !abierta, cx)));

        div()
            .border(px(if en_curso { 2. } else { 1.5 }))
            .border_color(borde)
            .rounded(px(10.))
            .bg(if en_curso || abierta {
                t.superficie
            } else {
                t.fondo
            })
            .child(cabecera)
            .when(abierta, |d| d.child(self.contenido_llamada(c, t, cx)))
    }

    /// Entrada y salida, o el diff si la llamada cambia un archivo.
    fn contenido_llamada(&self, c: &Tarjeta, t: &Tema, cx: &mut Context<Self>) -> Div {
        let caja = div().px(px(12.)).pb(px(12.)).flex().flex_col().gap(px(10.));
        let caja = match pr::lineas_diff(c) {
            Some(l) => caja.child(
                div()
                    .id(SharedString::from(format!("diff-{}", c.id)))
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .rounded(px(6.))
                    .child(diff_corto(&l, 80, t, cx))
                    .con_barra(),
            ),
            None => caja.child(entrada_y_salida(
                ("Lo que envió", "Lo que recibió"),
                &c.id,
                (pr::texto_entrada(c).into(), pr::texto_salida(c).into()),
                !c.estado.terminada(),
                Some(120.),
                t,
                cx,
            )),
        };
        caja.when(puede_ver_archivo(c), |d| {
            let c = c.clone();
            d.child(
                div().flex().justify_end().child(
                    boton_primario(
                        SharedString::from(format!("ver-{}", c.id)),
                        "Ver detalle",
                        28.,
                        t,
                    )
                    .text_size(px(12.))
                    .on_click(cx.listener(move |d, _, _, cx| d.abrir_visor(&c, cx))),
                ),
            )
        })
    }

    // ------------------------------------------------------------ visor

    pub fn visor(&self, v: &Visor, t: &Tema, cx: &mut Context<Self>) -> Div {
        let (mas, menos) = pr::conteo(&v.cambios);
        let lineas = if v.ver_completo {
            v.completo.clone()
        } else {
            Some(v.cambios.clone())
        };
        let ruta = v.ruta.clone();
        let deck = cx.weak_entity();
        let mensaje = |texto: String| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.texto_2)
                .child(texto)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pl(px(18.))
                    .pr(px(12.))
                    .child(
                        boton_secundario("volver", "Volver al flujo", 30., t).on_click(
                            cx.listener(|d, _, _, cx| {
                                if let Some(p) = d.actual_mut() {
                                    p.visor = None;
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(div().flex_1())
                    .child(segmentos(
                        "visor-modo",
                        &[(false, "Cambios"), (true, "Archivo completo")],
                        v.ver_completo,
                        t,
                        move |c, _, cx| {
                            deck.update(cx, |d, cx| d.ver_completo(c, cx)).ok();
                        },
                    ))
                    .child(
                        boton_secundario("editor", "Abrir en el editor", 30., t)
                            .on_click(move |_, _, cx| cx.open_with_system(&ruta)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(11.))
                    .px(px(18.))
                    .pt(px(4.))
                    .pb(px(12.))
                    .child(ficha(Tipo::Archivo, 28., t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                mono(v.titulo.clone())
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(t.texto_2)
                                    .child(v.quien.clone()),
                            ),
                    )
                    .child(mas_menos(mas, menos, t)),
            )
            .child(match (lineas, &v.error) {
                (_, Some(e)) if v.ver_completo => {
                    mensaje(format!("No se pudo leer el archivo: {e}"))
                }
                (Some(l), _) if l.is_empty() => mensaje(if v.ver_completo {
                    "El archivo está vacío".into()
                } else {
                    "Esta llamada no cambió el archivo".into()
                }),
                (Some(l), _) => bloque_diff(
                    if v.ver_completo {
                        "visor-completo"
                    } else {
                        "visor-cambios"
                    },
                    l,
                    t,
                )
                .flex_1()
                .min_h_0()
                .mx(px(18.))
                .mb(px(16.)),
                (None, _) => mensaje("Leyendo el archivo…".into()),
            })
    }
}

fn borde_agente(e: Estado, t: &Tema) -> Rgba {
    match e {
        Estado::EsperaPermiso => t.espera,
        Estado::Error => t.error,
        _ => t.borde_fuerte,
    }
}

fn nodo(id: impl Into<ElementId>, (x, y): (f32, f32), (w, h): (f32, f32), z: f32) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .left(px(x * z))
        .top(px(y * z))
        .w(px(w * z))
        .h(px(h * z))
        .flex()
        .items_center()
        .rounded(px(10. * z))
        .cursor_pointer()
}

fn entrada_y_salida(
    (titulo_e, titulo_s): (&'static str, &'static str),
    id: &str,
    (entrada, salida): (SharedString, SharedString),
    en_curso: bool,
    alto: Option<f32>,
    t: &Tema,
    cx: &App,
) -> Div {
    let columna = |titulo: &'static str, clave: &str, texto: SharedString, apagado: bool| {
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(t.texto_2)
                    .child(titulo),
            )
            .child(
                bloque_texto(
                    SharedString::from(format!("{clave}-{id}")),
                    texto,
                    apagado,
                    t,
                    cx,
                )
                .map(|d| match alto {
                    Some(h) => d.h(px(h)),
                    None => d.flex_1().min_h_0(),
                })
                .con_barra(),
            )
    };
    let (salida, apagada) = match (salida.is_empty(), en_curso) {
        (true, true) => ("Esperando respuesta…".into(), true),
        (true, false) => ("Sin salida".into(), true),
        _ => (salida, false),
    };
    div()
        .flex()
        .gap(px(10.))
        .child(columna(titulo_e, "ent", entrada, false))
        .child(columna(titulo_s, "sal", salida, apagada))
}

pub fn nombre_archivo(ruta: &str) -> String {
    Path::new(ruta)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| ruta.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui::*` trae su propia macro `test`.
    use claude_protocol::parsear_linea;
    use core::prelude::v1::test;
    use serde_json::json;

    fn lanzar(a: &mut Actividad, id: &str, padre: Option<&str>, ms: u64) {
        let m = json!({"type":"assistant","parent_tool_use_id":padre,"session_id":"s","uuid":id,
            "message":{"id":id,"type":"message","role":"assistant","model":"m","content":[
                {"type":"tool_use","id":id,"name":"Agent","input":{"description":id}}]}});
        a.aplicar(&parsear_linea(&m.to_string()).unwrap(), ms);
    }

    fn terminar(a: &mut Actividad, id: &str, ms: u64) {
        let m = json!({"type":"user","session_id":"s","uuid":"u","message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":id,"content":"ok"}]}});
        a.aplicar(&parsear_linea(&m.to_string()).unwrap(), ms);
    }

    #[test]
    fn los_hijos_van_en_la_columna_siguiente_y_no_se_pisan() {
        let mut a = Actividad::new();
        lanzar(&mut a, "x", None, 1);
        lanzar(&mut a, "y", None, 2);
        lanzar(&mut a, "x1", Some("x"), 3);
        let d = disponer(&a, false, &HashSet::new());
        let n = |id: &str| d.agentes.iter().find(|n| n.id == id).unwrap();
        assert_eq!(n("x").x, X_COLUMNA);
        assert!(n("x1").x > n("x").x);
        assert_eq!(n("x1").padre, "x");
        // El hijo va entre su padre y el siguiente hermano.
        assert!(n("x").y < n("x1").y && n("x1").y < n("y").y);
        assert!(d.x_llamadas >= n("x1").x + ANCHO_AGENTE);
        let mut ys: Vec<_> = d.agentes.iter().map(|n| n.y).collect();
        ys.dedup();
        assert_eq!(ys.len(), 3);
    }

    #[test]
    fn los_terminados_de_sobra_se_resumen_y_los_vivos_nunca() {
        let mut a = Actividad::new();
        for i in 0..10 {
            lanzar(&mut a, &format!("f{i}"), None, i);
            terminar(&mut a, &format!("f{i}"), i);
        }
        for i in 0..8 {
            lanzar(&mut a, &format!("v{i}"), None, 100 + i);
        }
        let d = disponer(&a, false, &HashSet::new());
        assert_eq!(d.agentes.len(), 8);
        assert_eq!(d.ocultos, 10);
        assert!(d.agentes.iter().all(|n| n.id.starts_with('v')));
        assert_eq!(disponer(&a, true, &HashSet::new()).ocultos, 0);
    }

    #[test]
    fn sin_agentes_solo_queda_el_principal() {
        let d = disponer(&Actividad::new(), false, &HashSet::new());
        assert!(d.agentes.is_empty());
        assert_eq!(d.ocultos, 0);
        assert!(d.y_principal > 0.);
    }
}
