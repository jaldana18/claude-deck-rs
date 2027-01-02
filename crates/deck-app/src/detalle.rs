//! Vista Detalle: un agente a fondo, con sus llamadas en orden y cada tarjeta
//! desplegable.

use std::path::PathBuf;
use std::rc::Rc;

use deck_core::{Actividad, Agente, Entrada, PRINCIPAL, Tarjeta};
use gpui::{prelude::*, *};

use crate::abrir::Como;
use crate::app::{Deck, Pestana, ahora_ms};
use crate::barra::Desplazable as _;
use crate::componentes::*;
use crate::flujo::{nombre_archivo, puede_ver_archivo};
use crate::presentacion::{self as pr, Tipo};
use crate::rutas::Referencia;
use crate::tema::{Estado, Tema, codigo};
use crate::texto_sel::{self, LINEA, PARRAFO, pieza};

/// Líneas de diff antes de «Ver más».
const DIFF_LINEAS: usize = 14;

fn enlace_archivo(
    id: String,
    texto: String,
    r: Referencia,
    t: &Tema,
    cx: &mut Context<Deck>,
) -> Stateful<Div> {
    let menu = r.clone();
    mono(texto)
        .id(SharedString::from(id))
        .min_w_0()
        .truncate()
        .text_color(t.acento)
        .cursor_pointer()
        .hover(|s| s.underline())
        .tooltip(pista_de(format!("Clic para abrir {}", r.ruta.display())))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |d, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                d.menu_de_ruta(menu.clone(), e.position, cx)
            }),
        )
        .on_click(cx.listener(move |d, _, _, cx| {
            cx.stop_propagation();
            d.abrir_ruta(r.clone(), Como::Abrir, cx)
        }))
}

