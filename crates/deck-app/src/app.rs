//! Estado de la ventana: pestañas, vistas y comandos hacia el gestor.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_channel::Receiver;
use claude_protocol::ModoPermisos;
use deck_core::{
    Actividad, Adjunto, Cambio, Comando, Decision, ErrorGestor, Evento, Gestor, Lanzador,
    PRINCIPAL, Sesion, SesionEnDisco, Tarjeta,
};
use deck_hooks::ServidorHooks;
use deck_sprint::Azure;
use deck_store::{ModoPestana, PestanaGuardada, Store, Workspace};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

use crate::abrir::Asociaciones;
use crate::actualizar::Actualizacion;
use crate::avisos::Aviso;
use crate::bandeja::{self, DeBandeja};
use crate::barra::{Carril, Marca, alto_de};
use crate::campo::{Campo, EventoCampo};
use crate::capas::FilaCapa;
use crate::configuracion::Configuracion;
use crate::consolas::Tui;
use crate::documento::Documento;
use crate::importar::{self, PorConfirmar};
use crate::markdown;
use crate::orden_pestanas::Desplazos;
use crate::pestanas;
use crate::preferencias::{self, Disposicion, Preferencias};
use crate::presentacion::{self as pr, Fila, Linea, Tipo, Vista as Vistazo};
use crate::ramas::{self, Repositorio};
use crate::rastreo::Rastreo;
use crate::registro::{self, EnFondo};
use crate::rutas::{Buscador, Referencia};
use crate::snippets::{self, Snippet};
use crate::sprint::Tablero;
use crate::sucesos::{Clase, Suceso, Vistos};
use crate::tema::{Estado, Tema};
use crate::terminal::VistaTerminal;
use crate::texto_sel::Textos;

pub const CHAT_MIN: f32 = 420.;
pub const CHAT_MAX: f32 = 900.;
pub const CHAT_DEFECTO: f32 = 620.;
/// Umbral con el que se enciende compactar solo.
pub const AUTOCOMPACTAR: f64 = 0.85;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vista {
    Flujo,
    Global,
    Detalle,
    /// Chat ancho con los agentes en una columna.
    Amplio,
}

impl Vista {
    pub fn clave(self) -> &'static str {
        match self {
            Vista::Flujo => "flujo",
            Vista::Global => "global",
            Vista::Detalle => "detalle",
            Vista::Amplio => "amplio",
        }
    }

    pub fn desde(s: Option<&str>) -> Vista {
        match s {
            Some("global") => Vista::Global,
            Some("detalle") => Vista::Detalle,
            Some("amplio") => Vista::Amplio,
            _ => Vista::Flujo,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    Modelo,
    Modo,
    ConfirmarAutoTotal,
    Respaldo,
    /// Menú contextual de una pestaña, donde se hizo clic.
    Pestana(usize, Point<Pixels>),
    /// La ruta de `ruta_menu`, donde se hizo clic.
    Ruta(Point<Pixels>),
    /// El texto seleccionado o el mensaje donde se hizo clic.
    Texto(Point<Pixels>),
    /// Desde cuándo se ocultan los agentes terminados.
    Umbral(Point<Pixels>),
    /// Las pestañas que no caben en la barra.
    MasPestanas(Point<Pixels>),
    /// Modelos con los que repetir el turno que acaba en esa entrada.
    Reintentar(usize),
}

/// Lo que se abre por encima de toda la ventana.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Capa {
    Paleta,
    Sesiones,
    Atajos,
    Autocompactado,
    Config,
    Snippets,
    Asociaciones,
    /// La sesión que se va a abrir parece viva en otra app.
    EnUso,
}

/// Comando con barra que anuncia el CLI.
#[derive(Clone, Debug, PartialEq)]
pub struct ComandoCli {
    pub nombre: String,
    pub descripcion: String,
}

pub struct Renombrando {
    pub id: String,
    pub campo: Entity<Campo>,
    _avisos: [Subscription; 2],
}

impl Renombrando {
    pub fn nuevo(id: String, campo: Entity<Campo>, avisos: [Subscription; 2]) -> Self {
        Renombrando {
            id,
            campo,
            _avisos: avisos,
        }
    }
}

pub struct Busqueda {
    pub campo: Entity<Campo>,
    /// Filas del chat que coinciden y cuál se está viendo.
    pub filas: Vec<usize>,
    pub actual: usize,
}

/// Lo que ofrece el campo de mensaje al escribir `/` o `@`.
#[derive(Clone, Debug, PartialEq)]
pub struct Sugerencia {
    pub texto: String,
    pub detalle: String,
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

/// Lo que se prepara antes de abrir la ventana.
pub struct Arranque {
    pub almacen: Arc<Store>,
    /// No había estado guardado: se trae lo de Claude Deck v1.
    pub primera_vez: bool,
    /// Dónde quedó un estado ilegible, si lo había.
    pub apartado: Option<PathBuf>,
    pub eventos: Receiver<Evento>,
    pub ordenes_bandeja: Receiver<DeBandeja>,
    pub informe: Option<registro::Informe>,
}

/// Los de la barra lateral: solo uno abierto a la vez.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    Salud,
    Ramas,
    Sprint,
    Terminal,
}

/// Segundos entre dos guardados del historial de las terminales.
const GUARDAR_HISTORIAL: u64 = 15;

pub struct Pestana {
    pub id: String,
    /// Lo que se lee en la barra: el nombre que puso el usuario o la carpeta,
    /// numerada si se repite.
    pub titulo: String,
    /// De qué va la conversación.
    pub tema: Option<String>,
    /// Lo puso el usuario: no se deduce de la conversación.
    pub titulo_manual: bool,
    pub creada_ms: u64,
    pub cwd: PathBuf,
    pub sesion: Option<Sesion>,
    pub modelos: Vec<Modelo>,
    pub modelo: Option<String>,
    /// Modelo de respaldo elegido y con cuál se lanzó el CLI.
    pub respaldo: Option<String>,
    pub respaldo_lanzado: Option<String>,
    /// Al terminar el proceso se vuelve a lanzar.
    pub reabrir: bool,
    pub modo: ModoPermisos,
    /// Ya aceptó Auto total en esta pestaña: no se vuelve a preguntar.
    pub auto_total_confirmado: bool,
    pub error: Option<String>,
    /// El proceso de `claude` ya no está: hay que retomar para escribir.
    pub parada: bool,
    pub detenida: bool,
    pub campo: Entity<Campo>,
    pub comandos: Vec<ComandoCli>,
    /// Archivos del proyecto para `@`; se leen al primer uso.
    pub archivos: Option<Rc<Vec<String>>>,
    pub sugerencias: Vec<Sugerencia>,
    pub sugerida: usize,
    /// Desde dónde reemplaza la sugerencia.
    pub sugerir_desde: usize,
    /// Posición al recorrer los mensajes enviados, desde el más reciente.
    pub historial: Option<usize>,
    pub borrador: String,
    pub adjuntos: Vec<Adjunto>,
    pub busqueda: Option<Busqueda>,
    /// Solo en las pestañas de terminal: la TUI de `claude`.
    pub tui: Option<Tui>,
    pub consolas: Vec<Entity<VistaTerminal>>,
    /// Ya se abrieron las guardadas: desde aquí manda `consolas`.
    pub consolas_leidas: bool,
    pub consola: usize,
    /// Lo que hay que buscar en cuanto se pinte la conversación.
    pub buscar_al_conectar: Option<String>,
    /// Restaurada sin lanzar su proceso, hasta que se abre o se le escribe.
    pub dormida: bool,
    /// `sesion` es solo la conversación guardada: aún no hay proceso.
    pub de_lectura: bool,
    /// Cuándo se escribió el transcript que se está mostrando.
    pub pintado_ms: Option<u64>,
    pub pintando: bool,
    /// Tiene una conversación anterior que retomar.
    pub con_historia: bool,
    /// Lo escrito con la pestaña dormida se manda en cuanto conecta.
    pub enviar_al_conectar: bool,
    pub modo_pestana: ModoPestana,

