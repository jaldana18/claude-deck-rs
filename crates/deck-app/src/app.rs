//! Estado de la ventana: pestañas, vistas y comandos hacia el gestor.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_channel::Receiver;
use claude_protocol::ModoPermisos;
use deck_core::{
    Actividad, Cambio, Comando, Decision, ErrorGestor, Evento, Gestor, Lanzador, PRINCIPAL, Sesion,
    Tarjeta,
};
use deck_store::{PestanaGuardada, Store, Workspace};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

use crate::campo::{Campo, EventoCampo};
use crate::markdown;
use crate::presentacion::{self as pr, Fila, Linea, Tipo, Vista as Vistazo};
use crate::tema::{Estado, Tema};

actions!(
    deck,
    [
        CambiarVista,
        SiguientePermiso,
        NuevaPestana,
        PestanaSiguiente,
        PestanaAnterior,
        Escapar
    ]
);

pub fn atajos() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("ctrl-e", CambiarVista, None),
        KeyBinding::new("ctrl-j", SiguientePermiso, None),
        KeyBinding::new("ctrl-t", NuevaPestana, None),
        KeyBinding::new("ctrl-tab", PestanaSiguiente, None),
        KeyBinding::new("ctrl-shift-tab", PestanaAnterior, None),
        KeyBinding::new("escape", Escapar, None),
    ]
}

pub const CHAT_MIN: f32 = 420.;
pub const CHAT_MAX: f32 = 900.;
const CHAT_DEFECTO: f32 = 620.;
/// Umbral del interruptor de compactar solo.
pub const AUTOCOMPACTAR: f64 = 0.85;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vista {
    Flujo,
    Global,
    Detalle,
}

