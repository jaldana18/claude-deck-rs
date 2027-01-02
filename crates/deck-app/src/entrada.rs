//! Lo que asiste al escribir: comandos con `/`, archivos con `@`, mensajes
//! anteriores y búsqueda en la conversación.

use std::path::Path;
use std::rc::Rc;

use deck_core::Entrada;
use gpui::{prelude::*, *};

use crate::app::{Busqueda, Deck, Pestana, Sugerencia};
use crate::campo::{Campo, EventoCampo};
use crate::componentes::*;
use crate::presentacion::{self as pr, Fila};
use crate::registro::EnFondo;
use crate::tema::{Tema, radio, texto};

const SUGERENCIAS_MAX: usize = 8;
const ARCHIVOS_MAX: usize = 20_000;

impl Deck {
    pub fn pestana_de(&mut self, id: &str) -> Option<&mut Pestana> {
        self.pestanas.iter_mut().find(|p| p.id == id)
    }

    pub fn sugerir(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.notify();
        let Some(p) = self.pestana_de(id) else { return };
        let antes = p.campo.read(cx).antes_del_cursor().to_owned();
        p.sugerencias.clear();
        p.sugerida = 0;
        if let Some(q) = comando_en(&antes) {
            p.sugerir_desde = 0;
            p.sugerencias = p
                .comandos
                .iter()
                .filter(|c| c.nombre.to_lowercase().contains(&q))
                .map(|c| Sugerencia {
                    texto: format!("/{}", c.nombre),
                    detalle: c.descripcion.clone(),
                })
                .collect();
            // Lo que empieza igual va antes que lo que solo lo contiene.
            p.sugerencias
                .sort_by_key(|s| !s.texto[1..].to_lowercase().starts_with(&q));
        } else if let Some((desde, q)) = mencion_en(&antes) {
            p.sugerir_desde = desde;
            match p.archivos.clone() {
                Some(a) => p.sugerencias = buscar_archivos(&a, &q),
                None => {
                    p.archivos = Some(Rc::default());
                    self.leer_archivos(id.to_owned(), cx);
                    return;
                }
            }
        }
        p.sugerencias.truncate(SUGERENCIAS_MAX);
        let hay = !p.sugerencias.is_empty();
        p.campo.update(cx, |c, _| c.con_lista(hay));
    }