    vistos: Vistos,
    pub filas: Vec<Fila>,
    pub lista: ListState,
    pub carril: Carril,
    pub md: HashMap<usize, Rc<Vec<markdown::Bloque>>>,
    /// Archivos cambiados por cada turno terminado y cuáles están desplegados.
    pub cambios: HashMap<usize, Rc<Vec<pr::CambioArchivo>>>,
    pub cambios_abiertos: HashSet<usize>,
    pub vistazos: HashMap<String, Vistazo>,
    pub razonamientos: HashSet<usize>,

    pub vista: Vista,
    pub solo_chat: bool,
    pub agente_abierto: Option<String>,
    pub agente_detalle: String,
    pub seleccion: Option<Seleccion>,
    /// Primera fila del chat que dejó de ser la misma desde el último cuadro.
    pub filas_cambiadas: Cell<Option<usize>>,
    pub visor: Option<Visor>,
    /// Tarjetas que el usuario abrió o cerró a mano.
    pub plegado: HashMap<String, bool>,
    pub zoom: f32,
    pub documentos: Vec<Entity<Documento>>,
    /// El que ocupa el sitio de la vista de agentes.
    pub documento: Option<usize>,
    /// Estaba en «Solo chat» al abrir el primero.
    pub volver_a_solo_chat: bool,
    pub todos: bool,
    /// Enseña también los agentes que terminaron hace rato.
    pub ver_antiguos: bool,
    pub filtro: Option<Estado>,
    pub respuestas: HashMap<(String, usize), Vec<String>>,
    /// Respuesta escrita a mano a una pregunta.
    pub otras: HashMap<(String, usize), Entity<Campo>>,
}

impl Pestana {
    fn nueva(g: &PestanaGuardada, disposicion: Disposicion, cx: &mut Context<Deck>) -> Pestana {
        let campo = cx.new(|cx| Campo::nuevo("Pide algo o corrige el rumbo", cx));
        let id = g.id.clone();
        cx.subscribe(&campo, move |d: &mut Deck, _, e, cx| match e {
            EventoCampo::Enviar => d.enviar_mensaje(&id, cx),
            EventoCampo::Cambio => {
                Textos::de(cx).olvidar_mensaje();
                d.despertar_al_teclear(&id, cx);
                d.sugerir(&id, cx)
            }
            EventoCampo::Mover(n) => d.mover_sugerencia(&id, *n, cx),
            EventoCampo::Elegir => d.elegir_sugerencia(&id, cx),
            EventoCampo::Historial(n) => d.recorrer_historial(&id, *n, cx),
            EventoCampo::Adjuntar(a) => d.adjuntar(&id, a.clone(), cx),
        })
        .detach();
        let deck = cx.weak_entity();
        let documentos = disposicion
            .documentos
            .into_iter()
            .map(|r| cx.new(|cx| Documento::nuevo(r, g.cwd.clone(), deck.clone(), cx)))
            .collect();
        let lista = ListState::new(1, ListAlignment::Top, px(400.));
        lista.set_follow_mode(FollowMode::Tail);
        Pestana {
            id: g.id.clone(),
            titulo: if g.titulo_manual {
                g.titulo.clone()
            } else {
                pestanas::nombre_carpeta(&g.cwd)
            },
            tema: pestanas::tema_guardado(g),
            titulo_manual: g.titulo_manual,
            creada_ms: g.creada_ms,
            cwd: g.cwd.clone(),
            sesion: None,
            modelos: Vec::new(),
            modelo: g.modelo.clone(),
            respaldo: g.modelo_respaldo.clone(),
            respaldo_lanzado: None,
            reabrir: false,
            auto_total_confirmado: g.auto_total_confirmado
                || g.modo_permisos.as_deref() == Some(ModoPermisos::BypassPermissions.como_str()),
            modo: g
                .modo_permisos
                .clone()
                .and_then(|m| serde_json::from_value(Value::String(m)).ok())
                .unwrap_or(ModoPermisos::Default),
            error: None,
            parada: false,
            detenida: false,
            campo,
            comandos: Vec::new(),
            archivos: None,
            sugerencias: Vec::new(),
            sugerida: 0,
            sugerir_desde: 0,
            historial: None,
            borrador: String::new(),
            adjuntos: Vec::new(),
            busqueda: None,
            tui: None,
            consolas: Vec::new(),
            consolas_leidas: false,
            consola: 0,
            buscar_al_conectar: None,
            dormida: false,
            de_lectura: false,
            pintado_ms: None,
            pintando: false,
            con_historia: g.claude_session_id.is_some(),
            enviar_al_conectar: false,
            modo_pestana: g.modo,
            vistos: Vistos::default(),
            filas: Vec::new(),
            carril: Carril::nuevo(&lista, true),
            lista,
            md: HashMap::new(),
            cambios: HashMap::new(),
            cambios_abiertos: HashSet::new(),
            vistazos: HashMap::new(),
            razonamientos: HashSet::new(),
            vista: disposicion.vista,
            solo_chat: disposicion.solo_chat,
            agente_abierto: None,
            agente_detalle: PRINCIPAL.into(),
            seleccion: None,
            filas_cambiadas: Cell::new(None),
            visor: None,
            plegado: HashMap::new(),
            zoom: disposicion.zoom,
            documentos,
            documento: disposicion.documento,
            volver_a_solo_chat: false,
            todos: false,
            ver_antiguos: false,
            filtro: None,
            respuestas: HashMap::new(),
            otras: HashMap::new(),
        }
    }

