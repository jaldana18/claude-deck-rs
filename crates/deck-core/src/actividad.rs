//! Reductor puro: convierte los mensajes del CLI en el modelo de vista
//! (árbol de agentes, tarjetas, permisos, salud y plan).
//!
//! No hace E/S ni lee el reloj: el instante llega como parámetro, así que se
//! prueba reproduciendo capturas reales.

use std::collections::{HashMap, HashSet, VecDeque};

use claude_protocol::mensajes::{Bloque, EventoStream, MetaResultado, Sistema, UsoModelo};
use claude_protocol::{
    DecisionPermiso, Mensaje, ModoPermisos, PermisoSolicitado, PeticionDelCli, herramienta_mcp,
};
use serde::Serialize;
use serde_json::Value;

use crate::modelo::*;
use crate::uso::{UsoAgente, repartir_costo};

/// Qué cambió tras aplicar un mensaje; la UI vuelve a leer solo eso.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Cambio {
    Sesion,
    Agente(IdAgente),
    Tarjeta(String),
    /// Índice de una entrada nueva en la línea de tiempo.
    Entrada(usize),
    TextoEnCurso(IdAgente),
    Permisos,
    /// Cambió el modo de permisos (`Salud::modo_permisos`).
    Modo,
    Salud,
    Plan,
    Ocupado,
}

#[derive(Debug, Default)]
pub struct Actividad {
    pub session_id: Option<String>,
    pub agentes: Vec<Agente>,
    pub linea: Vec<Entrada>,
    pub permisos: Vec<Permiso>,
    pub salud: Salud,
    pub plan: Vec<TareaPlan>,
    /// Texto que el modelo está escribiendo, por agente.
    pub en_curso: HashMap<IdAgente, String>,
    pub ocupado: bool,
    /// Llamadas en memoria; las viejas se sueltan (ver `LIMITE_LLAMADAS`).
    tarjetas: HashMap<String, Tarjeta>,
    /// Orden de llegada de las llamadas de cada agente.
    orden: HashMap<IdAgente, VecDeque<String>>,
    /// `task_id` → agente.
    tareas: HashMap<String, IdAgente>,
    /// Peticiones originales, necesarias para responder al CLI.
    solicitudes: HashMap<String, PermisoSolicitado>,
    denegadas: HashSet<String>,
    /// Consumo de cada agente, para repartir el costo.
    usos: HashMap<IdAgente, UsoAgente>,
    espera_turno: Espera,
}

const HERRAMIENTAS_AGENTE: [&str; 2] = ["Agent", "Task"];

/// Llamadas que cada agente conserva en memoria. La UI muestra 3, 5 u 8; de
/// las más viejas solo quedan los totales del agente. Las que siguen en curso
/// o esperan permiso no se sueltan aunque se pase el límite.
pub const LIMITE_LLAMADAS: usize = 8;

impl Actividad {
    pub fn new() -> Self {
        let mut a = Actividad::default();
        let mut principal = Agente::nuevo(PRINCIPAL.into(), None, 0);
        principal.estado = EstadoAgente::EnReposo;
        a.agentes.push(principal);
        a
    }

    pub fn agente(&self, id: &str) -> Option<&Agente> {
        self.agentes.iter().find(|a| a.id == id)
    }