impl Deck {
    pub fn vista_detalle(
        &self,
        p: &Pestana,
        a: &Actividad,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let base = div().flex_1().min_w_0().flex().flex_col();
        if let Some(v) = &p.visor {
            return base.child(self.visor(v, t, cx));
        }
        let actual = a.agente(&p.agente_detalle).or_else(|| a.agente(PRINCIPAL));
        let Some(g) = actual else { return base };
        let fuera = self.agentes_fuera(p, a);
        // El que se está mirando no desaparece aunque se haga viejo.
        let lista: Vec<&Agente> = a
            .agentes
            .iter()
            .filter(|x| x.id == g.id || !fuera.contains(&x.id))
            .collect();
        let pos = lista.iter().position(|x| x.id == g.id).unwrap_or(0);

        let tira = div()
            .id("tira")
            .flex_none()
            .max_h(px(90.))
            .overflow_y_scroll()
            .px(px(16.))
            .pb(px(10.))
            .border_b_1()
            .border_color(t.borde)
            .child(
                div()
                    .pl(px(3.))
                    .flex()
                    .gap(px(14.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(t.texto_2)
                    .child(pr::plural(lista.len(), "agente", "agentes"))
                    .children(self.linea_antiguos(p, a, t, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .pt(px(2.))
                    .children(lista.iter().enumerate().map(|(i, x)| {
                        let (e, nombre) = pr::estado_agente(a, x, p.detenida);
                        let id = x.id.clone();
                        div()
                            .id(("tira", i))
                            .w(px(22.))
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .border_2()
                            .border_color(transparent_black())
                            .cursor_pointer()
                            .when(i == pos, |d| d.bg(t.acento_suave).border_color(t.acento))
                            .child(simbolo(e, 13., t, cx))
                            .tooltip(pista_de(format!("{}: {nombre}", pr::nombre_agente(x))))
                            .on_click(cx.listener(move |d, _, _, cx| d.ver_detalle(id.clone(), cx)))
                    })),
            );

        let ahora = ahora_ms();
        let llamadas: Vec<&Tarjeta> = a.llamadas(&g.id).collect();
        let anteriores = g.llamadas_totales.saturating_sub(llamadas.len() as u64);
        let mut linea = self
            .zona_texto(div(), texto_sel::DETALLE, cx)
            .id("detalle-llamadas")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(18.))
            .py(px(12.))
            .flex()
            .flex_col();
        if anteriores > 0 {
            linea = linea.child(
                div()
                    .flex_none()
                    .pl(px(28.))
                    .pb(px(10.))
                    .text_size(px(12.))
                    .text_color(t.texto_2)
                    .child(format!(
                        "{} de las que ya solo queda el total",
                        pr::plural(
                            anteriores as usize,
                            "llamada anterior",
                            "llamadas anteriores"
                        )
                    )),
            );
        }
        if llamadas.is_empty() {
            linea = linea.child(
                div()
                    .text_color(t.texto_2)
                    .child("Este agente todavía no ha llamado a ninguna herramienta."),
            );
        }
        let n = llamadas.len();
        for (i, c) in llamadas.iter().enumerate() {
            texto_sel::empezar(texto_sel::DETALLE + anteriores as usize + i, cx);
            linea = linea.child(self.paso(p, c, i + 1 == n, ahora, t, cx));
            texto_sel::acabar(cx);
        }

        base.child(
            div()
                .h(px(48.))
                .flex_none()
                .flex()
                .items_center()
                .px(px(18.))
                .child(self.selector_vista(p, t, cx)),
        )
        .child(tira.con_barra())
        .child(self.cabecera_agente(p, a, g, &lista, pos, ahora, t, cx))
        .child(linea.con_barra())
        .children(self.archivos_cambiados(a, g, t, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn cabecera_agente(
        &self,
        p: &Pestana,
        a: &Actividad,
        g: &Agente,
        lista: &[&Agente],
        pos: usize,
        ahora: u64,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let (e, nombre) = pr::estado_agente(a, g, p.detenida);
        let principal = g.id == PRINCIPAL;
        let vecino = |i: Option<usize>| i.and_then(|i| lista.get(i)).map(|x| x.id.clone());
        let anterior = vecino(pos.checked_sub(1));
        let siguiente = vecino(Some(pos + 1));
        let saltar = |id: &'static str,
                      texto: &'static str,
                      a: Option<String>,
                      cx: &mut Context<Self>| {
            let b = boton_secundario(id, texto, 28., t).text_size(px(12.));
            match a {
                Some(a) => b.on_click(cx.listener(move |d, _, _, cx| d.ver_detalle(a.clone(), cx))),
                None => b.opacity(0.5).cursor_default(),
            }
        };
        let encargo = a.linea.iter().rev().find_map(|x| match x {
            Entrada::Encargo { agente, texto, .. } if *agente == g.id => Some(texto.as_str()),
            Entrada::Usuario { texto, .. } if principal && pr::es_mensaje(texto) => {
                Some(texto.as_str())
            }
            _ => None,
        });
        let modelo = g.modelo.as_deref().or(if principal {
            a.salud.modelo.as_deref()
        } else {
            None
        });
        let contexto = if principal {
            a.salud.fraccion_contexto()
        } else {
            pr::contexto_agente(g)
        };

        div()
            .flex_none()
            .px(px(18.))
            .pt(px(14.))
            .pb(px(12.))
            .border_b_1()
            .border_color(t.borde_suave)
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(simbolo(e, 17., t, cx))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(18.))
                            .line_height(px(26.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(pr::nombre_agente(g)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.estado(e))
                            .child(nombre),
                    )
                    .child(div().flex_1())
                    .children(self.boton_detener(a, g, t, cx))
                    .child(saltar("anterior", "Anterior", anterior, cx))
                    .child(saltar("siguiente", "Siguiente", siguiente, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(16.))
                    .pl(px(27.))
                    .text_size(px(12.))
                    .text_color(t.texto_2)
                    .children(g.tipo.clone())
                    .children(modelo.map(pr::nombre_modelo))
                    .children(contexto.map(|f| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .w(px(56.))
                                    .h(px(6.))
                                    .rounded(px(3.))
                                    .bg(t.borde)
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded(px(3.))
                                            .w(relative(f.clamp(0., 1.) as f32))
                                            .bg(t.reposo),
                                    ),
                            )
                            .child(format!("contexto {:.0} %", f * 100.))
                    }))
                    .when(!principal, |d| {
                        d.child(mono(format!("{} tokens", pr::tokens(g.tokens))))
                            .child(mono(pr::reloj(g.duracion_ms(ahora))))
                            .children(g.costo_estimado_usd.map(|c| {
                                mono(format!("≈ {}", pr::costo(c)))
                                    .id("costo-agente")
                                    .tooltip(pista_de(
                                        "Estimado: Claude Code solo da el costo por modelo y se reparte por tokens",
                                    ))
                            }))
                    })
                    .when(principal, |d| d.child(mono(pr::costo_sesion(a))))
                    .child(mono(pr::plural(
                        g.llamadas_totales as usize,
                        "llamada",
                        "llamadas",
                    ))),
            )
            .children(encargo.map(|x| {
                let x = pr::acortar(&x.split_whitespace().collect::<Vec<_>>().join(" "), 400);
                let titulo = if principal {
                    "Último mensaje: "
                } else {
                    "Encargo: "
                };
                div().pl(px(27.)).text_color(t.texto_2).line_clamp(3).child(
                    StyledText::new(format!("{titulo}{x}")).with_highlights([(
                        0..titulo.len(),
                        HighlightStyle {
                            color: Some(t.texto.into()),
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    )]),
                )
            }))
    }

    fn paso(
        &self,
        p: &Pestana,
        c: &Tarjeta,
        ultimo: bool,
        ahora: u64,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let (e, _) = pr::estado_tarjeta(c.estado);
        div()
            .flex()
            .flex_none()
            .gap(px(12.))
            .child(
                div()
                    .w(px(16.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(10.))
                    .gap(px(6.))
                    .child(simbolo(e, 15., t, cx))
                    .when(!ultimo, |d| d.child(div().flex_1().w(px(2.)).bg(t.borde))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pb(px(10.))
                    .child(self.tarjeta(p, c, ultimo, ahora, t, cx)),
            )
    }

    /// Tarjeta de herramienta: plegada cuando termina bien, abierta sola si
    /// falla o si `destacada` (la última del agente).
    pub fn tarjeta(
        &self,
        p: &Pestana,
        c: &Tarjeta,
        destacada: bool,
        ahora: u64,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let (e, nombre) = pr::estado_tarjeta(c.estado);
        let (tipo, destino, llamada) = pr::resumir(c, &p.cwd);
        let en_curso = !c.estado.terminada();
        let abierta = p
            .plegado
            .get(&c.id)
            .copied()
            .unwrap_or(destacada || e == Estado::Error);
        let diff = abierta.then(|| pr::lineas_diff(c)).flatten();
        let id = c.id.clone();
        let tiempo = if en_curso {
            format!("{nombre} {}", pr::reloj(c.duracion_ms(ahora)))
        } else {
            pr::duracion(c.duracion_ms(ahora))
        };
        let es_mcp = tipo == Tipo::Mcp;
        let grupo = SharedString::from(format!("tarjeta-{}", c.id));
        let cabecera = div()
            .id(grupo.clone())
            .group(grupo.clone())
            .h(px(if es_mcp { 36. } else { 34. }))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(6.))
            .pr(px(10.))
            .rounded_t(px(7.))
            .when(!abierta, |d| d.rounded_b(px(7.)))
            .when(es_mcp, |d| d.bg(t.mcp_suave))
            .cursor_pointer()
            .text_size(px(12.))
            .map(|d| {
                if es_mcp {
                    d.child(ficha(tipo, 24., t)).child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .gap(px(6.))
                            .font_family(crate::tema::fuente::CODIGO)
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(t.mcp)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(destino),
                            )
                            .child("/")
                            .child(div().min_w_0().truncate().child(llamada)),
                    )
                } else {
                    let (nombre, objeto) = pr::nombre_y_objeto(c, &llamada);
                    d.child(ficha(tipo, 22., t))
                        .child(
                            div()
                                .flex_none()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(nombre),
                        )
                        .child(match self.archivo_de(c, &p.cwd) {
                            // El clic en el resto de la fila despliega la tarjeta.
                            Some(r) => div().flex_1().min_w_0().flex().child(enlace_archivo(
                                format!("archivo-{}", c.id),
                                objeto,
                                r,
                                t,
                                cx,
                            )),
                            None => mono(objeto)
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(t.texto_2),
                        })
                }
            })
            .when(tipo == Tipo::Bash, |d| {
                d.child(
                    boton_copiar(
                        format!("copiar-cmd-{}", c.id),
                        pr::texto_entrada(c),
                        false,
                        t,
                        cx,
                    )
                    .invisible()
                    .group_hover(grupo, |s| s.visible()),
                )
            })
            .children(diff.as_ref().map(|l| {
                let (mas, menos) = pr::conteo(l);
                mas_menos(mas, menos, t)
            }))
            .child(mono(tiempo).flex_none().text_color(if en_curso {
                t.estado(e)
            } else {
                t.texto_2
            }))
            .child(simbolo(e, 14., t, cx))
            .child(icono(
                if abierta {
                    "ui/abajo.svg"
                } else {
                    "ui/derecha.svg"
                },
                10.,
                t.texto_2,
            ))
            .on_click(cx.listener(move |d, _, _, cx| d.plegar(id.clone(), !abierta, cx)));

        let mut caja = div()
            .rounded(px(8.))
            .border_1()
            .border_color(match e {
                Estado::Error => t.error,
                Estado::EsperaPermiso => t.espera,
                _ => t.borde,
            })
            .bg(t.superficie)
            .overflow_hidden()
            .child(cabecera);
        if !abierta {
            return caja;
        }

        let salida = pr::texto_salida(c);
        if let Some(l) = &diff {
            let sobran = l.len().saturating_sub(DIFF_LINEAS);
            let abrible = puede_ver_archivo(c);
            // `overflow_hidden` recorta en rectángulo: quien queda abajo
            // redondea sus propias esquinas.
            caja = caja
                .child(diff_corto(l, DIFF_LINEAS, t, cx).when(!abrible, |d| d.rounded_b(px(7.))));
            if abrible {
                caja = caja.child(self.pie_archivo(c, sobran, t, cx));
            }
        } else if es_mcp || !matches!(tipo, Tipo::Bash) {
            let par = |i: usize, k: String, v: String| {
                let antes = if i == 0 { PARRAFO } else { LINEA };
                let valor = pieza(v).tras(antes, format!("{k}: ")).pintar(t, cx);
                div()
                    .flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .w(px(90.))
                            .flex_none()
                            .truncate()
                            .text_color(t.texto_2)
                            .child(k),
                    )
                    .child(valor.flex_1().min_w_0())
            };
            caja = caja.child(
                div()
                    .px(px(12.))
                    .py(px(9.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .font_family(crate::tema::fuente::CODIGO)
                    .text_size(px(12.))
                    .children(
                        pr::argumentos(&c.entrada)
                            .into_iter()
                            .enumerate()
                            .map(|(i, (k, v))| par(i, k, pr::acortar(&pr::limpiar(&v), 600))),
                    ),
            );
            if e != Estado::Error && !salida.is_empty() {
                caja = caja.child(salida_oscura(c, &salida, !puede_ver_archivo(c), t, cx));
            }
            if puede_ver_archivo(c) {
                caja = caja.child(self.pie_archivo(c, 0, t, cx));
            }
        } else {
            let texto = match (salida.is_empty(), en_curso) {
                (false, _) => salida.clone(),
                (true, true) => "Esperando respuesta…".into(),
                (true, false) => "Sin salida".into(),
            };
            let comando = pr::texto_entrada(c);
            // La cabecera solo enseña la primera línea del comando.
            if comando.lines().count() > 1 {
                caja = caja.child(copiable(
                    format!("copiar-entrada-{}", c.id),
                    comando.clone(),
                    bloque_texto(
                        SharedString::from(format!("cmd-{}", c.id)),
                        comando,
                        false,
                        t,
                        cx,
                    )
                    .max_h(px(160.))
                    .rounded(px(0.))
                    .border_b_1()
                    .border_color(t.codigo_borde)
                    .con_barra(),
                    t,
                    cx,
                ));
            }
            if e != Estado::Error {
                caja = caja.child(salida_oscura(c, &texto, true, t, cx));
            }
        }
        if e == Estado::Error {
            if salida.lines().count() > 1 {
                caja = caja.child(salida_oscura(c, &salida, false, t, cx));
            }
            caja = caja.child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .bg(t.error_suave)
                    .rounded_b(px(7.))
                    .text_size(px(12.))
                    .child(
                        pieza(pr::resultado_corto(c, ahora))
                            .pintar(t, cx)
                            .text_color(t.error)
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            );
        }
        caja
    }

    fn pie_archivo(&self, c: &Tarjeta, sobran: usize, t: &Tema, cx: &mut Context<Self>) -> Div {
        let id = SharedString::from(format!("abrir-{}", c.id));
        let c = c.clone();
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(12.))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(t.texto_2)
            .child(if sobran > 0 {
                format!("Faltan {}", pr::plural(sobran, "línea", "líneas"))
            } else {
                String::new()
            })
            .child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .text_color(t.acento)
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(|s| s.underline())
                    .child(if sobran > 0 {
                        "Ver más"
                    } else {
                        "Ver detalle"
                    })
                    .on_click(cx.listener(move |d, _, _, cx| d.abrir_visor(&c, cx))),
            )
    }

    /// Solo con las llamadas en memoria: las anteriores ya no tienen diff.
    fn archivos_cambiados(
        &self,
        a: &Actividad,
        g: &Agente,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let mut archivos: Vec<(PathBuf, String, usize, usize, Rc<Tarjeta>)> = Vec::new();
        for c in a
            .llamadas(&g.id)
            .filter(|c| c.estado == deck_core::EstadoTarjeta::Completada)
        {
            let (Some(ruta), Some(l)) = (pr::ruta_de(&c.entrada), pr::lineas_diff(c)) else {
                continue;
            };
            let (mas, menos) = pr::conteo(&l);
            let clave = PathBuf::from(ruta);
            match archivos.iter_mut().find(|x| x.0 == clave) {
                Some(x) => {
                    x.2 += mas;
                    x.3 += menos;
                    x.4 = Rc::new(c.clone());
                }
                None => {
                    archivos.push((clave, nombre_archivo(ruta), mas, menos, Rc::new(c.clone())))
                }
            }
        }
        if archivos.is_empty() {
            return None;
        }
        Some(
            div()
                .h(px(38.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(18.))
                .border_t_1()
                .border_color(t.borde)
                .overflow_hidden()
                .text_size(px(12.))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Archivos cambiados"),
                )
                .children(
                    archivos
                        .into_iter()
                        .enumerate()
                        .map(|(i, (_, n, mas, menos, c))| {
                            div()
                                .id(("cambiado", i))
                                .flex()
                                .flex_none()
                                .gap(px(6.))
                                .cursor_pointer()
                                .hover(|s| s.text_color(t.acento))
                                .child(mono(n))
                                .child(mas_menos(mas, menos, t))
                                .on_click(cx.listener(move |d, _, _, cx| d.abrir_visor(&c, cx)))
                        }),
                ),
        )
    }
}

fn salida_oscura(c: &Tarjeta, texto: &str, ultima: bool, t: &Tema, cx: &App) -> Div {
    let bloque = bloque_texto(
        SharedString::from(format!("salida-{}", c.id)),
        texto.to_owned(),
        false,
        t,
        cx,
    )
    .max_h(px(220.))
    .rounded(px(0.))
    .when(ultima, |d| d.rounded_b(px(7.)))
    .text_color(rgb(codigo::TEXTO))
    .con_barra();
    copiable(
        format!("copiar-salida-{}", c.id),
        texto.to_owned(),
        bloque,
        t,
        cx,
    )
}

/// Bloque con «Copiar» en la esquina al pasar el ratón.
fn copiable(clave: String, texto: String, bloque: impl IntoElement, t: &Tema, cx: &App) -> Div {
    let grupo = SharedString::from(format!("g-{clave}"));
    let hecho = se_copio(&clave, cx);
    div().relative().group(grupo.clone()).child(bloque).child(
        div()
            .absolute()
            .top(px(5.))
            .right(px(8.))
            .when(!hecho, |d| {
                d.invisible().group_hover(grupo, |s| s.visible())
            })
            .child(boton_copiar(clave, texto, true, t, cx)),
    )
}