    pub fn dormida(g: &PestanaGuardada, solo_chat: bool, cx: &mut Context<Deck>) -> Pestana {
        Pestana {
            dormida: true,
            ..Pestana::nueva(
                g,
                Disposicion {
                    solo_chat,
                    ..Default::default()
                },
                cx,
            )
        }
    }

    pub fn disposicion(&self, cx: &App) -> Disposicion {
        Disposicion {
            vista: self.vista,
            solo_chat: self.solo_chat,
            zoom: self.zoom,
            documentos: (self.documentos.iter())
                .map(|d| d.read(cx).ruta.clone())
                .collect(),
            documento: self.documento,
        }
    }

    pub fn estado(&self) -> (Estado, &'static str) {
        if self.error.is_some() {
            return (Estado::Error, Estado::Error.nombre());
        }
        if self.dormida {
            return match self.con_historia {
                true => (Estado::EnCola, "En pausa"),
                false => (Estado::EnCola, "En reposo"),
            };
        }
        if let Some(t) = &self.tui {
            return t.estado();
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
        self.sesion.is_some() && !self.de_lectura && !self.parada
    }

    /// Su proceso ya se pidió, pero todavía no contesta.
    pub fn arrancando(&self) -> bool {
        !self.dormida && !self.parada && (self.sesion.is_none() || self.de_lectura)
    }

    pub fn puede_enviar(&self, cx: &App) -> bool {
        (self.puede_escribir() || self.dormida || self.arrancando())
            && (!self.adjuntos.is_empty() || !self.campo.read(cx).texto().trim().is_empty())
    }

    pub fn nombre_de_modelo(&self, valor: &str) -> String {
        self.modelos
            .iter()
            .find(|x| x.valor == *valor)
            .map_or_else(|| pr::nombre_modelo(valor), |x| x.nombre.clone())
    }

    /// El CLI sigue con otro modelo de respaldo que el elegido.
    pub fn respaldo_pendiente(&self) -> bool {
        self.puede_escribir() && self.respaldo != self.respaldo_lanzado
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
            self.cambios.clear();
            self.cambios_abiertos.clear();
            self.vistos = Vistos::de(&a);
            self.modo = a.salud.modo_permisos.unwrap_or(self.modo);
            // Otra lectura puede empezar en otro mensaje: las alturas medidas no
            // valen.
            self.filas.clear();
            self.lista.reset(1);
            self.rehacer_filas(&a);
        }
        self.sesion = Some(s);
        self.de_lectura = false;
        self.lista.set_follow_mode(FollowMode::Tail);
    }

    /// Muestra la conversación guardada mientras no hay proceso.
    pub fn mostrar_guardada(&mut self, s: Sesion) {
        // El modo es el que se eligió en la pestaña, no el de aquel transcript.
        let modo = self.modo;
        self.conectar(s);
        self.modo = modo;
        self.de_lectura = true;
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
        // Añadir por el final no cambia las que ya había.
        if iguales < self.filas.len() {
            let antes = self.filas_cambiadas.get().unwrap_or(iguales);
            self.filas_cambiadas.set(Some(antes.min(iguales)));
        }
        self.filas = nuevas;
        let mut pesos = self.carril.pesos();
        pesos.recortar(iguales);
        for f in &self.filas[iguales..] {
            pesos.poner(alto_estimado(f, a));
        }
        pesos.poner(alto_en_curso(a));
    }

    /// Dónde están los mensajes del usuario.
    pub fn marcas_del_carril(&self, color: Hsla) -> Vec<Marca> {
        let pesos = self.carril.pesos();
        (self.filas.iter().enumerate())
            .filter(|(_, f)| matches!(f, Fila::Usuario(_)))
            .map(|(i, _)| (pesos.marca(i), color))
            .collect()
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
                // Lo que se nombró antes de crearse ya puede ser un enlace.
                Cambio::Ocupado => self.md.clear(),
                Cambio::Modo => self.modo = a.salud.modo_permisos.unwrap_or(self.modo),
                _ => {}
            }
        }
        if lista {
            self.rehacer_filas(&a);
        } else {
            let n = self.filas.len();
            self.lista.remeasure_items(n..n + 1);
            let mut pesos = self.carril.pesos();
            pesos.recortar(n);
            pesos.poner(alto_en_curso(&a));
        }
        // Una llamada cambia de alto al fallar, al plegarse su grupo o al salir
        // de la memoria, y eso solo le pasa a las recientes.
        if lista || cambios.iter().any(|c| matches!(c, Cambio::Tarjeta(_))) {
            self.remedir_llamadas();
        }
    }

    fn novedades(&mut self, cambios: &[Cambio]) -> Vec<Suceso> {
        let Some(s) = self.sesion.clone() else {
            return Vec::new();
        };
        self.vistos
            .novedades(&self.id, &self.titulo, &s.actividad(), cambios, ahora_ms())
    }

    fn remedir_llamadas(&self) {
        for i in self.filas.len().saturating_sub(40)..self.filas.len() {
            if matches!(self.filas[i], Fila::Herramientas(_)) {
                self.lista.remeasure_items(i..i + 1);
            }
        }
    }
}

fn alto_estimado(f: &Fila, a: &Actividad) -> f32 {
    match f {
        Fila::Usuario(i) | Fila::Texto(i) => match a.linea.get(*i) {
            Some(
                deck_core::Entrada::Usuario { texto, .. } | deck_core::Entrada::Texto { texto, .. },
            ) => alto_de(texto),
            _ => 30.,
        },
        Fila::Agentes(v) => 20. + 50. * v.len() as f32,
        _ => 36.,
    }
}

/// La última fila: lo que se está escribiendo.
fn alto_en_curso(a: &Actividad) -> f32 {
    match a.en_curso.get(PRINCIPAL) {
        Some(s) if a.ocupado => alto_de(s),
        _ if a.ocupado => 36.,
        _ => 1.,
    }
}

pub struct Deck {
    pub gestor: Gestor,
    pub pestanas: Vec<Pestana>,
    pub activa: usize,
    pub ancho_chat: f32,
    pub arrastrando: bool,
    pub panel: Option<Panel>,
    pub consola_alta: bool,
    pub repositorio: Option<Repositorio>,
    pub leyendo_ramas: bool,
    pub config: Configuracion,
    pub azure: Arc<Azure>,
    pub tablero: Option<Tablero>,
    pub snippets: Vec<Snippet>,
    pub editor_snippets: Option<snippets::Editor>,
    pub hooks: Option<ServidorHooks>,
    pub almacen: Arc<Store>,
    pub centro: bool,
    pub centro_por_proyecto: bool,
    pub registro: VecDeque<Suceso>,
    pub menu: Option<Menu>,
    pub ultimas: usize,
    pub aviso: Option<String>,
    /// La sesión anterior no acabó bien.
    pub informe: Option<registro::Informe>,
    /// Lo último que se registró de cada sitio que enseña errores.
    errores_vistos: HashMap<String, String>,
    pub foco: FocusHandle,