impl Vista {
    fn clave(self) -> &'static str {
        match self {
            Vista::Flujo => "flujo",
            Vista::Global => "global",
            Vista::Detalle => "detalle",
        }
    }

    fn desde(s: Option<&str>) -> Vista {
        match s {
            Some("global") => Vista::Global,
            Some("detalle") => Vista::Detalle,
            _ => Vista::Flujo,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    Modelo,
    Modo,
    ConfirmarAutoTotal,
}

#[derive(Clone, Debug)]
pub struct Modelo {
    /// Valor que entiende el CLI.
    pub valor: String,
    pub nombre: String,
    pub descripcion: String,
}

/// Archivo abierto en el lugar del flujo. Guarda su propia copia: sigue abierto
/// aunque la llamada salga de memoria.
pub struct Visor {
    pub ruta: PathBuf,
    pub titulo: String,
    pub quien: String,
    pub cambios: Rc<Vec<Linea>>,
    /// Se lee del disco al pedirlo y se suelta al cerrar el visor.
    pub completo: Option<Rc<Vec<Linea>>>,
    pub ver_completo: bool,
    pub error: Option<String>,
}

/// La llamada elegida en el flujo, con lo que se muestra ya calculado.
pub struct Seleccion {
    pub tarjeta: Tarjeta,
    pub diff: Option<Rc<Vec<Linea>>>,
    pub entrada: SharedString,
    pub salida: SharedString,
}

impl Seleccion {
    fn de(t: &Tarjeta) -> Seleccion {
        Seleccion {
            diff: pr::lineas_diff(t).map(Rc::new),
            entrada: pr::texto_entrada(t).into(),
            salida: pr::texto_salida(t).into(),
            tarjeta: t.clone(),
        }
    }
}

pub struct Pestana {
    pub id: String,
    pub titulo: String,
    pub cwd: PathBuf,
    pub sesion: Option<Sesion>,
    pub modelos: Vec<Modelo>,
    pub modelo: Option<String>,
    pub modo: ModoPermisos,
    pub error: Option<String>,
    /// El proceso de `claude` ya no está: hay que retomar para escribir.
    pub parada: bool,
    pub detenida: bool,
    pub campo: Entity<Campo>,

    pub filas: Vec<Fila>,
    pub lista: ListState,
    pub md: HashMap<usize, Rc<Vec<markdown::Bloque>>>,
    pub vistazos: HashMap<String, Vistazo>,
    pub razonamientos: HashSet<usize>,

    pub vista: Vista,
    pub agente_abierto: Option<String>,
    pub agente_detalle: String,
    pub seleccion: Option<Seleccion>,
    pub visor: Option<Visor>,
    /// Tarjetas que el usuario abrió o cerró a mano.
    pub plegado: HashMap<String, bool>,
    pub zoom: f32,
    pub todos: bool,
    pub filtro: Option<Estado>,
    pub respuestas: HashMap<(String, usize), String>,
}

impl Pestana {
    fn nueva(g: &PestanaGuardada, vista: Vista, cx: &mut Context<Deck>) -> Pestana {
        let campo = cx.new(|cx| Campo::nuevo("Pide algo o corrige el rumbo", cx));
        let id = g.id.clone();
        cx.subscribe(&campo, move |d: &mut Deck, _, e, cx| match e {
            EventoCampo::Enviar => d.enviar_mensaje(&id, cx),
            EventoCampo::Cambio => cx.notify(),
        })
        .detach();
        let lista = ListState::new(1, ListAlignment::Top, px(400.));
        lista.set_follow_mode(FollowMode::Tail);
        Pestana {
            id: g.id.clone(),
            titulo: g.titulo.clone(),
            cwd: g.cwd.clone(),
            sesion: None,
            modelos: Vec::new(),
            modelo: g.modelo.clone(),
            modo: g
                .modo_permisos
                .clone()
                .and_then(|m| serde_json::from_value(Value::String(m)).ok())
                .unwrap_or(ModoPermisos::Default),
            error: None,
            parada: false,
            detenida: false,
            campo,
            filas: Vec::new(),
            lista,
            md: HashMap::new(),
            vistazos: HashMap::new(),
            razonamientos: HashSet::new(),
            vista,
            agente_abierto: None,
            agente_detalle: PRINCIPAL.into(),
            seleccion: None,
            visor: None,
            plegado: HashMap::new(),
            zoom: 1.,
            todos: false,
            filtro: None,
            respuestas: HashMap::new(),
        }
    }

    pub fn estado(&self) -> (Estado, &'static str) {
        if self.error.is_some() {
            return (Estado::Error, Estado::Error.nombre());
        }
        match &self.sesion {
            Some(s) => pr::estado_pestana(&s.actividad(), self.detenida),
            None => (Estado::EnCola, "Retomando"),
        }
    }

    pub fn ocupada(&self) -> bool {
        self.sesion.as_ref().is_some_and(|s| s.actividad().ocupado)
    }

    pub fn puede_escribir(&self) -> bool {
        self.sesion.is_some() && !self.parada
    }

    fn conectar(&mut self, s: Sesion) {
        self.error = None;
        self.parada = false;
        {
            let a = s.actividad();
            for t in a.tarjetas() {
                self.anotar(t);
            }
            self.md.clear();
            self.rehacer_filas(&a);
        }
        self.sesion = Some(s);
        self.lista.set_follow_mode(FollowMode::Tail);
    }

    fn anotar(&mut self, t: &Tarjeta) {
        self.vistazos
            .entry(t.id.clone())
            .or_insert_with(|| Vistazo {
                agente: t.agente.clone(),
                tipo: Tipo::de(t),
            });
    }

    /// Recalcula las filas del chat y avisa a la lista solo de lo que cambió:
    /// así conserva la posición y las alturas ya medidas.
    fn rehacer_filas(&mut self, a: &Actividad) {
        let nuevas = pr::filas(a, &self.vistazos);
        let iguales = self
            .filas
            .iter()
            .zip(&nuevas)
            .take_while(|(x, y)| x == y)
            .count();
        // La fila final (texto en curso o actividad) no está en `filas`.
        self.lista
            .splice(iguales..self.filas.len() + 1, nuevas.len() + 1 - iguales);
        self.filas = nuevas;
    }

    fn aplicar(&mut self, cambios: &[Cambio]) {
        let Some(s) = self.sesion.clone() else { return };
        let a = s.actividad();
        let mut lista = false;
        for c in cambios {
            match c {
                Cambio::Tarjeta(id) => {
                    if let Some(t) = a.tarjeta(id) {
                        self.anotar(t);
                        if self.seleccion.as_ref().is_some_and(|s| s.tarjeta.id == *id) {
                            self.seleccion = Some(Seleccion::de(t));
                        }
                    }
                }
                Cambio::Entrada(_) | Cambio::Sesion => lista = true,
                Cambio::Ocupado if a.ocupado => self.detenida = false,
                _ => {}
            }
        }
        if lista {
            self.rehacer_filas(&a);
        } else {
            let n = self.filas.len();
            self.lista.remeasure_items(n..n + 1);
        }
        // Una llamada cambia de alto al fallar, al plegarse su grupo o al salir
        // de la memoria, y eso solo le pasa a las recientes.
        if lista || cambios.iter().any(|c| matches!(c, Cambio::Tarjeta(_))) {
            for i in self.filas.len().saturating_sub(40)..self.filas.len() {
                if matches!(self.filas[i], Fila::Herramientas(_)) {
                    self.lista.remeasure_items(i..i + 1);
                }
            }
        }
    }
}

pub struct Deck {
    pub gestor: Gestor,
    pub pestanas: Vec<Pestana>,
    pub activa: usize,
    pub ancho_chat: f32,
    pub arrastrando: bool,
    pub salud: bool,
    pub menu: Option<Menu>,
    pub ultimas: usize,
    pub aviso: Option<String>,
    pub foco: FocusHandle,
}

pub fn ahora_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Lee los ajustes antes de abrir la ventana, para no parpadear de tema.
pub fn tema_de(ajustes: &Value) -> Tema {
    match ajustes.get("tema").and_then(Value::as_str) {
        Some("oscuro") => Tema::oscuro(),
        _ => Tema::claro(),
    }
}

impl Deck {
    pub fn crear_gestor(
        store: Store,
        cx: &App,
    ) -> std::io::Result<(Gestor, Option<PathBuf>, Receiver<Evento>)> {
        let ejecutor = cx.background_executor().clone();
        let lanzar: Lanzador = Arc::new(move |f| ejecutor.spawn(f).detach());
        let (tx, rx) = async_channel::unbounded();
        let (gestor, apartado) = Gestor::nuevo(store, lanzar, tx)?;
        Ok((gestor, apartado, rx))
    }

    pub fn nuevo(
        gestor: Gestor,
        apartado: Option<PathBuf>,
        eventos: Receiver<Evento>,
        carpeta: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let estado = gestor.estado();
        let ajustes = &estado.ajustes;
        let mut d = Deck {
            pestanas: Vec::new(),
            activa: 0,
            ancho_chat: ajustes
                .get("ancho_chat")
                .and_then(Value::as_f64)
                .map_or(CHAT_DEFECTO, |v| v as f32)
                .clamp(CHAT_MIN, CHAT_MAX),
            arrastrando: false,
            salud: false,
            menu: None,
            ultimas: match ajustes.get("ultimas").and_then(Value::as_u64) {
                Some(n @ (3 | 5 | 8)) => n as usize,
                _ => 5,
            },
            aviso: apartado.map(|r| {
                format!(
                    "El estado guardado estaba dañado; la copia quedó en {}",
                    r.display()
                )
            }),
            foco: cx.focus_handle(),
            gestor,
        };

        for p in &estado.pestanas {
            let w = estado
                .workspaces
                .iter()
                .find(|w| w.pestanas.contains(&p.id));
            if w.is_some() && w.map(|w| &w.nombre) == estado.workspace_activo.as_ref() {
                d.activa = d.pestanas.len();
            }
            let vista = Vista::desde(
                w.and_then(|w| w.disposicion.get("vista"))
                    .and_then(Value::as_str),
            );
            d.pestanas.push(Pestana::nueva(p, vista, cx));
        }

        d.escuchar(eventos, cx);
        d.latir(cx);
        d.restaurar(carpeta, cx);
        d.enfocar(window, cx);
        d
    }

    /// Lanzar los procesos y releer los transcripts tarda: la ventana se pinta
    /// antes y las pestañas se conectan cuando están listas.
    fn restaurar(&mut self, carpeta: Option<PathBuf>, cx: &mut Context<Self>) {
        let g = self.gestor.clone();
        let tarea = cx.background_executor().spawn(async move { g.restaurar() });
        cx.spawn(async move |this, cx| {
            let r = tarea.await;
            this.update(cx, |d, cx| {
                for (id, r) in r {
                    d.conectar(&id, r, cx);
                }
                if let Some(c) = carpeta {
                    d.abrir_carpeta(c, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn escuchar(&self, eventos: Receiver<Evento>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while let Ok(e) = eventos.recv().await {
                // Se vacía la cola de una vez: una ráfaga de texto en curso
                // cuesta un solo repintado.
                let mut lote = vec![e];
                while let Ok(e) = eventos.try_recv() {
                    lote.push(e);
                }
                let vivo = this.update(cx, |d, cx| {
                    for e in lote {
                        d.evento(e);
                    }
                    cx.notify();
                });
                if vivo.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Los relojes de lo que está en curso avanzan cada segundo.
    fn latir(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let r = this.update(cx, |d, cx| {
                    if d.pestanas.get(d.activa).is_some_and(Pestana::ocupada) {
                        cx.notify();
                    }
                });
                if r.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn evento(&mut self, e: Evento) {
        let id = match &e {
            Evento::Cambios { pestana, .. }
            | Evento::Catalogo { pestana, .. }
            | Evento::Error { pestana, .. }
            | Evento::Terminada { pestana, .. } => pestana.clone(),
        };
        let sesion = self.gestor.sesion(&id);
        let Some(p) = self.pestanas.iter_mut().find(|p| p.id == id) else {
            return;
        };
        // Los primeros eventos pueden adelantarse a la respuesta de `abrir`.
        if p.sesion.is_none()
            && let Some(s) = sesion
        {
            p.conectar(s);
        }
        match e {
            Evento::Cambios { cambios, .. } => p.aplicar(&cambios),
            Evento::Catalogo { catalogo, .. } => p.modelos = modelos(&catalogo),
            Evento::Error { mensaje, .. } => p.error = Some(mensaje),
            Evento::Terminada { codigo, stderr, .. } => {
                p.parada = true;
                // Tras un turno interrumpido el CLI sale con código 1 sin que
                // haya fallado nada.
                if codigo != Some(0) && !p.detenida {
                    let detalle = pr::acortar(pr::limpiar(&stderr).trim(), 400);
                    p.error = Some(if detalle.is_empty() {
                        "La sesión terminó de forma inesperada".into()
                    } else {
                        format!("La sesión terminó: {detalle}")
                    });
                }
            }
        }
    }

    fn conectar(&mut self, id: &str, r: Result<Sesion, ErrorGestor>, cx: &mut Context<Self>) {
        if let Some(p) = self.pestanas.iter_mut().find(|p| p.id == id) {
            match r {
                Ok(s) => p.conectar(s),
                Err(e) => {
                    p.parada = true;
                    p.error = Some(e.to_string());
                }
            }
        }
        cx.notify();
    }

    pub fn actual(&self) -> Option<&Pestana> {
        self.pestanas.get(self.activa)
    }

    pub fn actual_mut(&mut self) -> Option<&mut Pestana> {
        self.pestanas.get_mut(self.activa)
    }

    pub fn enfocar(&self, window: &mut Window, cx: &mut Context<Self>) {
        let foco = match self.actual() {
            Some(p) => p.campo.focus_handle(cx),
            None => self.foco.clone(),
        };
        window.focus(&foco, cx);
    }

    fn persistir(&mut self, f: impl FnOnce(&mut deck_store::EstadoDeck)) {
        if let Err(e) = self.gestor.modificar(f) {
            self.aviso = Some(e.to_string());
        }
    }

    fn ajustar(&mut self, clave: &str, v: Value) {
        self.persistir(|e| {
            if !e.ajustes.is_object() {
                e.ajustes = json!({});
            }
            e.ajustes[clave] = v;
        });
    }

    // ------------------------------------------------------------ pestañas

    pub fn elegir_pestana(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.pestanas.len() {
            return;
        }
        self.activa = i;
        self.menu = None;
        let id = self.pestanas[i].id.clone();
        self.persistir(|e| {
            e.workspace_activo = e
                .workspaces
                .iter()
                .find(|w| w.pestanas.contains(&id))
                .map(|w| w.nombre.clone());
        });
        self.enfocar(window, cx);
        cx.notify();
    }

    pub fn pedir_carpeta(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let r = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Abrir proyecto".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let elegida = match r.await {
                Ok(Ok(Some(rutas))) => rutas.into_iter().next(),
                Ok(Err(e)) => {
                    this.update(cx, |d, cx| {
                        d.aviso = Some(format!("No se pudo abrir el selector: {e}"));
                        cx.notify();
                    })
                    .ok();
                    None
                }
                _ => None,
            };
            if let Some(c) = elegida {
                this.update_in(cx, |d, window, cx| {
                    d.abrir_carpeta(c, cx);
                    d.enfocar(window, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn abrir_carpeta(&mut self, cwd: PathBuf, cx: &mut Context<Self>) {
        let base = cwd
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| cwd.display().to_string());
        // `workspace_activo` se guarda por nombre, así que no puede repetirse.
        let usados: HashSet<String> = self
            .gestor
            .estado()
            .workspaces
            .into_iter()
            .map(|w| w.nombre)
            .collect();
        let nombre = (1..)
            .map(|n| {
                if n == 1 {
                    base.clone()
                } else {
                    format!("{base} {n}")
                }
            })
            .find(|n| !usados.contains(n))
            .unwrap_or(base);
        let ms = ahora_ms();
        let g = PestanaGuardada {
            id: format!("p{ms}-{}", self.pestanas.len()),
            titulo: nombre.clone(),
            cwd: cwd.clone(),
            creada_ms: ms,
            ..Default::default()
        };
        self.pestanas.push(Pestana::nueva(&g, Vista::Flujo, cx));
        self.activa = self.pestanas.len() - 1;
        let id = g.id.clone();
        self.persistir(|e| {
            e.pestanas.push(g.clone());
            e.workspaces.push(Workspace {
                nombre: nombre.clone(),
                cwd,
                pestanas: vec![id],
                disposicion: json!({ "vista": Vista::Flujo.clave() }),
            });
            e.workspace_activo = Some(nombre);
        });
        self.lanzar(g, cx);
    }

    fn lanzar(&mut self, g: PestanaGuardada, cx: &mut Context<Self>) {
        let id = g.id.clone();
        let gestor = self.gestor.clone();
        let tarea = cx
            .background_executor()
            .spawn(async move { gestor.abrir(g) });
        cx.spawn(async move |this, cx| {
            let r = tarea.await;
            this.update(cx, |d, cx| {
                // Si se cerró mientras arrancaba, su proceso sobra.
                if !d.pestanas.iter().any(|p| p.id == id) {
                    let _ = d.gestor.cerrar(&id);
                    return;
                }
                d.conectar(&id, r, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn retomar(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.actual_mut() else { return };
        p.sesion = None;
        p.error = None;
        p.parada = false;
        let id = p.id.clone();
        let guardada = self
            .gestor
            .estado()
            .pestanas
            .into_iter()
            .find(|p| p.id == id);
        if let Some(g) = guardada {
            self.lanzar(g, cx);
        }
    }

    pub fn cerrar_pestana(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.pestanas.len() {
            return;
        }
        let p = self.pestanas.remove(i);
        if let Err(e) = self.gestor.cerrar(&p.id) {
            self.aviso = Some(e.to_string());
        }
        self.persistir(|e| e.workspaces.retain(|w| !w.pestanas.is_empty()));
        if self.activa > i || self.activa >= self.pestanas.len() {
            self.activa = self.activa.saturating_sub(1);
        }
        self.elegir_pestana(self.activa, window, cx);
        cx.notify();
    }

    /// Al salir se cierra la entrada de cada CLI para que termine por su
    /// cuenta y deje el transcript completo.
    pub fn despedir(&self) {
        for p in &self.pestanas {
            if let Some(s) = &p.sesion {
                s.enviar(Comando::Cerrar);
            }
        }
    }

    // ------------------------------------------------------------ comandos

    fn comando(&self, c: Comando) {
        if let Some(s) = self.actual().and_then(|p| p.sesion.as_ref()) {
            s.enviar(c);
        }
    }

    pub fn enviar_mensaje(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(p) = self.pestanas.iter_mut().find(|p| p.id == id) else {
            return;
        };
        if !p.puede_escribir() || p.campo.read(cx).texto().trim().is_empty() {
            return;
        }
        let texto = p.campo.update(cx, |c, cx| c.tomar(cx));
        if let Some(s) = &p.sesion {
            s.enviar(Comando::Enviar { texto });
        }
        p.error = None;
        p.lista.set_follow_mode(FollowMode::Tail);
        cx.notify();
    }

    pub fn detener(&mut self, cx: &mut Context<Self>) {
        self.comando(Comando::Interrumpir);
        if let Some(p) = self.actual_mut() {
            p.detenida = true;
        }
        cx.notify();
    }

    pub fn compactar(&mut self) {
        self.comando(Comando::Enviar {
            texto: "/compact".into(),
        });
    }

    pub fn responder(&mut self, request_id: String, decision: Decision, cx: &mut Context<Self>) {
        if let Some(p) = self.actual_mut() {
            p.respuestas.retain(|(r, _), _| *r != request_id);
            // Para una edición, «siempre» es pasar la sesión a Auto-editar. El
            // backend no reenvía el aviso del CLI y el selector mentiría.
            let edita = p.sesion.as_ref().is_some_and(|s| {
                s.actividad()
                    .permisos
                    .iter()
                    .any(|x| x.request_id == request_id && pr::edita_archivos(&x.herramienta))
            });
            if edita && decision == Decision::PermitirSiempre && p.modo == ModoPermisos::Default {
                p.modo = ModoPermisos::AcceptEdits;
            }
        }
        self.comando(Comando::ResponderPermiso {
            request_id,
            decision,
        });
        cx.notify();
    }

    pub fn elegir_modelo(&mut self, valor: String, cx: &mut Context<Self>) {
        self.menu = None;
        // «default» no es un modelo: es volver al que elija el CLI.
        let modelo = Some(valor).filter(|v| v != "default");
        self.comando(Comando::CambiarModelo {
            modelo: modelo.clone(),
        });
        if let Some(p) = self.actual_mut() {
            p.modelo = modelo.clone();
            let id = p.id.clone();
            self.persistir(|e| {
                if let Some(p) = e.pestana_mut(&id) {
                    p.modelo = modelo;
                }
            });
        }
        cx.notify();
    }

    pub fn elegir_modo(&mut self, modo: ModoPermisos, cx: &mut Context<Self>) {
        self.menu = None;
        self.comando(Comando::CambiarModo { modo });
        if let Some(p) = self.actual_mut() {
            p.modo = modo;
            let id = p.id.clone();
            self.persistir(|e| {
                if let Some(p) = e.pestana_mut(&id) {
                    p.modo_permisos = Some(modo.como_str().into());
                }
            });
        }
        cx.notify();
    }

    pub fn alternar_autocompactar(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.actual().map(|p| p.cwd.clone()) else {
            return;
        };
        self.persistir(|e| {
            let p = e.prefs_mut(&cwd);
            p.autocompactar = match p.autocompactar {
                Some(_) => None,
                None => Some(AUTOCOMPACTAR),
            };
        });
        cx.notify();
    }

    // ------------------------------------------------------------ vistas

    pub fn elegir_vista(&mut self, vista: Vista, cx: &mut Context<Self>) {
        if let Some(p) = self.actual_mut() {
            p.vista = vista;
            p.visor = None;
            let id = p.id.clone();
            self.persistir(|e| {
                if let Some(w) = e.workspaces.iter_mut().find(|w| w.pestanas.contains(&id)) {
                    w.disposicion = json!({ "vista": vista.clave() });
                }
            });
        }
        cx.notify();
    }

    /// Abre un agente en el flujo (`None` vuelve a la sesión completa).
    pub fn abrir_agente(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.actual().is_some_and(|p| p.vista != Vista::Flujo) {
            self.elegir_vista(Vista::Flujo, cx);
        }
        if let Some(p) = self.actual_mut() {
            if let Some(id) = &id {
                p.agente_detalle = id.clone();
            }
            p.agente_abierto = id;
            p.seleccion = None;
            p.visor = None;
        }
        cx.notify();
    }

    pub fn ver_detalle(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(p) = self.actual_mut() {
            p.agente_detalle = id;
        }
        self.elegir_vista(Vista::Detalle, cx);
    }

    pub fn seleccionar(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(p) = self.actual_mut() {
            let misma = p.seleccion.as_ref().is_some_and(|s| s.tarjeta.id == id);
            p.seleccion = match &p.sesion {
                Some(s) if !misma => s.actividad().tarjeta(id).map(Seleccion::de),
                _ => None,
            };
        }
        cx.notify();
    }

    pub fn plegar(&mut self, id: String, abierta: bool, cx: &mut Context<Self>) {
        if let Some(p) = self.actual_mut() {
            p.plegado.insert(id, abierta);
        }
        cx.notify();
    }

    pub fn abrir_visor(&mut self, t: &Tarjeta, cx: &mut Context<Self>) {
        let Some(p) = self.actual_mut() else { return };
        let Some(ruta) = pr::ruta_de(&t.entrada) else {
            return;
        };
        let quien = p
            .sesion
            .as_ref()
            .and_then(|s| s.actividad().agente(&t.agente).map(pr::nombre_agente))
            .unwrap_or_default();
        let cambios = pr::lineas_diff(t);
        let sin_cambios = cambios.is_none();
        p.visor = Some(Visor {
            titulo: pr::ruta_corta(ruta, &p.cwd),
            ruta: if Path::new(ruta).is_absolute() {
                ruta.into()
            } else {
                p.cwd.join(ruta)
            },
            quien,
            cambios: Rc::new(cambios.unwrap_or_default()),
            completo: None,
            ver_completo: false,
            error: None,
        });
        if sin_cambios {
            self.ver_completo(true, cx);
        }
        cx.notify();
    }

    pub fn ver_completo(&mut self, completo: bool, cx: &mut Context<Self>) {
        let Some(v) = self.actual_mut().and_then(|p| p.visor.as_mut()) else {
            return;
        };
        v.ver_completo = completo;
        if completo && v.completo.is_none() {
            let ruta = v.ruta.clone();
            let pedida = ruta.clone();
            let tarea = cx
                .background_executor()
                .spawn(async move { leer_archivo(&ruta) });
            cx.spawn(async move |this, cx| {
                let r = tarea.await;
                this.update(cx, |d, cx| {
                    for v in d.pestanas.iter_mut().filter_map(|p| p.visor.as_mut()) {
                        if v.ruta == pedida {
                            match &r {
                                Ok(l) => v.completo = Some(Rc::new(l.clone())),
                                Err(e) => v.error = Some(e.clone()),
                            }
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    pub fn elegir_ultimas(&mut self, n: usize, cx: &mut Context<Self>) {
        self.ultimas = n;
        self.ajustar("ultimas", json!(n));
        cx.notify();
    }

    pub fn alternar_tema(&mut self, cx: &mut Context<Self>) {
        let t = if cx.global::<Tema>().es_oscuro {
            Tema::claro()
        } else {
            Tema::oscuro()
        };
        cx.set_global(t);
        self.ajustar("tema", json!(if t.es_oscuro { "oscuro" } else { "claro" }));
        cx.refresh_windows();
    }

    pub fn soltar_divisor(&mut self, cx: &mut Context<Self>) {
        if self.arrastrando {
            self.arrastrando = false;
            self.ajustar("ancho_chat", json!(self.ancho_chat));
            cx.notify();
        }
    }

    pub fn siguiente_permiso(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.pestanas.len();
        let con_permiso = (1..=n).map(|k| (self.activa + k) % n).find(|i| {
            self.pestanas[*i]
                .sesion
                .as_ref()
                .is_some_and(|s| !s.actividad().permisos.is_empty())
        });
        if let Some(i) = con_permiso {
            self.elegir_pestana(i, window, cx);
        }
    }

    pub fn siguiente_vista(&mut self, cx: &mut Context<Self>) {
        let v = match self.actual().map(|p| p.vista) {
            Some(Vista::Flujo) => Vista::Global,
            Some(Vista::Global) => Vista::Detalle,
            _ => Vista::Flujo,
        };
        self.elegir_vista(v, cx);
    }

    /// Cierra lo último que se abrió encima.
    pub fn escapar(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_none()
            && let Some(p) = self.actual_mut()
            && p.visor.take().is_none()
            && p.seleccion.take().is_none()
        {
            p.agente_abierto = None;
        }
        cx.notify();
    }
}

fn modelos(catalogo: &Value) -> Vec<Modelo> {
    let texto = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    catalogo
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|m| {
            let valor = texto(m, "value");
            let nombre = Some(texto(m, "displayName"))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| pr::nombre_modelo(&valor));
            Modelo {
                nombre,
                descripcion: texto(m, "description"),
                valor,
            }
        })
        .filter(|m| !m.valor.is_empty())
        .collect()
}

const ARCHIVO_MAX: u64 = 5 * 1024 * 1024;

fn leer_archivo(ruta: &Path) -> Result<Vec<Linea>, String> {
    let tamano = std::fs::metadata(ruta).map_err(|e| e.to_string())?.len();
    if tamano > ARCHIVO_MAX {
        return Err("El archivo pasa de 5 MB: ábrelo en el editor".into());
    }
    let bytes = std::fs::read(ruta).map_err(|e| e.to_string())?;
    if bytes.contains(&0) {
        return Err("Es un archivo binario".into());
    }
    Ok(String::from_utf8_lossy(&bytes)
        .lines()
        .enumerate()
        .map(|(i, l)| Linea {
            numero: Some(i as u64 + 1),
            signo: pr::Signo::Igual,
            texto: pr::limpiar(l),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui::*` trae su propia macro `test`.
    use core::prelude::v1::test;

    #[test]
    fn catalogo_con_y_sin_nombre_visible() {
        let m = modelos(&json!({"models":[
            {"value":"default","displayName":"Default (recommended)","description":"x"},
            {"value":"claude-haiku-4-5"},
            {"displayName":"sin valor"}
        ]}));
        assert_eq!(m.len(), 2);
        assert_eq!(m[1].nombre, "Haiku 4.5");
    }

    #[test]
    fn vista_guardada_desconocida_cae_en_flujo() {
        assert_eq!(Vista::desde(Some("inventada")), Vista::Flujo);
        assert_eq!(Vista::desde(Some(Vista::Global.clave())), Vista::Global);
    }
}