    fn leer_archivos(&self, id: String, cx: &mut Context<Self>) {
        let Some(cwd) = self
            .pestanas
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.cwd.clone())
        else {
            return;
        };
        let tarea = cx
            .background_executor()
            .en_fondo(async move { archivos_del_proyecto(&cwd) });
        cx.spawn(async move |this, cx| {
            let r = tarea.await;
            this.update(cx, |d, cx| {
                if let Some(p) = d.pestana_de(&id) {
                    p.archivos = Some(Rc::new(r));
                    d.sugerir(&id, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn mover_sugerencia(&mut self, id: &str, n: i32, cx: &mut Context<Self>) {
        if let Some(p) = self.pestana_de(id) {
            let total = p.sugerencias.len().max(1) as i32;
            p.sugerida = (p.sugerida as i32 + n).rem_euclid(total) as usize;
        }
        cx.notify();
    }

    pub fn elegir_sugerencia(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(p) = self.pestana_de(id) else { return };
        let Some(s) = p.sugerencias.get(p.sugerida).cloned() else {
            return;
        };
        let desde = p.sugerir_desde;
        p.sugerencias.clear();
        p.campo.update(cx, |c, cx| {
            c.con_lista(false);
            c.completar(desde, &format!("{} ", s.texto), cx);
        });
        cx.notify();
    }

    pub fn recorrer_historial(&mut self, id: &str, n: i32, cx: &mut Context<Self>) {
        let Some(p) = self.pestana_de(id) else { return };
        let Some(s) = p.sesion.clone() else { return };
        let enviados: Vec<String> = s
            .actividad()
            .linea
            .iter()
            .rev()
            .filter_map(|e| match e {
                Entrada::Usuario { texto, .. } if pr::es_mensaje(texto) => Some(texto.clone()),
                _ => None,
            })
            .collect();
        // `n` negativo va hacia lo más antiguo.
        let nuevo = match (p.historial, n < 0) {
            (None, true) => Some(0),
            (None, false) => return,
            (Some(i), true) => Some((i + 1).min(enviados.len().saturating_sub(1))),
            (Some(0), false) => None,
            (Some(i), false) => Some(i - 1),
        };
        if p.historial.is_none() {
            p.borrador = p.campo.read(cx).texto().to_owned();
        }
        let texto = match nuevo {
            Some(i) => match enviados.get(i) {
                Some(t) => t.clone(),
                None => return,
            },
            None => p.borrador.clone(),
        };
        p.historial = nuevo;
        p.campo.update(cx, |c, cx| {
            if nuevo.is_some() {
                c.poner_del_historial(&texto, cx)
            } else {
                c.poner(&texto, cx)
            }
        });
    }

    /// Lleva un mensaje enviado al campo para corregirlo y mandarlo otra vez.
    pub fn editar_mensaje(&mut self, texto: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.actual() {
            p.campo.update(cx, |c, cx| c.poner(texto, cx));
        }
        self.enfocar(window, cx);
    }

    pub fn ir_al_final(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.actual_mut() {
            p.lista.set_follow_mode(FollowMode::Tail);
            p.lista.scroll_to_end();
        }
        cx.notify();
    }

    pub fn ir_al_principio(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.actual() {
            p.lista.scroll_to(ListOffset::default());
        }
        cx.notify();
    }

    pub fn copiar_respuesta(&mut self, cx: &mut Context<Self>) {
        let texto = self
            .actual()
            .and_then(|p| p.sesion.as_ref())
            .map(|s| {
                let a = s.actividad();
                pr::respuesta_desde(&a, a.linea.len())
            })
            .filter(|t| !t.is_empty());
        if let Some(t) = texto {
            copiar("respuesta", t, cx);
        }
    }

    // ------------------------------------------------------------ búsqueda

    pub fn abrir_busqueda(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.actual_mut() else { return };
        if let Some(b) = &p.busqueda {
            let foco = b.campo.focus_handle(cx);
            b.campo.update(cx, |c, cx| c.seleccionar_todo(cx));
            return window.focus(&foco, cx);
        }
        let id = p.id.clone();
        self.poner_busqueda(&id, "", cx);
        if let Some(b) = self.actual().and_then(|p| p.busqueda.as_ref()) {
            window.focus(&b.campo.focus_handle(cx), cx);
        }
    }

    pub fn poner_busqueda(&mut self, id: &str, texto: &str, cx: &mut Context<Self>) {
        let id = id.to_owned();
        let campo = cx.new(|cx| Campo::de_una_linea("Buscar en esta conversación", cx));
        campo.update(cx, |c, _| c.con_lista(true));
        let de = id.clone();
        cx.subscribe(&campo, move |d: &mut Deck, _, e, cx| match e {
            EventoCampo::Cambio => d.buscar(&de, cx),
            EventoCampo::Mover(n) => d.mover_busqueda(&de, *n, cx),
            // Enter va hacia atrás: se empieza por lo más reciente.
            EventoCampo::Elegir => d.mover_busqueda(&de, -1, cx),
            _ => {}
        })
        .detach();
        let Some(p) = self.pestana_de(&id) else {
            return;
        };
        p.busqueda = Some(Busqueda {
            campo: campo.clone(),
            filas: Vec::new(),
            actual: 0,
        });
        campo.update(cx, |c, cx| c.poner(texto, cx));
        cx.notify();
    }

    fn buscar(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.notify();
        let Some(p) = self.pestana_de(id) else { return };
        let (Some(b), Some(s)) = (&mut p.busqueda, &p.sesion) else {
            return;
        };
        let q = pr::plano(b.campo.read(cx).texto().trim());
        let a = s.actividad();
        b.filas = if q.is_empty() {
            Vec::new()
        } else {
            p.filas
                .iter()
                .enumerate()
                .filter(|(_, f)| {
                    let (Fila::Usuario(n) | Fila::Texto(n)) = f else {
                        return false;
                    };
                    match a.linea.get(*n) {
                        Some(Entrada::Usuario { texto, .. } | Entrada::Texto { texto, .. }) => {
                            pr::coincide(texto, &q)
                        }
                        _ => false,
                    }
                })
                .map(|(i, _)| i)
                .collect()
        };
        b.actual = b.filas.len().saturating_sub(1);
        drop(a);
        self.mover_busqueda(id, 0, cx);
    }

    pub fn mover_busqueda(&mut self, id: &str, n: i32, cx: &mut Context<Self>) {
        cx.notify();
        let Some(p) = self.pestana_de(id) else { return };
        let Some(b) = p.busqueda.as_mut().filter(|b| !b.filas.is_empty()) else {
            return;
        };
        b.actual = (b.actual as i32 + n).rem_euclid(b.filas.len() as i32) as usize;
        let fila = b.filas[b.actual];
        p.lista.set_follow_mode(FollowMode::Normal);
        p.lista.scroll_to_reveal_item(fila);
    }

    pub fn barra_busqueda(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let b = p.busqueda.as_ref()?;
        let vacia = b.campo.read(cx).texto().trim().is_empty();
        let cuenta = match b.filas.len() {
            _ if vacia => String::new(),
            0 => "Sin resultados".into(),
            n => format!("{} de {n}", b.actual + 1),
        };
        let (arriba, abajo, id) = (p.id.clone(), p.id.clone(), p.id.clone());
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .mx(px(16.))
                .mt(px(8.))
                .pl(px(12.))
                .pr(px(6.))
                .py(px(5.))
                .rounded(radio::TARJETA)
                .border_1()
                .border_color(t.borde_fuerte)
                .bg(t.superficie)
                .child(div().flex_1().min_w_0().child(b.campo.clone()))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(texto::META.0))
                        .text_color(t.texto_2)
                        .child(cuenta),
                )
                .child(
                    boton_icono("busca-antes", "ui/arriba.svg", 10., "Anterior (Enter)", t)
                        .on_click(
                            cx.listener(move |d, _, _, cx| d.mover_busqueda(&arriba, -1, cx)),
                        ),
                )
                .child(
                    boton_icono("busca-luego", "ui/abajo.svg", 10., "Siguiente (Abajo)", t)
                        .on_click(cx.listener(move |d, _, _, cx| d.mover_busqueda(&abajo, 1, cx))),
                )
                .child(
                    boton_icono("busca-cierra", "ui/cerrar.svg", 9., "Cerrar (Esc)", t).on_click(
                        cx.listener(move |d, _, window, cx| {
                            if let Some(p) = d.pestana_de(&id) {
                                p.busqueda = None;
                            }
                            d.enfocar(window, cx);
                            cx.notify();
                        }),
                    ),
                ),
        )
    }

    pub fn menu_sugerencias(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        if p.sugerencias.is_empty() {
            return None;
        }
        let hover = t.hover;
        Some(
            div()
                .flex()
                .flex_col()
                .p(px(4.))
                .rounded(radio::TARJETA)
                .border_1()
                .border_color(t.borde_fuerte)
                .bg(t.superficie)
                .shadow_md()
                .children(p.sugerencias.iter().enumerate().map(|(i, s)| {
                    let elegida = i == p.sugerida;
                    let id = p.id.clone();
                    div()
                        .id(("sugerida", i))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(8.))
                        .rounded(radio::CONTROL)
                        .cursor_pointer()
                        .when(elegida, |d| d.bg(t.acento_suave))
                        .when(!elegida, |d| d.hover(move |s| s.bg(hover)))
                        .child(
                            mono(s.texto.clone())
                                .flex_none()
                                .max_w(relative(0.7))
                                .truncate()
                                .text_size(px(12.))
                                .when(elegida, |d| d.text_color(t.acento)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(texto::META.0))
                                .text_color(t.texto_2)
                                .child(s.detalle.clone()),
                        )
                        .on_click(cx.listener(move |d, _, _, cx| {
                            if let Some(p) = d.pestana_de(&id) {
                                p.sugerida = i;
                            }
                            d.elegir_sugerencia(&id, cx)
                        }))
                })),
        )
    }
}

/// `/` al principio del mensaje y sin espacios todavía.
fn comando_en(antes: &str) -> Option<String> {
    let q = antes.strip_prefix('/')?;
    (!q.contains(char::is_whitespace)).then(|| q.to_lowercase())
}

/// Mención a medio escribir justo antes del cursor: posición de `@` y texto.
fn mencion_en(antes: &str) -> Option<(usize, String)> {
    let i = antes.rfind('@')?;
    let q = &antes[i + 1..];
    let suelta = antes[..i]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace);
    (suelta && !q.contains(char::is_whitespace)).then(|| (i, q.to_lowercase()))
}

fn buscar_archivos(archivos: &[String], q: &str) -> Vec<Sugerencia> {
    let mut r: Vec<(u8, usize, &String)> = archivos
        .iter()
        .filter_map(|a| {
            let m = a.to_lowercase();
            let nombre = m.rsplit('/').next().unwrap_or(&m);
            let orden = if nombre.starts_with(q) {
                0
            } else if nombre.contains(q) {
                1
            } else if m.contains(q) {
                2
            } else {
                return None;
            };
            Some((orden, a.len(), a))
        })
        .collect();
    r.sort();
    r.into_iter()
        .take(SUGERENCIAS_MAX)
        .map(|(_, _, a)| Sugerencia {
            // Con espacios la ruta va entre comillas, como en el CLI.
            texto: if a.contains(' ') {
                format!("@\"{a}\"")
            } else {
                format!("@{a}")
            },
            detalle: String::new(),
        })
        .collect()
}

/// Lo que Git conoce o conocería; fuera de un repositorio, un recorrido corto.
fn archivos_del_proyecto(cwd: &Path) -> Vec<String> {
    let mut c = std::process::Command::new("git");
    c.args([
        "-c",
        "core.quotepath=off",
        "ls-files",
        "-co",
        "--exclude-standard",
    ])
    .current_dir(cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    if let Ok(s) = c.output()
        && s.status.success()
    {
        return String::from_utf8_lossy(&s.stdout)
            .lines()
            .take(ARCHIVOS_MAX)
            .map(str::to_owned)
            .collect();
    }
    let mut r = Vec::new();
    let mut pendientes = vec![cwd.to_path_buf()];
    while let Some(d) = pendientes.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let nombre = e.file_name().to_string_lossy().into_owned();
            let Ok(tipo) = e.file_type() else { continue };
            if tipo.is_dir() {
                if !nombre.starts_with('.') && nombre != "node_modules" && nombre != "target" {
                    pendientes.push(e.path());
                }
            } else if let Ok(x) = e.path().strip_prefix(cwd) {
                r.push(x.to_string_lossy().replace('\\', "/"));
            }
            if r.len() >= ARCHIVOS_MAX / 4 {
                return r;
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn la_barra_solo_sugiere_al_principio() {
        assert_eq!(comando_en("/Com"), Some("com".into()));
        assert_eq!(comando_en("/compact ya"), None);
        assert_eq!(comando_en("ver /com"), None);
    }

    #[test]
    fn la_mencion_no_se_confunde_con_un_correo() {
        assert_eq!(mencion_en("mira @src/Ma"), Some((5, "src/ma".into())));
        assert_eq!(mencion_en("a@b"), None);
        assert_eq!(mencion_en("@a b"), None);
    }

    #[test]
    fn primero_lo_que_empieza_por_el_nombre() {
        let a = ["src/mi app.rs", "app/otro.rs", "src/app.rs"].map(String::from);
        let r = buscar_archivos(&a, "app");
        let t: Vec<_> = r.iter().map(|s| s.texto.as_str()).collect();
        assert_eq!(t, ["@src/app.rs", "@\"src/mi app.rs\"", "@app/otro.rs"]);
    }
}