    pub capa: Option<Capa>,
    pub buscador: Entity<Campo>,
    pub filas_capa: Rc<Vec<FilaCapa>>,
    pub elegida: usize,
    pub lista_capa: UniformListScrollHandle,
    pub sesiones: Rc<Vec<SesionEnDisco>>,
    pub cargando_sesiones: bool,
    pub rastreo: Rastreo,

    pub avisos: Vec<Aviso>,
    pub ventana_activa: bool,
    pub hwnd: isize,

    /// Ids de pestaña, de la usada más recientemente a la que menos.
    pub recientes: Vec<String>,
    pub transicion: Option<pestanas::Transicion>,
    pub desplazos: Desplazos,
    pub asociaciones: Asociaciones,
    pub ruta_menu: Option<Referencia>,
    /// Si existen los archivos de las tarjetas, para no preguntarlo en cada cuadro.
    existen: RefCell<HashMap<PathBuf, (Instant, bool)>>,
    pub arrastrada: Option<String>,
    /// Primera pestaña a la vista cuando no caben todas.
    pub primera: std::cell::Cell<usize>,
    /// 0 si no se oculta ninguno.
    pub horas_antiguos: u64,
    /// Dónde quedó pintado el indicador de la pestaña activa.
    pub indicador: std::cell::Cell<Option<f32>>,
    /// Hay una pregunta a la vista sobre documentos sin guardar.
    pub preguntando: bool,
    pub cerradas: Vec<PestanaGuardada>,
    pub renombrando: Option<Renombrando>,
    /// Las pestañas nuevas empiezan en «Solo chat».
    pub solo_chat_nuevas: bool,
    /// Pestaña cuyo proceso acaba de cerrarse para volver a lanzarlo.
    relanzar: Option<String>,
    pub por_confirmar: Option<PorConfirmar>,
    pub actualizacion: Actualizacion,
    /// La que el usuario dejó para otro momento.
    pub version_descartada: Option<String>,
    /// Sesiones que esta app cerró y cuándo: su transcript es reciente por eso.
    pub soltadas: HashMap<String, u64>,
}

