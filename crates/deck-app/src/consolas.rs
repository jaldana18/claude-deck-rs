//! Las terminales de cada pestaña: las consolas de PowerShell del panel de
//! abajo y, en las pestañas de terminal, la TUI de `claude`.

use std::path::PathBuf;

use deck_hooks::{EstadoTerminal, EventoHook, PUERTO, ServidorHooks};
use deck_pty::OpcionesTerminal;
use deck_store::{ModoPestana, PestanaGuardada};
use gpui::{prelude::*, *};

use crate::app::{Deck, Panel, Pestana, ahora_ms};
use crate::componentes::*;
use crate::presentacion as pr;
use crate::registro::EnFondo;
use crate::sucesos::{Clase, Suceso};
use crate::tema::{Estado, Tema, espacio, radio, texto};
use crate::terminal::{EventoVista, VistaTerminal};

const ALTO_PANEL: f32 = 176.;
const CONSOLAS_MAX: usize = 8;

/// Lo que se sabe de la TUI de una pestaña de terminal.
pub struct Tui {
    pub vista: Entity<VistaTerminal>,
    pub estado: EstadoTerminal,
}

impl Tui {
    pub fn estado(&self) -> (Estado, &'static str) {
        match self.estado {
            EstadoTerminal::Lista => (Estado::EnCola, "En reposo"),
            EstadoTerminal::Trabajando => (Estado::Ejecutando, "Trabajando"),
            EstadoTerminal::Atencion => (Estado::EsperaPermiso, "Te necesita"),
            EstadoTerminal::Terminada => (Estado::Terminado, "Terminado"),
            EstadoTerminal::Cerrada => (Estado::EnCola, "Cerrado"),
        }
    }
}