    pub fn hijos<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Agente> + 'a {
        self.agentes
            .iter()
            .filter(move |a| a.padre.as_deref() == Some(id))
    }

    /// `None` si la llamada ya salió de memoria por el límite.
    pub fn tarjeta(&self, id: &str) -> Option<&Tarjeta> {
        self.tarjetas.get(id)
    }

    /// Llamadas en memoria de un agente, de la más vieja a la más nueva.
    pub fn llamadas<'a>(
        &'a self,
        agente: &str,
    ) -> impl DoubleEndedIterator<Item = &'a Tarjeta> + 'a {
        self.orden
            .get(agente)
            .into_iter()
            .flatten()
            .filter_map(|id| self.tarjetas.get(id))
    }

    pub fn ultima_llamada(&self, agente: &str) -> Option<&Tarjeta> {
        self.llamadas(agente).next_back()
    }

    /// Todas las llamadas en memoria, sin orden definido.
    pub fn tarjetas(&self) -> impl Iterator<Item = &Tarjeta> {
        self.tarjetas.values()
    }

    pub fn solicitud(&self, request_id: &str) -> Option<&PermisoSolicitado> {
        self.solicitudes.get(request_id)
    }

    /// Instante de la última llamada terminada de un agente.
    pub(crate) fn fin_de(&self, agente: &str) -> Option<u64> {
        self.llamadas(agente).filter_map(|t| t.fin_ms).max()
    }

    /// `task_id` con el que el CLI conoce a un agente: hace falta para
    /// detenerlo. `None` para el principal y para agentes ya terminados.
    pub fn tarea_de(&self, agente: &str) -> Option<&str> {
        self.agente(agente)
            .filter(|a| a.estado == EstadoAgente::Trabajando)?;
        self.tareas
            .iter()
            .find(|(_, a)| *a == agente)
            .map(|(t, _)| t.as_str())
    }

    /// Totales por herramienta de toda la sesión.
    pub fn totales_herramientas(&self) -> TotalesHerramientas {
        let mut t = TotalesHerramientas::new();
        for (nombre, x) in self.agentes.iter().flat_map(|a| &a.por_herramienta) {
            let s = t.entry(nombre.clone()).or_default();
            s.llamadas += x.llamadas;
            s.errores += x.errores;
            s.duracion_ms += x.duracion_ms;
        }
        t
    }

    /// Modo de permisos anunciado por el CLI. Uno desconocido se ignora.
    pub fn fijar_modo(&mut self, modo: &str) -> Vec<Cambio> {
        let modo = serde_json::from_value::<ModoPermisos>(Value::String(modo.to_owned())).ok();
        if modo.is_none() || modo == self.salud.modo_permisos {
            return Vec::new();
        }
        self.salud.modo_permisos = modo;
        vec![Cambio::Modo]
    }

    /// Respuesta de `get_context_usage`: al retomar, el transcript no trae la
    /// ventana de contexto.
    pub fn fijar_contexto(&mut self, uso: &Value) -> Vec<Cambio> {
        let n = |k: &str| uso.get(k).and_then(Value::as_u64).filter(|n| *n > 0);
        let ventana = n("rawMaxTokens").or(n("maxTokens"));
        self.salud.ventana_contexto = ventana.or(self.salud.ventana_contexto);
        self.salud.contexto_usado = n("totalTokens").unwrap_or(self.salud.contexto_usado);
        let (contexto, ventana) = (self.salud.contexto_usado, self.salud.ventana_contexto);
        if let Some(p) = self.agente_mut(PRINCIPAL) {
            p.contexto_usado = contexto;
            p.ventana_contexto = ventana;
        }
        vec![Cambio::Salud, Cambio::Agente(PRINCIPAL.into())]
    }

    /// Agentes que trabajaron desde el último cierre de turno, con el
    /// `task_id` que da nombre a su transcript.
    pub fn agentes_por_medir(&self) -> Vec<(IdAgente, String)> {
        self.tareas
            .iter()
            .filter(|(_, a)| self.usos.get(*a).is_none_or(|u| !u.exacto))
            .map(|(t, a)| (a.clone(), t.clone()))
            .collect()
    }

    /// Consumo leído del transcript del subagente: por stdout sus tokens de
    /// salida llegan incompletos.
    pub fn fijar_uso(&mut self, agente: &str, uso: UsoAgente) {
        self.usos.insert(agente.to_owned(), uso);
    }

    /// Costo de la sesión por modelo, acumulado.
    pub fn fijar_costo(
        &mut self,
        total_usd: f64,
        por_modelo: &HashMap<String, UsoModelo>,
    ) -> Vec<Cambio> {
        self.salud.costo_usd = total_usd;
        let mut c = vec![Cambio::Salud];
        let costos = repartir_costo(total_usd, por_modelo, &self.usos);
        for a in &mut self.agentes {
            let costo = costos.get(&a.id).copied();
            if costo.is_some() && a.costo_estimado_usd != costo {
                a.costo_estimado_usd = costo;
                c.push(Cambio::Agente(a.id.clone()));
            }
            if let Some(v) = a
                .modelo
                .as_ref()
                .and_then(|m| por_modelo.get(m))
                .and_then(|u| u.context_window)
            {
                a.ventana_contexto = Some(v);
            }
        }
        let ventana = self
            .agente(PRINCIPAL)
            .and_then(|p| p.ventana_contexto)
            .or_else(|| por_modelo.values().filter_map(|u| u.context_window).max());
        self.salud.ventana_contexto = ventana.or(self.salud.ventana_contexto);
        c
    }

    fn en_segundo_plano(&self, agente: &str) -> bool {
        let mut actual = self.agente(agente);
        while let Some(a) = actual {
            if a.segundo_plano {
                return true;
            }
            actual = a.padre.as_deref().and_then(|p| self.agente(p));
        }
        false
    }

    /// Pone en marcha o para los contadores de espera según los permisos
    /// pendientes. Un subagente en segundo plano no detiene el turno.
    fn medir_esperas(&mut self, ms: u64) {
        let esperando: HashSet<IdAgente> = self.permisos.iter().map(|p| p.agente.clone()).collect();
        let turno = esperando.iter().any(|a| !self.en_segundo_plano(a));
        self.espera_turno.poner(turno, ms);
        for a in &mut self.agentes {
            a.espera.poner(esperando.contains(&a.id), ms);
        }
        for t in self.tarjetas.values_mut() {
            t.espera.poner(t.permiso.is_some(), ms);
        }
    }

    fn agente_mut(&mut self, id: &str) -> Option<&mut Agente> {
        self.agentes.iter_mut().find(|a| a.id == id)
    }

    fn tarjeta_mut(&mut self, id: &str) -> Option<&mut Tarjeta> {
        self.tarjetas.get_mut(id)
    }

    /// Suelta las llamadas terminadas más viejas mientras el agente pase del
    /// límite.
    fn recortar(&mut self, agente: &str, c: &mut Vec<Cambio>) {
        let Some(cola) = self.orden.get_mut(agente) else {
            return;
        };
        while cola.len() > LIMITE_LLAMADAS {
            let soltable = cola
                .iter()
                .position(|id| self.tarjetas.get(id).is_none_or(|t| t.estado.terminada()));
            let Some(pos) = soltable else { break };
            if let Some(id) = cola.remove(pos) {
                self.tarjetas.remove(&id);
                c.push(Cambio::Tarjeta(id));
            }
        }
    }

    fn recortar_todos(&mut self, c: &mut Vec<Cambio>) {
        let agentes: Vec<_> = self.orden.keys().cloned().collect();
        for a in agentes {
            self.recortar(&a, c);
        }
    }

    fn empujar(&mut self, e: Entrada, cambios: &mut Vec<Cambio>) {
        self.linea.push(e);
        cambios.push(Cambio::Entrada(self.linea.len() - 1));
    }

    fn poner_ocupado(&mut self, ocupado: bool, cambios: &mut Vec<Cambio>) {
        if self.ocupado != ocupado {
            self.ocupado = ocupado;
            cambios.push(Cambio::Ocupado);
        }
        let estado = if ocupado {
            EstadoAgente::Trabajando
        } else {
            EstadoAgente::EnReposo
        };
        if let Some(p) = self.agente_mut(PRINCIPAL)
            && p.estado != estado
        {
            p.estado = estado;
            cambios.push(Cambio::Agente(PRINCIPAL.into()));
        }
    }

    /// El usuario envió un mensaje (el CLI no lo devuelve por stdout).
    pub fn registrar_envio(&mut self, texto: &str, ms: u64) -> Vec<Cambio> {
        self.registrar_envio_con(texto, Vec::new(), ms)
    }

    pub fn registrar_envio_con(
        &mut self,
        texto: &str,
        adjuntos: Vec<String>,
        ms: u64,
    ) -> Vec<Cambio> {
        let mut c = Vec::new();
        self.empujar(
            Entrada::Usuario {
                texto: texto.to_owned(),
                adjuntos,
                ms,
            },
            &mut c,
        );
        self.poner_ocupado(true, &mut c);
        c
    }

    /// Respondimos a un permiso.
    pub fn registrar_decision(
        &mut self,
        request_id: &str,
        decision: &DecisionPermiso,
        ms: u64,
    ) -> Vec<Cambio> {
        let mut c = Vec::new();
        let Some(solicitud) = self.solicitudes.remove(request_id) else {
            return c;
        };
        self.permisos.retain(|p| p.request_id != request_id);
        c.push(Cambio::Permisos);
        let id = solicitud.tool_use_id;
        let denegado = matches!(decision, DecisionPermiso::Denegar { .. });
        if denegado {
            self.denegadas.insert(id.clone());
        }
        if let Some(t) = self.tarjeta_mut(&id) {
            t.permiso = None;
            t.espera.poner(false, ms);
            if denegado {
                t.estado = EstadoTarjeta::Denegada;
                t.fin_ms = Some(ms);
            } else {
                t.estado = EstadoTarjeta::Ejecutando;
            }
            let agente = t.agente.clone();
            c.push(Cambio::Tarjeta(id));
            self.recortar(&agente, &mut c);
        }
        self.medir_esperas(ms);
        c
    }

    pub fn aplicar(&mut self, mensaje: &Mensaje, ms: u64) -> Vec<Cambio> {
        let mut c = Vec::new();
        match mensaje {
            Mensaje::Sistema(s) => self.sistema(s, ms, &mut c),
            Mensaje::Stream(e) => self.stream(e, ms, &mut c),
            Mensaje::Asistente(m) => {
                let agente = id_agente(m.parent_tool_use_id.as_deref());
                // `<synthetic>`: avisos que escribe el CLI, no un modelo.
                let modelo = m.message.model.as_ref().filter(|m| !m.starts_with('<'));
                if let Some(modelo) = modelo
                    && let Some(a) = self.agente_mut(&agente)
                    && a.modelo.as_ref() != Some(modelo)
                {
                    a.modelo = Some(modelo.clone());
                    c.push(Cambio::Agente(agente.clone()));
                }
                if let (Some(u), Some(modelo)) = (&m.message.usage, modelo) {
                    let contexto = u.entrada_total() + u.output_tokens;
                    if let Some(a) = self.agente_mut(&agente) {
                        a.contexto_usado = contexto;
                    }
                    self.usos.entry(agente.clone()).or_default().anotar(
                        m.message.id.as_deref(),
                        modelo,
                        u,
                    );
                    if agente == PRINCIPAL {
                        self.salud.contexto_usado = contexto;
                        self.salud.modelo = Some(modelo.clone());
                        c.push(Cambio::Salud);
                    } else {
                        c.push(Cambio::Agente(agente.clone()));
                    }
                }
                for b in &m.message.content {
                    self.bloque_asistente(&agente, b, ms, &mut c);
                }
            }
            Mensaje::Usuario(m) => {
                let agente = id_agente(m.parent_tool_use_id.as_deref());
                let bloques = m.message.content.bloques();
                let un_resultado = bloques
                    .iter()
                    .filter(|b| matches!(b, Bloque::ResultadoHerramienta { .. }))
                    .count()
                    == 1;
                for b in bloques {
                    match b {
                        Bloque::ResultadoHerramienta {
                            tool_use_id,
                            contenido,
                            es_error,
                        } => {
                            let detalle = un_resultado.then(|| m.tool_use_result.clone()).flatten();
                            let meta = m.meta_resultado(tool_use_id);
                            self.resultado_herramienta(
                                tool_use_id,
                                contenido,
                                *es_error,
                                detalle,
                                meta.as_ref(),
                                ms,
                                &mut c,
                            );
                        }
                        Bloque::Texto { texto } if agente != PRINCIPAL => self.empujar(
                            Entrada::Encargo {
                                agente: agente.clone(),
                                texto: texto.clone(),
                                ms,
                            },
                            &mut c,
                        ),
                        Bloque::Texto { texto } => self.empujar(
                            Entrada::Usuario {
                                texto: texto.clone(),
                                adjuntos: Vec::new(),
                                ms,
                            },
                            &mut c,
                        ),
                        _ => {}
                    }
                }
                if let claude_protocol::mensajes::Contenido::Texto(texto) = &m.message.content {
                    let e = if agente == PRINCIPAL {
                        Entrada::Usuario {
                            texto: texto.clone(),
                            adjuntos: Vec::new(),
                            ms,
                        }
                    } else {
                        Entrada::Encargo {
                            agente,
                            texto: texto.clone(),
                            ms,
                        }
                    };
                    self.empujar(e, &mut c);
                }
            }
            Mensaje::PeticionControl(p) => {
                if let PeticionDelCli::UsarHerramienta(s) = &p.peticion {
                    self.permiso_pedido(&p.request_id, s, ms, &mut c);
                }
            }
            Mensaje::CancelarControl { request_id } => {
                if let Some(s) = self.solicitudes.remove(request_id) {
                    self.permisos.retain(|p| &p.request_id != request_id);
                    c.push(Cambio::Permisos);
                    if let Some(t) = self.tarjeta_mut(&s.tool_use_id) {
                        t.permiso = None;
                        c.push(Cambio::Tarjeta(s.tool_use_id));
                    }
                    self.medir_esperas(ms);
                }
            }
            Mensaje::Resultado(r) => {
                self.salud.turnos += 1;
                let costo_previo = self.salud.costo_usd;
                if let Some(costo) = r.total_cost_usd {
                    c.extend(self.fijar_costo(costo, &r.model_usage));
                } else {
                    c.push(Cambio::Salud);
                }
                if !r.es_exito() {
                    self.cortar_en_curso(false, ms, &mut c);
                }
                let espera_ms = std::mem::take(&mut self.espera_turno).total_ms(ms);
                // Puede quedar un permiso pendiente de un turno a otro.
                self.medir_esperas(ms);
                if !self.en_curso.is_empty() {
                    for agente in self.en_curso.keys() {
                        c.push(Cambio::TextoEnCurso(agente.clone()));
                    }
                    self.en_curso.clear();
                }
                self.empujar(
                    Entrada::FinTurno {
                        resumen: ResumenTurno {
                            exito: r.es_exito(),
                            desenlace: if r.es_exito() {
                                Desenlace::Completado
                            } else if r.es_interrupcion() {
                                Desenlace::Interrumpido
                            } else {
                                Desenlace::Error
                            },
                            subtipo: r.subtype.clone(),
                            duracion_ms: r.duration_ms.map(|d| d.saturating_sub(espera_ms)),
                            espera_ms,
                            costo_usd: r.total_cost_usd,
                            costo_turno_usd: r.total_cost_usd.map(|t| (t - costo_previo).max(0.0)),
                        },
                        ms,
                    },
                    &mut c,
                );
                self.poner_ocupado(false, &mut c);
            }
            Mensaje::LimiteUso(_) | Mensaje::RespuestaControl(_) | Mensaje::Otro(_) => {}
        }
        c
    }

    fn sistema(&mut self, s: &Sistema, ms: u64, c: &mut Vec<Cambio>) {
        match s {
            Sistema::Init(i) => {
                self.session_id = Some(i.session_id.clone());
                self.salud.modelo_sesion = i.model.clone().or(self.salud.modelo_sesion.take());
                if self.salud.modelo.is_none() {
                    self.salud.modelo = i.model.clone();
                }
                if let Some(m) = &i.permission_mode {
                    c.extend(self.fijar_modo(m));
                }
                self.salud.version_cli = i.claude_code_version.clone();
                c.extend([Cambio::Sesion, Cambio::Salud]);
            }
            Sistema::Estado(e) => {
                if let Some(m) = &e.permission_mode {
                    c.extend(self.fijar_modo(m));
                }
                let compactando = e.status.as_deref() == Some("compacting");
                if self.salud.compactando != compactando {
                    self.salud.compactando = compactando;
                    c.push(Cambio::Salud);
                }
                if e.status.is_some() {
                    self.poner_ocupado(true, c);
                }
            }
            Sistema::TareaIniciada(t) => {
                // Un Bash largo también es una «tarea», pero no un agente.
                if t.task_type.as_deref().is_some_and(|x| x != "local_agent") {
                    return;
                }
                // Al despertarlo con un mensaje, el CLI reanuda la misma tarea
                // desde otra llamada.
                let Some(id) = self
                    .tareas
                    .get(&t.task_id)
                    .cloned()
                    .or_else(|| t.tool_use_id.clone())
                else {
                    return;
                };
                self.tareas.insert(t.task_id.clone(), id.clone());
                if self.agente(&id).is_none() {
                    // Sin tool_use previo (p. ej. sesión retomada): cuelga del principal.
                    self.agentes
                        .push(Agente::nuevo(id.clone(), Some(PRINCIPAL.into()), ms));
                }
                if let Some(a) = self.agente_mut(&id) {
                    a.tipo = a.tipo.take().or(t.subagent_type.clone());
                    a.descripcion = a.descripcion.take().or(t.description.clone());
                    a.estado = EstadoAgente::Trabajando;
                    a.fin_ms = None;
                    a.segundo_plano = t.is_backgrounded == Some(true);
                }
                if let Some(u) = self.usos.get_mut(&id) {
                    u.exacto = false;
                }
                c.push(Cambio::Agente(id));
            }
            Sistema::TareaProgreso(t) => {
                let Some(id) = self.id_tarea(&t.task_id, t.tool_use_id.as_deref()) else {
                    return;
                };
                if let Some(a) = self.agente_mut(&id) {
                    if let Some(u) = &t.usage {
                        a.tokens = u.total_tokens;
                        a.usos_herramientas = u.tool_uses;
                    }
                    if t.last_tool_name.is_some() {
                        a.ultima_herramienta = t.last_tool_name.clone();
                    }
                    c.push(Cambio::Agente(id));
                }
            }
            Sistema::TareaActualizada(t) => {
                let Some(id) = self.id_tarea(&t.task_id, None) else {
                    return;
                };
                if let Some(b) = t.patch.get("is_backgrounded").and_then(Value::as_bool)
                    && let Some(a) = self.agente_mut(&id)
                {
                    a.segundo_plano = b;
                    c.push(Cambio::Agente(id.clone()));
                }
                if let Some(estado) = t.patch.get("status").and_then(Value::as_str) {
                    self.terminar_agente(&id, estado, ms, c);
                }
            }
            Sistema::TareaNotificacion(t) => {
                let Some(id) = self.id_tarea(&t.task_id, t.tool_use_id.as_deref()) else {
                    return;
                };
                if let Some(a) = self.agente_mut(&id) {
                    if let Some(u) = &t.usage {
                        a.tokens = u.total_tokens;
                        a.usos_herramientas = u.tool_uses;
                    }
                    a.resumen = t.summary.clone().or(a.resumen.take());
                }
                let estado = t.status.as_deref().unwrap_or("completed");
                self.terminar_agente(&id, estado, ms, c);
                c.push(Cambio::Agente(id));
            }
            Sistema::LimiteCompactacion(_) => {
                self.salud.compactando = false;
                c.push(Cambio::Salud);
                self.empujar(Entrada::Compactacion { ms }, c);
            }
            Sistema::ReintentoApi(_) | Sistema::Otro { .. } => {}
        }
    }

    fn id_tarea(&self, task_id: &str, tool_use_id: Option<&str>) -> Option<IdAgente> {
        self.tareas
            .get(task_id)
            .cloned()
            .or_else(|| tool_use_id.map(str::to_owned))
            .filter(|id| self.agente(id).is_some())
    }

    fn terminar_agente(&mut self, id: &str, estado: &str, ms: u64, c: &mut Vec<Cambio>) {
        let nuevo = match estado {
            "completed" => EstadoAgente::Completado,
            "failed" | "error" => EstadoAgente::Fallido,
            "killed" | "stopped" | "cancelled" => EstadoAgente::Interrumpido,
            _ => return,
        };
        if let Some(a) = self.agente_mut(id)
            && a.estado == EstadoAgente::Trabajando
        {
            a.estado = nuevo;
            a.fin_ms = Some(ms);
            c.push(Cambio::Agente(id.to_owned()));
        }
    }

    fn stream(&mut self, e: &EventoStream, ms: u64, c: &mut Vec<Cambio>) {
        let agente = id_agente(e.parent_tool_use_id.as_deref());
        if let Some(t) = e.delta_texto() {
            self.en_curso.entry(agente.clone()).or_default().push_str(t);
            c.push(Cambio::TextoEnCurso(agente));
            return;
        }
        // La tarjeta aparece en cuanto el modelo empieza a escribir la llamada.
        if e.tipo() == "content_block_start"
            && let Some(b) = e.event.get("content_block")
            && b.get("type").and_then(Value::as_str) == Some("tool_use")
            && let (Some(id), Some(nombre)) = (
                b.get("id").and_then(Value::as_str),
                b.get("name").and_then(Value::as_str),
            )
        {
            self.crear_tarjeta(
                id,
                nombre,
                &agente,
                Value::Null,
                EstadoTarjeta::Preparando,
                ms,
                c,
            );
        }
    }

    fn bloque_asistente(&mut self, agente: &IdAgente, b: &Bloque, ms: u64, c: &mut Vec<Cambio>) {
        match b {
            Bloque::Texto { texto } => {
                if self.en_curso.remove(agente).is_some() {
                    c.push(Cambio::TextoEnCurso(agente.clone()));
                }
                self.empujar(
                    Entrada::Texto {
                        agente: agente.clone(),
                        texto: texto.clone(),
                        ms,
                    },
                    c,
                );
            }
            Bloque::Pensamiento { texto } if !texto.is_empty() => self.empujar(
                Entrada::Pensamiento {
                    agente: agente.clone(),
                    texto: texto.clone(),
                    ms,
                },
                c,
            ),
            Bloque::UsoHerramienta {
                id,
                nombre,
                entrada,
            } => {
                self.crear_tarjeta(
                    id,
                    nombre,
                    agente,
                    entrada.clone(),
                    EstadoTarjeta::Ejecutando,
                    ms,
                    c,
                );
                if nombre == "TodoWrite" {
                    self.plan = plan_desde(entrada);
                    c.push(Cambio::Plan);
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn crear_tarjeta(
        &mut self,
        id: &str,
        nombre: &str,
        agente: &IdAgente,
        entrada: Value,
        estado: EstadoTarjeta,
        ms: u64,
        c: &mut Vec<Cambio>,
    ) {
        if let Some(t) = self.tarjeta_mut(id) {
            if !entrada.is_null() {
                t.entrada = entrada;
            }
            // El permiso puede haber llegado antes que el mensaje completo.
            if t.estado == EstadoTarjeta::Preparando {
                t.estado = estado;
            }
            c.push(Cambio::Tarjeta(id.to_owned()));
        } else {
            let lanza_agente = HERRAMIENTAS_AGENTE.contains(&nombre);
            self.tarjetas.insert(
                id.to_owned(),
                Tarjeta {
                    id: id.to_owned(),
                    agente: agente.clone(),
                    herramienta: nombre.to_owned(),
                    nombre_visible: None,
                    mcp: mcp_de(nombre),
                    entrada,
                    resultado: None,
                    detalle: None,
                    estado,
                    permiso: None,
                    lanza_agente,
                    espera: Espera::default(),
                    inicio_ms: ms,
                    fin_ms: None,
                },
            );
            self.orden
                .entry(agente.clone())
                .or_default()
                .push_back(id.to_owned());
            if let Some(a) = self.agente_mut(agente) {
                a.llamadas_totales += 1;
                a.por_herramienta
                    .entry(nombre.to_owned())
                    .or_default()
                    .llamadas += 1;
            }
            c.push(Cambio::Tarjeta(id.to_owned()));
            c.push(Cambio::Agente(agente.clone()));
            self.recortar(agente, c);
            self.empujar(Entrada::Tarjeta { id: id.to_owned() }, c);
            if lanza_agente && self.agente(id).is_none() {
                self.agentes
                    .push(Agente::nuevo(id.to_owned(), Some(agente.clone()), ms));
                c.push(Cambio::Agente(id.to_owned()));
            }
        }
        if let Some(t) = self.tarjeta(id)
            && t.lanza_agente
        {
            let entrada = t.entrada.clone();
            if let Some(a) = self.agente_mut(id) {
                let texto = |k: &str| entrada.get(k).and_then(Value::as_str).map(str::to_owned);
                a.tipo = a.tipo.take().or_else(|| texto("subagent_type"));
                a.descripcion = a.descripcion.take().or_else(|| texto("description"));
                a.modelo = a.modelo.take().or_else(|| texto("model"));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resultado_herramienta(
        &mut self,
        id: &str,
        contenido: &Value,
        es_error: bool,
        detalle: Option<Value>,
        meta: Option<&MetaResultado>,
        ms: u64,
        c: &mut Vec<Cambio>,
    ) {
        let denegada = self.denegadas.remove(id);
        let Some(t) = self.tarjeta_mut(id) else {
            return;
        };
        t.estado = if denegada {
            EstadoTarjeta::Denegada
        } else if es_error {
            no_ejecutada(contenido, meta).unwrap_or(EstadoTarjeta::Fallida)
        } else {
            EstadoTarjeta::Completada
        };
        t.resultado = Some(contenido.clone());
        t.fin_ms = Some(ms);
        let lanza_agente = t.lanza_agente;
        let agente = t.agente.clone();
        let (nombre, duracion, estado) = (t.herramienta.clone(), t.duracion_ms(ms), t.estado);
        c.push(Cambio::Tarjeta(id.to_owned()));
        if let Some(a) = self.agente_mut(&agente) {
            let total = a.por_herramienta.entry(nombre).or_default();
            total.duracion_ms += duracion;
            total.errores += u64::from(estado == EstadoTarjeta::Fallida);
            c.push(Cambio::Agente(agente.clone()));
        }
        if lanza_agente {
            self.resultado_agente(id, estado, detalle.as_ref(), ms, c);
        }
        if let Some(t) = self.tarjeta_mut(id) {
            t.detalle = detalle;
        }
        self.recortar(&agente, c);
    }

    fn resultado_agente(
        &mut self,
        id: &str,
        estado: EstadoTarjeta,
        detalle: Option<&Value>,
        ms: u64,
        c: &mut Vec<Cambio>,
    ) {
        let dato = |k: &str| detalle.and_then(|d| d.get(k));
        if let Some(a) = self.agente_mut(id) {
            if let Some(m) = dato("resolvedModel").and_then(Value::as_str) {
                a.modelo = Some(m.to_owned());
            }
            if let Some(n) = dato("totalTokens").and_then(Value::as_u64) {
                a.tokens = n;
                a.contexto_usado = n;
            }
            if let Some(n) = dato("totalToolUseCount").and_then(Value::as_u64) {
                a.usos_herramientas = n;
            }
        }
        if let Some(t) = dato("agentId").and_then(Value::as_str) {
            self.tareas.insert(t.to_owned(), id.to_owned());
        }
        // La llamada vuelve enseguida, pero el subagente sigue trabajando; su
        // final llega como `task_notification`.
        if dato("status").and_then(Value::as_str) == Some("async_launched") {
            if let Some(a) = self.agente_mut(id) {
                a.segundo_plano = true;
                c.push(Cambio::Agente(id.to_owned()));
            }
            return;
        }
        let fin = match estado {
            EstadoTarjeta::Completada => "completed",
            EstadoTarjeta::Fallida => "failed",
            _ => "stopped",
        };
        self.terminar_agente(id, fin, ms, c);
    }

    fn permiso_pedido(
        &mut self,
        request_id: &str,
        s: &PermisoSolicitado,
        ms: u64,
        c: &mut Vec<Cambio>,
    ) {
        let agente = self
            .tarjeta(&s.tool_use_id)
            .map(|t| t.agente.clone())
            .or_else(|| {
                s.agent_id
                    .as_ref()
                    .and_then(|t| self.tareas.get(t).cloned())
            })
            .unwrap_or_else(|| PRINCIPAL.into());
        if self.tarjeta(&s.tool_use_id).is_none() {
            self.crear_tarjeta(
                &s.tool_use_id,
                &s.tool_name,
                &agente,
                s.input.clone(),
                EstadoTarjeta::Preparando,
                ms,
                c,
            );
        }
        if let Some(t) = self.tarjeta_mut(&s.tool_use_id) {
            t.estado = EstadoTarjeta::EsperandoPermiso;
            t.permiso = Some(request_id.to_owned());
            t.nombre_visible = s.display_name.clone();
            c.push(Cambio::Tarjeta(s.tool_use_id.clone()));
        }
        self.permisos.push(Permiso {
            request_id: request_id.to_owned(),
            tool_use_id: s.tool_use_id.clone(),
            agente,
            herramienta: s.tool_name.clone(),
            nombre_visible: s.display_name.clone(),
            mcp: mcp_de(&s.tool_name),
            entrada: s.input.clone(),
            titulo: s.title.clone(),
            descripcion: s.description.clone(),
            motivo: s.decision_reason.clone(),
            puede_permitir_siempre: s.puede_permitir_siempre(),
            preseleccionar_denegar: s.default_to_no,
        });
        self.solicitudes.insert(request_id.to_owned(), s.clone());
        self.medir_esperas(ms);
        c.push(Cambio::Permisos);
    }

    /// Marca como interrumpido lo que sigue abierto (tarjetas, subagentes,
    /// permisos): al retomar una sesión o si el proceso de `claude` muere.
    pub fn cerrar_abiertas(&mut self, ms: u64) -> Vec<Cambio> {
        let mut c = Vec::new();
        self.cortar_en_curso(true, ms, &mut c);
        self.en_curso.clear();
        self.poner_ocupado(false, &mut c);
        c
    }

    /// Un turno que no terminó bien deja interrumpido lo que seguía abierto,
    /// salvo los subagentes en segundo plano, que solo se cortan con `todo`.
    fn cortar_en_curso(&mut self, todo: bool, ms: u64, c: &mut Vec<Cambio>) {
        let cortados: HashSet<IdAgente> = self
            .agentes
            .iter()
            .filter(|a| todo || !self.en_segundo_plano(&a.id))
            .map(|a| a.id.clone())
            .collect();
        for t in self
            .tarjetas
            .values_mut()
            .filter(|t| !t.estado.terminada() && (todo || cortados.contains(&t.agente)))
        {
            t.estado = EstadoTarjeta::Interrumpida;
            t.permiso = None;
            t.fin_ms = Some(ms);
            c.push(Cambio::Tarjeta(t.id.clone()));
        }
        for a in self.agentes.iter_mut().filter(|a| {
            a.id != PRINCIPAL && a.estado == EstadoAgente::Trabajando && cortados.contains(&a.id)
        }) {
            a.estado = EstadoAgente::Interrumpido;
            a.fin_ms = Some(ms);
            c.push(Cambio::Agente(a.id.clone()));
        }
        let antes = self.permisos.len();
        self.permisos
            .retain(|p| !todo && !cortados.contains(&p.agente));
        if self.permisos.len() != antes {
            let vivas: HashSet<_> = self.permisos.iter().map(|p| p.request_id.clone()).collect();
            self.solicitudes.retain(|id, _| vivas.contains(id));
            c.push(Cambio::Permisos);
        }
        self.medir_esperas(ms);
        self.recortar_todos(c);
    }
}

/// Una llamada rechazada o cortada llega como error, pero no es un fallo de la
/// herramienta. En el transcript no hay `meta`: solo queda el texto.
fn no_ejecutada(contenido: &Value, meta: Option<&MetaResultado>) -> Option<EstadoTarjeta> {
    if let Some(m) = meta {
        if m.call_ended.is_some() || m.stop_kind.is_some() {
            return Some(EstadoTarjeta::Interrumpida);
        }
        match m.non_execution_kind.as_deref() {
            Some("interrupted") => return Some(EstadoTarjeta::Interrumpida),
            Some("user-rejected") => return Some(EstadoTarjeta::Denegada),
            _ => {}
        }
    }
    let texto = match contenido {
        Value::String(s) => s.as_str(),
        Value::Array(b) => b.first()?.get("text")?.as_str()?,
        _ => return None,
    };
    if texto.starts_with("[Request interrupted by user") {
        Some(EstadoTarjeta::Interrumpida)
    } else if texto.starts_with("The user doesn't want to proceed with this tool use") {
        Some(if texto.contains("this call was stopped while running") {
            EstadoTarjeta::Interrumpida
        } else {
            EstadoTarjeta::Denegada
        })
    } else {
        None
    }
}

fn id_agente(parent_tool_use_id: Option<&str>) -> IdAgente {
    parent_tool_use_id.unwrap_or(PRINCIPAL).to_owned()
}

fn mcp_de(nombre: &str) -> Option<Mcp> {
    herramienta_mcp(nombre).map(|(s, h)| Mcp {
        servidor: s.to_owned(),
        herramienta: h.to_owned(),
    })
}

fn plan_desde(entrada: &Value) -> Vec<TareaPlan> {
    entrada
        .get("todos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| {
            let texto = |k: &str| t.get(k).and_then(Value::as_str).map(str::to_owned);
            TareaPlan {
                contenido: texto("content").unwrap_or_default(),
                estado: texto("status").unwrap_or_else(|| "pending".into()),
                forma_activa: texto("activeForm"),
            }
        })
        .collect()
}