pub fn ahora_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn manija(window: &Window) -> isize {
    match raw_window_handle::HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(raw_window_handle::RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

/// Lee los ajustes antes de abrir la ventana, para no parpadear de tema.
pub fn tema_de(ajustes: &Value) -> Tema {
    if Preferencias::leer(ajustes).oscuro {
        Tema::oscuro()
    } else {
        Tema::claro()
    }
}

impl Deck {
    pub fn crear_gestor(
        store: Store,
        cx: &App,
    ) -> std::io::Result<(Gestor, Option<PathBuf>, Receiver<Evento>)> {
        let ejecutor = cx.background_executor().clone();
        let lanzar: Lanzador = Arc::new(move |f| ejecutor.en_fondo(f).detach());
        let (tx, rx) = async_channel::unbounded();
        let (gestor, apartado) = Gestor::nuevo(store, lanzar, tx)?;
        Ok((gestor, apartado, rx))
    }

    pub fn nuevo(
        gestor: Gestor,
        Arranque {
            almacen,
            apartado,
            primera_vez,
            eventos,
            ordenes_bandeja,
            informe,
        }: Arranque,
        carpeta: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let importado = primera_vez
            .then(|| importar::al_estrenar(&gestor, &almacen))
            .flatten();
        importar::corregir_permisos(&gestor);
        let estado = gestor.estado();
        let ajustes = &estado.ajustes;
        let prefs = Preferencias::leer(ajustes);
        let buscador = cx.new(|cx| Campo::de_una_linea("Buscar", cx));
        buscador.update(cx, |c, _| c.con_lista(true));
        cx.subscribe_in(&buscador, window, |d, _, e, window, cx| match e {
            EventoCampo::Cambio => {
                d.rastrear(cx);
                d.rehacer_capa(cx)
            }
            EventoCampo::Mover(n) => d.mover_en_capa(*n, cx),
            EventoCampo::Elegir => d.elegir_en_capa(d.elegida, window, cx),
            _ => {}
        })
        .detach();
        let mut d = Deck {
            pestanas: Vec::new(),
            activa: 0,
            ancho_chat: prefs.ancho_chat,
            arrastrando: false,
            panel: None,
            consola_alta: prefs.consola_alta,
            repositorio: None,
            leyendo_ramas: false,
            config: Configuracion::default(),
            azure: Arc::new(Azure::nuevo(
                std::env::var_os("USERPROFILE").unwrap_or_default(),
            )),
            tablero: None,
            snippets: snippets::leer(ajustes),
            editor_snippets: None,
            hooks: None,
            almacen,
            centro: false,
            centro_por_proyecto: prefs.centro_por_proyecto,
            registro: VecDeque::new(),
            menu: None,
            ultimas: prefs.ultimas,
            aviso: apartado.map(|r| {
                format!(
                    "El estado guardado estaba dañado; la copia quedó en {}",
                    r.display()
                )
            }),
            foco: cx.focus_handle(),
            capa: None,
            buscador,
            filas_capa: Rc::default(),
            elegida: 0,
            lista_capa: UniformListScrollHandle::new(),
            sesiones: Rc::default(),
            cargando_sesiones: false,
            rastreo: Rastreo::default(),
            avisos: Vec::new(),
            ventana_activa: window.is_window_active(),
            hwnd: manija(window),
            recientes: Vec::new(),
            transicion: None,
            desplazos: Desplazos::default(),
            asociaciones: Asociaciones::leer(ajustes),
            ruta_menu: None,
            existen: Default::default(),
            arrastrada: None,
            primera: Default::default(),
            horas_antiguos: prefs.horas_antiguos,
            indicador: Default::default(),
            preguntando: false,
            cerradas: Vec::new(),
            renombrando: None,
            solo_chat_nuevas: prefs.solo_chat_nuevas,
            relanzar: None,
            por_confirmar: None,
            actualizacion: Actualizacion::default(),
            version_descartada: None,
            soltadas: importar::soltadas(ajustes),
            gestor,
            informe,
            errores_vistos: HashMap::new(),
        };

        for p in &estado.pestanas {
            let w = estado
                .workspaces
                .iter()
                .find(|w| w.pestanas.contains(&p.id));
            if w.is_some() && w.map(|w| &w.nombre) == estado.workspace_activo.as_ref() {
                d.activa = d.pestanas.len();
            }
            let disposicion =
                w.map_or_else(Disposicion::default, |w| Disposicion::leer(&w.disposicion));
            let mut p = Pestana::nueva(p, disposicion, cx);
            p.dormida = true;
            d.pestanas.push(p);
        }

        d.recientes
            .extend(d.pestanas.get(d.activa).map(|p| p.id.clone()));
        d.escuchar(eventos, cx);
        d.escuchar_hooks(cx);
        d.podar_historiales();
        d.latir(cx);
        d.vigilar_versiones(cx);
        bandeja::vestir(d.hwnd);
        bandeja::activar(prefs.bandeja);
        d.resumir_en_bandeja();
        cx.observe_window_activation(window, |d, window, cx| {
            d.ventana_activa = window.is_window_active();
            d.podar_avisos();
            cx.notify();
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(o) = ordenes_bandeja.recv().await {
                let r = this.update_in(cx, |d, window, cx| match o {
                    DeBandeja::Mostrar => bandeja::mostrar(d.hwnd),
                    DeBandeja::Salir => {
                        if !d.sin_guardar(cx).is_empty() {
                            bandeja::mostrar(d.hwnd);
                        }
                        d.salir(window, cx)
                    }
                });
                if r.is_err() {
                    break;
                }
            }
        })
        .detach();
        // Recién importadas, v1 puede seguir abierta con ellas: no se despierta
        // ninguna hasta que el usuario lo pida.
        let estrenada = importado.is_some();
        d.aviso = d.aviso.take().or(importado);
        d.enfocar(window, cx);
        if let Some(c) = carpeta {
            d.abrir_carpeta(c, cx);
            d.enfocar(window, cx);
        } else if let Some(id) = d.actual().map(|p| p.id.clone()) {
            d.al_mostrar(&id, !estrenada, cx);
            d.enfocar(window, cx);
        }
        d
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
                        if let Some(id) = d.relanzar.take() {
                            d.retomar_pestana(&id, cx);
                        }
                    }
                    d.podar_avisos();
                    d.resumir_en_bandeja();
                    cx.notify();
                });
                if vivo.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Todo error que se enseña queda también en el registro, una vez.
    pub fn registrar_errores(&mut self) {
        let sesion = "La sesión terminó: ";
        let mut ahora: HashMap<String, String> = self
            .pestanas
            .iter()
            .filter_map(|p| {
                let e = p.error.as_ref().filter(|e| !e.starts_with(sesion))?;
                Some((format!("sesión {}", p.id), e.clone()))
            })
            .collect();
        ahora.extend(self.aviso.clone().map(|e| ("aviso".into(), e)));
        ahora.extend((self.config.error.clone()).map(|e| ("configuración".into(), e)));
        let git = self.repositorio.as_ref().and_then(|r| r.info.error.clone());
        ahora.extend(git.map(|e| ("git".into(), e)));
        for (donde, e) in &ahora {
            if self.errores_vistos.get(donde) != Some(e) {
                log::warn!("{donde}: {e}");
            }
        }
        self.errores_vistos = ahora;
    }

    /// Los relojes de lo que está en curso avanzan cada segundo.
    fn latir(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut latidos = 0u64;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let r = this.update(cx, |d, cx| {
                    if registro::fallos_de_fondo() > 0 {
                        d.aviso = Some(
                            "Falló una tarea interna y quedó en el registro. Si algo no termina, repítelo"
                                .into(),
                        );
                        cx.notify();
                    }
                    d.envejecer_avisos(Duration::from_secs(1), cx);
                    if let Some(x) = d.actual().and_then(Pestana::documento_activo) {
                        x.update(cx, |x, cx| x.vigilar(cx));
                    }
                    latidos += 1;
                    if latidos.is_multiple_of(ramas::REFRESCO) && d.ventana_activa {
                        d.leer_ramas(cx);
                    }
                    if latidos.is_multiple_of(GUARDAR_HISTORIAL) {
                        d.guardar_historiales(false, cx);
                    }
                    let late = if d.centro {
                        d.pestanas.iter().any(Pestana::ocupada)
                    } else {
                        d.pestanas.get(d.activa).is_some_and(Pestana::ocupada)
                    };
                    if late {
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
        if (p.sesion.is_none() || p.de_lectura)
            && let Some(s) = sesion
        {
            p.conectar(s);
        }
        match e {
            Evento::Cambios { cambios, .. } => {
                p.aplicar(&cambios);
                let nuevos = p.novedades(&cambios);
                for s in nuevos {
                    self.suceso(s);
                }
                if cambios
                    .iter()
                    .any(|c| matches!(c, Cambio::Entrada(_) | Cambio::Sesion))
                {
                    self.titular(&id);
                }
            }
            Evento::Catalogo { catalogo, .. } => {
                p.modelos = modelos(&catalogo);
                p.comandos = comandos(&catalogo);
            }
            Evento::Error { mensaje, .. } => p.error = Some(mensaje),
            Evento::Terminada { codigo, .. } if p.reabrir => {
                log::info!("sesión {id}: el CLI salió con código {codigo:?} para reiniciarse");
                p.reabrir = false;
                self.relanzar = Some(id);
            }
            Evento::Terminada { codigo, stderr, .. } => {
                p.parada = true;
                let nivel = if codigo == Some(0) || p.detenida {
                    log::Level::Info
                } else {
                    log::Level::Error
                };
                // Sin su stderr, que puede citar la conversación.
                log::log!(
                    nivel,
                    "sesión {id}: el CLI salió con código {codigo:?} y {} bytes de error",
                    stderr.len()
                );
                // Tras un turno interrumpido el CLI sale con código 1 sin que
                // haya fallado nada.
                if codigo != Some(0) && !p.detenida {
                    let detalle = pr::acortar(pr::limpiar(&stderr).trim(), 400);
                    let texto = if detalle.is_empty() {
                        "La sesión terminó de forma inesperada".into()
                    } else {
                        format!("La sesión terminó: {detalle}")
                    };
                    p.error = Some(texto.clone());
                    let s = Suceso {
                        ms: ahora_ms(),
                        pestana: id,
                        clase: Clase::Fallo,
                        titulo: format!("{} se detuvo", p.titulo),
                        texto,
                        permiso: None,
                    };
                    self.suceso(s);
                }
            }
        }
    }

    fn conectar(&mut self, id: &str, r: Result<Sesion, ErrorGestor>, cx: &mut Context<Self>) {
        if let Some(p) = self.pestanas.iter_mut().find(|p| p.id == id) {
            p.respaldo_lanzado = p.respaldo.clone();
            match r {
                Ok(s) => {
                    log::info!("sesión {id} abierta en {}", p.cwd.display());
                    p.conectar(s)
                }
                Err(e) => {
                    p.parada = true;
                    p.error = Some(e.to_string());
                }
            }
        }
        self.titular(id);
        let pendiente = self
            .pestana_de(id)
            .is_some_and(|p| std::mem::take(&mut p.enviar_al_conectar) && p.sesion.is_some());
        if pendiente {
            self.enviar_mensaje(id, cx);
        }
        self.buscar_lo_pendiente(id, cx);
        cx.notify();
    }

    /// Lo que se eligió mientras el proceso arrancaba, que salió con lo de antes.
    fn poner_al_dia(
        &self,
        id: &str,
        s: Option<&Sesion>,
        modelo: Option<String>,
        modo: Option<String>,
    ) {
        let (Some(s), Some(p)) = (s, self.pestanas.iter().find(|p| p.id == id)) else {
            return;
        };
        if p.modelo != modelo {
            s.enviar(Comando::CambiarModelo {
                modelo: p.modelo.clone(),
            });
        }
        if modo.as_deref().unwrap_or("default") != p.modo.como_str() {
            s.enviar(Comando::CambiarModo { modo: p.modo });
        }
    }

    pub fn buscar_lo_pendiente(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(q) = self
            .pestana_de(id)
            .and_then(|p| p.buscar_al_conectar.take())
        {
            self.poner_busqueda(id, &q, cx);
        }
    }

    pub fn actual(&self) -> Option<&Pestana> {
        self.pestanas.get(self.activa)
    }

    pub fn actual_mut(&mut self) -> Option<&mut Pestana> {
        self.pestanas.get_mut(self.activa)
    }

    pub fn enfocar(&self, window: &mut Window, cx: &mut Context<Self>) {
        let foco = match self.actual() {
            Some(p) if !self.centro => match (self.consola_visible(), &p.tui) {
                (Some(c), _) => c.focus_handle(cx),
                (None, Some(t)) => t.vista.focus_handle(cx),
                _ if p.dormida && p.modo_pestana != ModoPestana::Agentes => self.foco.clone(),
                _ => p.campo.focus_handle(cx),
            },
            _ => self.foco.clone(),
        };
        window.focus(&foco, cx);
    }

    /// El archivo de una llamada, si sigue ahí.
    pub fn archivo_de(&self, c: &Tarjeta, cwd: &Path) -> Option<Referencia> {
        const VALE: Duration = Duration::from_secs(5);
        let ruta = pr::ruta_de(&c.entrada)?;
        let existe = |r: &Path| {
            let mut m = self.existen.borrow_mut();
            if let Some((cuando, si)) = m.get(r)
                && cuando.elapsed() < VALE
            {
                return *si;
            }
            if m.len() > 1000 {
                m.clear();
            }
            let si = r.exists();
            m.insert(r.to_owned(), (Instant::now(), si));
            si
        };
        let mut r = Buscador::nuevo(cwd, &existe).entera(ruta)?;
        r.linea = r.linea.or_else(|| {
            let n = c.entrada.get("offset").and_then(Value::as_u64)?;
            u32::try_from(n).ok().filter(|n| *n > 0)
        });
        Some(r)
    }

    pub fn persistir(&mut self, f: impl FnOnce(&mut deck_store::EstadoDeck)) {
        if let Err(e) = self.gestor.modificar(f) {
            self.aviso = Some(e.to_string());
        }
    }

    pub fn ajustar(&mut self, clave: &str, v: Value) {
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
        self.mostrar_pestana(i);
        self.asentar_pestana(cx);
        self.enfocar(window, cx);
        cx.notify();
    }

    pub fn mostrar_pestana(&mut self, i: usize) {
        if i != self.activa || self.centro {
            self.transicion = Some(pestanas::Transicion::desde(self.indicador.get()));
        }
        self.activa = i;
        self.centro = false;
        self.menu = None;
    }

    /// Lo que cuesta de elegir una pestaña: guardarla como última y, si es una
    /// terminal en pausa, lanzarla.
    pub fn asentar_pestana(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.actual().map(|p| p.id.clone()) else {
            return;
        };
        self.recientes.retain(|x| *x != id);
        self.recientes.insert(0, id.clone());
        self.persistir(|e| {
            e.workspace_activo = e
                .workspaces
                .iter()
                .find(|w| w.pestanas.contains(&id))
                .map(|w| w.nombre.clone());
        });
        self.podar_avisos();
        self.al_abrir_panel(cx);
        self.al_mostrar(&id, true, cx);
    }

    pub fn ir_a_pestana(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.pestanas.iter().position(|p| p.id == id) {
            self.elegir_pestana(i, window, cx)
        }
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
        self.abrir_guardada(
            PestanaGuardada {
                cwd,
                ..Default::default()
            },
            cx,
        )
    }

    /// Pestaña nueva con lo que ya traiga `g`: una sesión que retomar, un
    /// título, un modelo.
    pub fn abrir_guardada(&mut self, g: PestanaGuardada, cx: &mut Context<Self>) {
        let cwd = g.cwd.clone();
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
            creada_ms: ms,
            ..g
        };
        let disposicion = Disposicion {
            solo_chat: self.solo_chat_nuevas,
            ..Default::default()
        };
        let mut guardada = Value::Null;
        disposicion.escribir(&mut guardada, Some(Vec::new()));
        self.pestanas.push(Pestana::nueva(&g, disposicion, cx));
        self.activa = self.pestanas.len() - 1;
        self.centro = false;
        let id = g.id.clone();
        self.recientes.insert(0, id.clone());
        self.persistir(|e| {
            e.pestanas.push(g.clone());
            e.workspaces.push(Workspace {
                nombre: nombre.clone(),
                cwd,
                pestanas: vec![id],
                disposicion: guardada,
            });
            e.workspace_activo = Some(nombre);
        });
        self.lanzar(g, cx);
    }

    pub fn lanzar(&mut self, g: PestanaGuardada, cx: &mut Context<Self>) {
        if g.modo != ModoPestana::Agentes {
            return self.abrir_tui(&g, cx);
        }
        let id = g.id.clone();
        let (modelo, modo) = (g.modelo.clone(), g.modo_permisos.clone());
        let gestor = self.gestor.clone();
        let tarea = cx
            .background_executor()
            .en_fondo(async move { gestor.abrir(g) });
        cx.spawn(async move |this, cx| {
            let r = tarea.await;
            this.update(cx, |d, cx| {
                // Si se cerró mientras arrancaba, su proceso sobra.
                if !d.pestanas.iter().any(|p| p.id == id) {
                    let _ = d.gestor.cerrar(&id);
                    return;
                }
                d.poner_al_dia(&id, r.as_ref().ok(), modelo, modo);
                d.conectar(&id, r, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn retomar(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.actual().map(|p| p.id.clone()) {
            self.retomar_pestana(&id, cx);
        }
    }

    pub fn retomar_pestana(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(p) = self.pestanas.iter_mut().find(|p| p.id == id) else {
            return;
        };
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
        let Some(p) = self.pestanas.get(i) else {
            return;
        };
        let (id, documentos) = (p.id.clone(), p.documentos.clone());
        self.antes_de_cerrar(documentos, window, cx, move |d, window, cx| {
            if let Some(i) = d.pestanas.iter().position(|p| p.id == id) {
                d.cerrar_pestana_ya(i, window, cx);
            }
        });
    }

    /// Sin preguntar por los documentos con cambios.
    pub fn cerrar_pestana_ya(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.pestanas.len() {
            return;
        }
        let p = self.pestanas.remove(i);
        self.recientes.retain(|x| *x != p.id);
        self.renombrando = None;
        if let Some(g) = self
            .gestor
            .estado()
            .pestanas
            .into_iter()
            .find(|g| g.id == p.id)
        {
            // Una dormida no la tocó esta app: si es reciente, es de otra.
            if let Some(s) = g.claude_session_id.clone().filter(|_| !p.dormida) {
                self.soltadas.insert(s, ahora_ms());
            }
            self.cerradas.push(g);
        }
        log::info!("sesión {} cerrada por el usuario", p.id);
        if let Err(e) = self.gestor.cerrar(&p.id) {
            self.aviso = Some(e.to_string());
        }
        self.persistir(|e| e.workspaces.retain(|w| !w.pestanas.is_empty()));
        // Como en el navegador: se vuelve a la que se usaba antes.
        let anterior = self
            .recientes
            .first()
            .and_then(|id| self.pestanas.iter().position(|p| p.id == *id));
        self.activa = anterior.unwrap_or(0);
        self.elegir_pestana(self.activa, window, cx);
        cx.notify();
    }

    /// Con el modo bandeja, cerrar la ventana solo la esconde.
    pub fn cerrar_ventana(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !bandeja::activa() {
            if !self.sin_guardar(cx).is_empty() {
                self.salir(window, cx);
                return false;
            }
            self.despedir(cx);
            return true;
        }
        bandeja::ocultar(self.hwnd);
        let ya = |a: &Value| a.get("bandeja_explicada").is_some();
        if !ya(&self.gestor.estado().ajustes) {
            self.ajustar("bandeja_explicada", true.into());
            bandeja::avisar(
                "Claude Deck sigue abierto",
                "Tus sesiones continúan. Haz clic en el icono para volver, o sal desde su menú.",
                self.hwnd,
            );
        }
        false
    }

    /// Cierra la app, tras preguntar por los documentos con cambios.
    pub fn salir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let documentos = self.sin_guardar(cx);
        self.antes_de_cerrar(documentos, window, cx, |d, _, cx| {
            d.despedir(cx);
            cx.quit()
        });
    }

    /// Al salir se cierra la entrada de cada CLI para que termine por su
    /// cuenta y deje el transcript completo.
    pub fn despedir(&mut self, cx: &mut Context<Self>) {
        log::info!("se cierra la app");
        self.guardar_historiales(true, cx);
        self.soltar_todas();
        bandeja::activar(false);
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
        if !p.puede_enviar(cx) {
            return;
        }
        if p.dormida {
            return self.despertar(&id.to_owned(), true, cx);
        }
        if p.arrancando() {
            p.enviar_al_conectar = true;
            return;
        }
        let texto = p.campo.update(cx, |c, cx| c.tomar(cx));
        let adjuntos = std::mem::take(&mut p.adjuntos);
        if let Some(s) = &p.sesion {
            s.enviar(if adjuntos.is_empty() {
                Comando::Enviar { texto }
            } else {
                Comando::EnviarConAdjuntos { texto, adjuntos }
            });
        }
        p.sugerencias.clear();
        p.error = None;
        p.historial = None;
        p.lista.set_follow_mode(FollowMode::Tail);
        cx.notify();
    }

    /// Repite el mensaje que originó el turno `n` con otro modelo, que queda
    /// elegido. El CLI atiende las órdenes por orden: el cambio llega antes.
    pub fn reintentar_con(&mut self, n: usize, modelo: String, cx: &mut Context<Self>) {
        self.menu = None;
        let mensaje = self.actual().and_then(|p| {
            let a = p.sesion.as_ref()?.actividad();
            pr::mensaje_de_turno(&a, n)
        });
        let Some(texto) = mensaje else {
            self.aviso = Some("No hay un mensaje de texto que repetir".into());
            return cx.notify();
        };
        self.elegir_modelo(modelo, cx);
        self.comando(Comando::Enviar { texto });
        self.ir_al_final(cx);
    }

    pub fn detener(&mut self, cx: &mut Context<Self>) {
        self.comando(Comando::Interrumpir);
        if let Some(p) = self.actual_mut() {
            p.detenida = true;
        }
        cx.notify();
    }

    pub fn detener_agente(&mut self, agente: String, cx: &mut Context<Self>) {
        self.comando(Comando::DetenerAgente { agente });
        cx.notify();
    }

    pub fn compactar(&mut self) {
        self.comando(Comando::Enviar {
            texto: "/compact".into(),
        });
    }

    pub fn responder(&mut self, request_id: String, decision: Decision, cx: &mut Context<Self>) {
        // Se puede responder desde el Centro de mando o un aviso, sin que la
        // pestaña sea la activa.
        let duena = self.pestanas.iter_mut().find(|p| {
            p.sesion.as_ref().is_some_and(|s| {
                s.actividad()
                    .permisos
                    .iter()
                    .any(|x| x.request_id == request_id)
            })
        });
        if let Some(p) = duena {
            p.respuestas.retain(|(r, _), _| *r != request_id);
            p.otras.retain(|(r, _), _| *r != request_id);
            if let Some(s) = &p.sesion {
                s.enviar(Comando::ResponderPermiso {
                    request_id,
                    decision,
                });
            }
        }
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

    /// `--fallback-model` solo se lee al arrancar: una sesión sin mensajes se
    /// reinicia sola y las demás lo ofrecen.
    pub fn elegir_respaldo(&mut self, valor: Option<String>, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(p) = self.actual_mut() {
            p.respaldo = valor.clone();
            let id = p.id.clone();
            let sin_empezar = p.filas.is_empty() && !p.ocupada();
            let pendiente = p.respaldo_pendiente();
            self.persistir(|e| {
                if let Some(p) = e.pestana_mut(&id) {
                    p.modelo_respaldo = valor;
                }
            });
            if pendiente && sin_empezar {
                self.reiniciar(cx);
            }
        }
        cx.notify();
    }

    /// Cierra el CLI y lo vuelve a lanzar con `--resume`.
    pub fn reiniciar(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.actual_mut() else { return };
        if p.ocupada() || !p.puede_escribir() {
            return;
        }
        p.reabrir = true;
        self.comando(Comando::Cerrar);
        cx.notify();
    }

    pub fn adjuntar(&mut self, id: &str, a: Vec<Adjunto>, cx: &mut Context<Self>) {
        if let Some(p) = self.pestanas.iter_mut().find(|p| p.id == id) {
            for x in a {
                if !p.adjuntos.contains(&x) {
                    p.adjuntos.push(x);
                }
            }
        }
        cx.notify();
    }

    pub fn pedir_adjuntos(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.actual().map(|p| p.id.clone()) else {
            return;
        };
        let r = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Adjuntar".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(rutas))) = r.await {
                let a = rutas
                    .into_iter()
                    .map(|ruta| Adjunto::Archivo { ruta })
                    .collect();
                this.update(cx, |d, cx| d.adjuntar(&id, a, cx)).ok();
            }
        })
        .detach();
    }

    pub fn elegir_modo(&mut self, modo: ModoPermisos, cx: &mut Context<Self>) {
        self.menu = None;
        self.comando(Comando::CambiarModo { modo });
        let Some(p) = self.actual_mut() else { return };
        p.modo = modo;
        p.auto_total_confirmado |= modo == ModoPermisos::BypassPermissions;
        let (id, confirmado) = (p.id.clone(), p.auto_total_confirmado);
        // Sin proceso no habrá quien confirme el cambio y lo guarde.
        self.persistir(|e| {
            if let Some(p) = e.pestana_mut(&id) {
                p.modo_permisos = Some(modo.como_str().to_owned());
                p.auto_total_confirmado = confirmado;
            }
        });
        cx.notify();
    }

    // ------------------------------------------------------------ vistas

    pub fn elegir_vista(&mut self, vista: Vista, cx: &mut Context<Self>) {
        if let Some(p) = self.actual_mut() {
            p.vista = vista;
            p.documento = None;
            p.volver_a_solo_chat = false;
            p.solo_chat = false;
            p.lista.remeasure();
            p.visor = None;
        }
        self.guardar_disposicion(cx);
        cx.notify();
    }

    fn con_documento(&self) -> bool {
        self.actual().is_some_and(|p| p.documento.is_some())
    }

    pub fn alternar_amplio(&mut self, cx: &mut Context<Self>) {
        let v = match self.actual().map(|p| p.vista) {
            Some(Vista::Amplio) if !self.con_documento() => Vista::Flujo,
            _ => Vista::Amplio,
        };
        self.elegir_vista(v, cx);
    }

    pub fn guardar_disposicion(&mut self, cx: &App) {
        self.guardar_disposicion_de(self.activa, cx);
    }

    pub fn guardar_disposicion_de(&mut self, i: usize, cx: &App) {
        let Some(p) = self.pestanas.get(i) else {
            return;
        };
        let id = p.id.clone();
        let d = p.disposicion(cx);
        let consolas = p
            .consolas_leidas
            .then(|| p.consolas.iter().map(|c| c.read(cx).id.clone()).collect());
        self.persistir(|e| {
            if let Some(w) = e.workspaces.iter_mut().find(|w| w.pestanas.contains(&id)) {
                d.escribir(&mut w.disposicion, consolas);
            }
        });
    }

    pub fn alternar_solo_chat(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.actual_mut() {
            p.solo_chat = !p.solo_chat;
            // El ancho de lectura cambia y con él todas las alturas.
            p.lista.remeasure();
        }
        self.guardar_disposicion(cx);
        cx.notify();
    }

    pub fn salir_de_solo_chat(&mut self, cx: &mut Context<Self>) {
        if self.actual().is_some_and(|p| p.solo_chat) {
            self.alternar_solo_chat(cx);
        }
    }

    pub fn alternar_solo_chat_nuevas(&mut self, cx: &mut Context<Self>) {
        self.solo_chat_nuevas = !self.solo_chat_nuevas;
        self.ajustar(preferencias::SOLO_CHAT, json!(self.solo_chat_nuevas));
        cx.notify();
    }

    /// Abre un agente en el flujo (`None` vuelve a la sesión completa).
    pub fn abrir_agente(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self
            .actual()
            .is_some_and(|p| p.vista != Vista::Flujo || p.solo_chat || p.documento.is_some())
        {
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
            p.remedir_llamadas();
        }
        cx.notify();
    }

    pub fn abrir_visor(&mut self, t: &Tarjeta, cx: &mut Context<Self>) {
        self.salir_de_solo_chat(cx);
        if let Some(v) = self.actual().map(|p| p.vista)
            && (v == Vista::Amplio || self.con_documento())
        {
            self.elegir_vista(if v == Vista::Amplio { Vista::Flujo } else { v }, cx);
        }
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
                .en_fondo(async move { leer_archivo(&ruta) });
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
        self.ajustar(preferencias::ULTIMAS, json!(n));
        cx.notify();
    }

    pub fn alternar_tema(&mut self, cx: &mut Context<Self>) {
        let t = if cx.global::<Tema>().es_oscuro {
            Tema::claro()
        } else {
            Tema::oscuro()
        };
        crate::edicion::vestir(&t, cx);
        cx.set_global(t);
        self.ajustar(
            preferencias::TEMA,
            json!(if t.es_oscuro { "oscuro" } else { "claro" }),
        );
        cx.refresh_windows();
    }

    pub fn soltar_divisor(&mut self, cx: &mut Context<Self>) {
        if self.arrastrando {
            self.arrastrando = false;
            self.ajustar(preferencias::ANCHO_CHAT, json!(self.ancho_chat));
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
            // De un documento se vuelve a la vista que había.
            Some(v) if self.con_documento() => v,
            Some(Vista::Flujo) => Vista::Global,
            Some(Vista::Global) => Vista::Detalle,
            Some(Vista::Detalle) => Vista::Amplio,
            _ => Vista::Flujo,
        };
        self.elegir_vista(v, cx);
    }

    /// Cierra lo último que se abrió encima; si no hay nada, detiene el turno.
    pub fn escapar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.renombrando.take().is_some() || self.capa.take().is_some() {
            return self.enfocar(window, cx);
        }
        if self.menu.take().is_some() {
            return;
        }
        if std::mem::take(&mut self.centro) {
            return self.enfocar(window, cx);
        }
        if let Some(d) = self.documento_enfocado(window, cx) {
            if !d.update(cx, |d, cx| d.escapar(window, cx)) {
                self.enfocar(window, cx);
            }
            return;
        }
        let Some(p) = self.actual_mut() else { return };
        if !p.sugerencias.is_empty() {
            p.sugerencias.clear();
            return p.campo.update(cx, |c, _| c.con_lista(false));
        }
        if p.busqueda.take().is_some() {
            return self.enfocar(window, cx);
        }
        if p.visor.take().is_some()
            || p.seleccion.take().is_some()
            || p.agente_abierto.take().is_some()
        {
            return;
        }
        if p.ocupada() {
            self.detener(cx);
        }
    }
}

fn comandos(catalogo: &Value) -> Vec<ComandoCli> {
    let texto = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    catalogo
        .get("commands")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| ComandoCli {
            nombre: texto(c, "name"),
            descripcion: texto(c, "description"),
        })
        .filter(|c| !c.nombre.is_empty())
        .collect()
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