impl Deck {
    pub fn escuchar_hooks(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded::<EventoHook>();
        match ServidorHooks::iniciar(PUERTO, tx) {
            Ok((s, servir)) => {
                cx.background_executor().en_fondo(servir).detach();
                self.hooks = Some(s);
            }
            Err(e) => {
                self.aviso = Some(format!(
                    "Las pestañas de terminal no podrán informar de su estado: {e}"
                ));
                return;
            }
        }
        cx.spawn(async move |this, cx| {
            while let Ok(e) = rx.recv().await {
                if this.update(cx, |d, cx| d.evento_hook(e, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn evento_hook(&mut self, e: EventoHook, cx: &mut Context<Self>) {
        let Some(id) = e.pestana else { return };
        let Some(p) = self.pestana_de(&id) else {
            return;
        };
        let nombre = p.titulo.clone();
        let Some(tui) = &mut p.tui else { return };
        // Al minuto de terminar, Claude avisa de que espera: no pide nada.
        let ocioso = e.estado == EstadoTerminal::Atencion
            && tui.estado != EstadoTerminal::Trabajando
            && e.detalle
                .as_ref()
                .is_some_and(|d| d.contains("waiting for your input"));
        if ocioso {
            return;
        }
        let antes = std::mem::replace(&mut tui.estado, e.estado);
        self.persistir(|s| {
            if let Some(g) = s.pestana_mut(&id) {
                g.claude_session_id = Some(e.session_id.clone());
            }
        });
        let suceso = match e.estado {
            EstadoTerminal::Atencion => Some((
                Clase::Permiso,
                format!("{nombre} te necesita"),
                e.detalle.unwrap_or_else(|| "Mira la terminal".into()),
            )),
            EstadoTerminal::Terminada if antes != e.estado => Some((
                Clase::TurnoTerminado,
                format!("{nombre} terminó"),
                "Espera tu siguiente mensaje en la terminal".into(),
            )),
            _ => None,
        };
        if let Some((clase, titulo, texto)) = suceso {
            self.suceso(Suceso {
                ms: ahora_ms(),
                pestana: id,
                clase,
                titulo,
                texto,
                permiso: None,
            });
        }
        self.podar_avisos();
        self.resumir_en_bandeja();
        cx.notify();
    }

    fn opciones_tui(&self, g: &PestanaGuardada) -> OpcionesTerminal {
        if g.modo == ModoPestana::Consola {
            return OpcionesTerminal::powershell(&g.cwd);
        }
        let mut o =
            OpcionesTerminal::claude(&g.cwd, g.claude_session_id.as_deref()).de_pestana(&g.id);
        // Acaba en una línea de comandos: solo lo que lleva un nombre de modelo.
        let modelo = g.modelo.as_deref().filter(|m| {
            !m.is_empty()
                && m.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
        });
        if let (Some(m), Some(comando)) = (modelo, o.args.last_mut()) {
            comando.push_str(&format!(" --model {m}"));
        }
        if let Some(h) = &self.hooks {
            o = o.con_hooks(h.puerto());
        }
        o
    }

    /// Lanza la TUI de una pestaña de terminal, retomando su sesión.
    pub fn abrir_tui(&mut self, g: &PestanaGuardada, cx: &mut Context<Self>) {
        // Sin los hooks la terminal funciona igual, pero no se sabe su estado.
        if g.modo == ModoPestana::Terminal
            && let Err(e) = deck_hooks::instalar(&g.cwd)
        {
            self.aviso = Some(format!("No se pudieron instalar los hooks: {e}"));
        }
        let mut o = self.opciones_tui(g);
        o.previo = self.almacen.cargar_historial(&g.id);
        let id = g.id.clone();
        let vista = cx.new(|cx| VistaTerminal::nueva(id.clone(), o, cx));
        cx.subscribe(&vista, move |d, v, e, cx| match e {
            EventoVista::Titulo(t) => d.titular_tui(&id, t, cx),
            EventoVista::Terminada => {
                if let Some(tui) = d.pestana_de(&id).and_then(|p| p.tui.as_mut()) {
                    tui.estado = EstadoTerminal::Cerrada;
                }
                let g = d.gestor.estado().pestanas.into_iter().find(|g| g.id == id);
                if let Some(o) = g.map(|g| d.opciones_tui(&g)) {
                    v.update(cx, |v, _| v.al_relanzar(o));
                }
                cx.notify();
            }
        })
        .detach();
        if let Some(p) = self.pestana_de(&g.id) {
            p.tui = Some(Tui {
                vista,
                estado: EstadoTerminal::Lista,
            });
        }
        cx.notify();
    }

    /// Claude anuncia en el título de la consola de qué va la conversación.
    fn titular_tui(&mut self, id: &str, titulo: &str, cx: &mut Context<Self>) {
        let t = titulo
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .trim();
        let ajeno = t.is_empty()
            || t.eq_ignore_ascii_case("claude")
            || t.eq_ignore_ascii_case("claude code")
            || t.to_lowercase().contains("powershell");
        let Some(p) = self.pestana_de(id) else { return };
        if ajeno || p.tema.as_deref() == Some(t) {
            return;
        }
        self.fijar_tema(id, pr::acortar(t, crate::pestanas::TITULO_MAX));
        cx.notify();
    }

    /// Cambia la pestaña entre el chat y la terminal, con la misma sesión.
    pub fn cambiar_de_modo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.actual() else { return };
        if p.modo_pestana == ModoPestana::Consola {
            self.aviso = Some("Esta pestaña es solo una consola: no tiene conversación".into());
            return cx.notify();
        }
        // Con la pregunta de «parece abierta en otra app» aún sin responder.
        if p.dormida {
            return;
        }
        let ocupada = match &p.tui {
            Some(t) => t.estado == EstadoTerminal::Trabajando,
            None => p.ocupada(),
        };
        if ocupada {
            self.aviso =
                Some("Espera a que termine el turno para pasar entre chat y terminal".into());
            return cx.notify();
        }
        let id = p.id.clone();
        let disposicion = p.disposicion(cx);
        let documentos = p.documentos.clone();
        let Some(mut g) = self
            .gestor
            .estado()
            .pestanas
            .into_iter()
            .find(|g| g.id == id)
        else {
            return;
        };
        let i = self.activa;
        self.cerrar_pestana_ya(i, window, cx);
        // No la cerró el usuario: «Reabrir» no debe traerla.
        self.cerradas.pop();
        g.modo = match g.modo {
            ModoPestana::Agentes => ModoPestana::Terminal,
            _ => ModoPestana::Agentes,
        };
        self.abrir_guardada(g, cx);
        // Sigue en el mismo sitio de la barra, también al reiniciar.
        if let Some(mut p) = self.pestanas.pop() {
            p.vista = disposicion.vista;
            p.solo_chat = disposicion.solo_chat;
            p.zoom = disposicion.zoom;
            p.documentos = documentos;
            p.documento = disposicion.documento;
            self.pestanas.insert(i, p);
        }
        self.activa = i;
        self.guardar_orden();
        self.guardar_disposicion(cx);
        self.enfocar(window, cx);
    }

    pub fn nueva_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.actual().map(|p| p.cwd.clone()) {
            Some(cwd) => {
                self.abrir_en_terminal(cwd, cx);
                self.enfocar(window, cx);
            }
            None => self.pedir_carpeta(window, cx),
        }
    }

    fn abrir_en_terminal(&mut self, cwd: PathBuf, cx: &mut Context<Self>) {
        self.abrir_guardada(
            PestanaGuardada {
                cwd,
                modo: ModoPestana::Terminal,
                ..Default::default()
            },
            cx,
        );
    }

    // ------------------------------------------------------------ consolas

    pub fn alternar_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.salir_de_solo_chat(cx);
        self.panel = (self.panel != Some(panel)).then_some(panel);
        self.al_abrir_panel(cx);
        self.enfocar(window, cx);
        cx.notify();
    }

    /// Lo que el panel abierto necesita de la pestaña a la vista.
    pub fn al_abrir_panel(&mut self, cx: &mut Context<Self>) {
        match self.panel {
            Some(Panel::Terminal) => self.asegurar_consola(cx),
            Some(Panel::Ramas) => self.leer_ramas(cx),
            Some(Panel::Sprint) => self.abrir_sprint(cx),
            _ => {}
        }
    }

    /// La primera vez que se abre el panel revive las consolas guardadas.
    pub fn asegurar_consola(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.actual().filter(|p| p.consolas.is_empty()) else {
            return;
        };
        let id = p.id.clone();
        let guardadas: Vec<String> = self
            .gestor
            .estado()
            .workspaces
            .iter()
            .find(|w| w.pestanas.contains(&id))
            .and_then(|w| w.disposicion.get("consolas")?.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        if let Some(p) = self.actual_mut() {
            p.consolas_leidas = true;
        }
        if guardadas.is_empty() {
            return self.nueva_consola(cx);
        }
        for c in guardadas {
            self.abrir_consola(&id, c, cx);
        }
    }

    pub fn nueva_consola(&mut self, cx: &mut Context<Self>) {
        if self.actual().is_some_and(|p| !p.consolas_leidas) {
            return self.asegurar_consola(cx);
        }
        let Some(p) = self.actual().filter(|p| p.consolas.len() < CONSOLAS_MAX) else {
            return;
        };
        let id = p.id.clone();
        self.abrir_consola(&id, format!("{id}-c{}", ahora_ms()), cx);
        self.guardar_disposicion(cx);
    }

    fn abrir_consola(&mut self, pestana: &str, id: String, cx: &mut Context<Self>) {
        let previo = self.almacen.cargar_historial(&id);
        let Some(p) = self.pestana_de(pestana) else {
            return;
        };
        let mut o = OpcionesTerminal::powershell(&p.cwd);
        o.previo = previo;
        let vista = cx.new(|cx| VistaTerminal::nueva(id, o, cx));
        p.consolas.push(vista);
        p.consola = p.consolas.len() - 1;
        cx.notify();
    }

    fn cerrar_consola(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.actual_mut().filter(|p| i < p.consolas.len()) else {
            return;
        };
        p.consolas.remove(i);
        p.consola = p.consola.min(p.consolas.len().saturating_sub(1));
        if p.consolas.is_empty() {
            self.panel = None;
        }
        self.guardar_disposicion(cx);
        self.enfocar(window, cx);
        cx.notify();
    }

    pub fn consola_visible(&self) -> Option<&Entity<VistaTerminal>> {
        if self.panel != Some(Panel::Terminal) {
            return None;
        }
        let p = self.actual().filter(|p| !p.solo_chat)?;
        p.consolas.get(p.consola)
    }

    /// Guarda lo que cambió desde la última vez, sin bloquear la ventana.
    pub fn guardar_historiales(&mut self, al_salir: bool, cx: &mut Context<Self>) {
        let vistas: Vec<_> = self
            .pestanas
            .iter()
            .flat_map(|p| p.tui.iter().map(|t| &t.vista).chain(&p.consolas))
            .cloned()
            .collect();
        let volcados: Vec<(String, String)> = vistas
            .into_iter()
            .filter_map(|v| v.update(cx, |v, _| Some((v.id.clone(), v.volcado()?))))
            .collect();
        if volcados.is_empty() {
            return;
        }
        let almacen = self.almacen.clone();
        let guardar = move || {
            for (id, v) in volcados {
                if let Err(e) = almacen.guardar_historial(&id, &v) {
                    log::error!("no se guardó el historial de {id}: {e}");
                }
            }
        };
        if al_salir {
            guardar()
        } else {
            cx.background_executor()
                .en_fondo(async move { guardar() })
                .detach()
        }
    }

    /// Borra los historiales de lo que ya no existe ni se puede reabrir.
    pub fn podar_historiales(&self) {
        let e = self.gestor.estado();
        let mut vigentes: Vec<&str> = e.pestanas.iter().map(|p| p.id.as_str()).collect();
        vigentes.extend(e.workspaces.iter().flat_map(|w| {
            w.disposicion
                .get("consolas")
                .and_then(|c| c.as_array())
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str())
        }));
        if let Err(e) = self.almacen.podar_historiales(&vigentes) {
            log::error!("no se podaron los historiales: {e}");
        }
    }

    // ------------------------------------------------------------ pintado

    pub fn panel_terminal(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let vista = p.consolas.get(p.consola)?.clone();
        let o = Tema::oscuro();
        let hover = o.hover;
        let deck = cx.entity();
        let pestana = |i: usize| {
            let activa = i == p.consola;
            div()
                .id(("consola", i))
                .group("consola")
                .h(px(24.))
                .flex()
                .items_center()
                .gap(espacio::E2)
                .pl(espacio::E3)
                .pr(espacio::E1)
                .rounded(radio::CONTROL)
                .cursor_pointer()
                .text_color(if activa { o.texto } else { o.texto_3 })
                .when(activa, |d| d.bg(o.hover))
                .when(!activa, |d| d.hover(move |s| s.bg(hover)))
                .child(match i {
                    0 => "PowerShell".to_owned(),
                    n => format!("PowerShell {}", n + 1),
                })
                .child(
                    boton_icono(
                        ("consola-cerrar", i),
                        "ui/cerrar.svg",
                        7.,
                        "Cerrar la consola",
                        &o,
                    )
                    .size(px(16.))
                    .on_click(cx.listener(move |d, _, w, cx| {
                        cx.stop_propagation();
                        d.cerrar_consola(i, w, cx)
                    })),
                )
                .on_click(cx.listener(move |d, _, w, cx| {
                    if let Some(p) = d.actual_mut() {
                        p.consola = i;
                    }
                    d.enfocar(w, cx);
                    cx.notify();
                }))
        };
        let alto = if self.consola_alta {
            relative(0.6)
        } else {
            px(ALTO_PANEL).into()
        };
        Some(
            div()
                .flex_none()
                .h(alto)
                .w_full()
                .flex()
                .flex_col()
                .bg(o.codigo_fondo)
                .border_t_1()
                .border_color(t.borde)
                .child(
                    div()
                        .h(px(32.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(espacio::E1)
                        .px(espacio::E3)
                        .bg(o.codigo_barra)
                        .border_b_1()
                        .border_color(o.codigo_borde)
                        .text_size(px(texto::META.0))
                        .children((0..p.consolas.len()).map(pestana))
                        .child(
                            boton_icono("consola-nueva", "ui/mas.svg", 10., "Otra consola", &o)
                                .on_click(cx.listener(|d, _, w, cx| {
                                    d.nueva_consola(cx);
                                    d.enfocar(w, cx);
                                })),
                        )
                        .child(div().flex_1())
                        .child(
                            boton_icono(
                                "consola-alta",
                                if self.consola_alta {
                                    "ui/abajo.svg"
                                } else {
                                    "ui/arriba.svg"
                                },
                                10.,
                                if self.consola_alta {
                                    "Reducir"
                                } else {
                                    "Ampliar"
                                },
                                &o,
                            )
                            .on_click(cx.listener(|d, _, _, cx| {
                                d.consola_alta = !d.consola_alta;
                                d.ajustar(crate::preferencias::CONSOLA_ALTA, d.consola_alta.into());
                                cx.notify();
                            })),
                        )
                        .child(
                            boton_icono(
                                "consola-ocultar",
                                "ui/cerrar.svg",
                                9.,
                                "Ocultar (Ctrl Ñ)",
                                &o,
                            )
                            .on_click(move |_, w, cx| {
                                deck.update(cx, |d, cx| d.alternar_panel(Panel::Terminal, w, cx))
                            }),
                        ),
                )
                .child(div().flex_1().min_h_0().child(vista)),
        )
    }

    pub fn cuerpo_tui(&self, p: &Pestana, tui: &Tui, t: &Tema, cx: &mut Context<Self>) -> Div {
        let (e, nombre) = tui.estado();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(espacio::E4)
                    .px(espacio::E6)
                    .border_b_1()
                    .border_color(t.borde)
                    .child(simbolo(e, 14., t, cx))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(texto::TITULO_3.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.titulo.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(texto::META.0))
                            .text_color(t.estado(e))
                            .child(nombre),
                    )
                    .child(div().flex_1())
                    .when(p.modo_pestana == ModoPestana::Terminal, |d| {
                        d.child(
                            boton_secundario("a-chat", "Pasar al chat", 28., t)
                                .tooltip(pista_de("Sigue la misma sesión con la vista de agentes"))
                                .on_click(cx.listener(|d, _, w, cx| d.cambiar_de_modo(w, cx))),
                        )
                    }),
            )
            .child(div().flex_1().min_h_0().child(tui.vista.clone()))
    }
}
