//! Traduce `Actividad` a lo que se lee en pantalla: estados, frases, resúmenes
//! de llamadas y diffs. No depende de GPUI.

use std::collections::HashMap;
use std::path::Path;

use deck_core::diff::LineaDiff;
use deck_core::{
    Actividad, Agente, Desenlace, Entrada, EstadoAgente, EstadoTarjeta, PRINCIPAL, Permiso, Tarjeta,
};
use serde_json::Value;

use crate::tema::Estado;

// ---------------------------------------------------------------- formato

/// Lo que ya terminó: `8,2 s`, `4:36`.
pub fn duracion(ms: u64) -> String {
    if ms < 60_000 {
        format!("{} s", decimal(ms as f64 / 1000.))
    } else {
        reloj(ms)
    }
}

/// Lo que sigue corriendo: `0:14`.
pub fn reloj(ms: u64) -> String {
    let s = ms / 1000;
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    }
}

fn decimal(v: f64) -> String {
    format!("{v:.1}").replace('.', ",")
}

pub fn costo(usd: f64) -> String {
    format!("${usd:.2}").replace('.', ",")
}

/// Costo de la sesión. Al retomar, el CLI no lo informa hasta el primer turno.
pub fn costo_sesion(a: &Actividad) -> String {
    if a.salud.turnos == 0 && !a.linea.is_empty() {
        "—".into()
    } else {
        costo(a.salud.costo_usd)
    }
}

pub fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..100_000 => format!("{}k", decimal(n as f64 / 1e3)),
        100_000..1_000_000 => format!("{}k", n / 1000),
        _ => format!("{}M", decimal(n as f64 / 1e6)),
    }
}

/// `claude-opus-5-6` → `Opus 5.6`; `haiku` → `Haiku`.
pub fn nombre_modelo(id: &str) -> String {
    let id = id.split('[').next().unwrap_or(id);
    let mut familia = String::new();
    let mut version: Vec<&str> = Vec::new();
    for p in id.trim_start_matches("claude-").split('-') {
        if p.chars().all(|c| c.is_ascii_digit()) {
            if p.len() <= 2 {
                version.push(p);
            }
        } else if familia.is_empty() {
            let mut c = p.chars();
            familia = c
                .next()
                .map(|x| x.to_uppercase().chain(c).collect())
                .unwrap_or_default();
        }
    }
    if familia.is_empty() {
        return id.to_owned();
    }
    if version.is_empty() {
        familia
    } else {
        format!("{familia} {}", version.join("."))
    }
}

pub fn plural(n: usize, uno: &str, varios: &str) -> String {
    format!("{n} {}", if n == 1 { uno } else { varios })
}

/// Quita lo que una fuente monoespaciada no sabe pintar: escapes ANSI,
/// tabuladores y retornos de carro.
pub fn limpiar(s: &str) -> String {
    let mut r = String::with_capacity(s.len());
    let mut c = s.chars().peekable();
    while let Some(x) = c.next() {
        match x {
            '\u{1b}' => {
                if c.next_if_eq(&'[').is_some() {
                    for y in c.by_ref() {
                        if ('@'..='~').contains(&y) {
                            break;
                        }
                    }
                }
            }
            '\t' => r.push_str("    "),
            '\r' => {}
            x => r.push(x),
        }
    }
    r
}

/// Tope de lo que se pinta en un bloque de texto; más allá, medir el texto
/// bloquearía la ventana.
const TEXTO_MAX: usize = 20_000;

fn recortar(s: String) -> String {
    match s.char_indices().nth(TEXTO_MAX) {
        Some((i, _)) => format!(
            "{}\n… recortado, eran {} caracteres",
            &s[..i],
            s.chars().count()
        ),
        None => s,
    }
}

fn primera_linea(s: &str) -> &str {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

pub fn acortar(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", s[..i].trim_end()),
        None => s.to_owned(),
    }
}

// ---------------------------------------------------------------- llamadas

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tipo {
    Mcp,
    Api,
    Bash,
    Archivo,
    Agente,
    Otra,
}

impl Tipo {
    pub fn de(t: &Tarjeta) -> Tipo {
        if t.mcp.is_some() {
            Tipo::Mcp
        } else if t.lanza_agente {
            Tipo::Agente
        } else {
            Tipo::de_nombre(&t.herramienta)
        }
    }

    pub fn de_nombre(n: &str) -> Tipo {
        match n {
            "WebFetch" | "WebSearch" => Tipo::Api,
            "Bash" | "BashOutput" | "KillShell" | "PowerShell" => Tipo::Bash,
            "Read" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "Glob" | "Grep" | "LS" => {
                Tipo::Archivo
            }
            _ => Tipo::Otra,
        }
    }

    pub fn nombre(self) -> &'static str {
        match self {
            Tipo::Mcp => "MCP",
            Tipo::Api => "API",
            Tipo::Bash => "Bash",
            Tipo::Archivo => "Archivo",
            Tipo::Agente => "Agente",
            Tipo::Otra => "Interna",
        }
    }

    pub fn icono(self) -> &'static str {
        match self {
            Tipo::Mcp => "herramientas/mcp.svg",
            Tipo::Api => "herramientas/api.svg",
            Tipo::Bash => "herramientas/bash.svg",
            Tipo::Archivo => "herramientas/archivo.svg",
            Tipo::Agente => "ui/agente.svg",
            Tipo::Otra => "ui/herramienta.svg",
        }
    }
}

fn campo<'a>(v: &'a Value, claves: &[&str]) -> Option<&'a str> {
    claves.iter().find_map(|k| v.get(k).and_then(Value::as_str))
}

pub fn ruta_de(entrada: &Value) -> Option<&str> {
    campo(entrada, &["file_path", "notebook_path"])
}

/// Ruta relativa al proyecto cuando está dentro de él.
pub fn ruta_corta(ruta: &str, cwd: &Path) -> String {
    let base = deck_store::clave_proyecto(cwd);
    let normal = ruta.replace('/', "\\");
    match normal.get(..base.len()) {
        Some(p) if p.to_lowercase() == base && normal[base.len()..].starts_with('\\') => {
            normal[base.len() + 1..].replace('\\', "/")
        }
        _ => ruta.to_owned(),
    }
}

/// Llega como un permiso, pero es una pregunta al usuario.
pub const PREGUNTA: &str = "AskUserQuestion";

/// Destino (servidor, host, herramienta) y llamada exacta.
pub fn destino_y_llamada(
    tipo: Tipo,
    herramienta: &str,
    mcp: Option<&deck_core::Mcp>,
    entrada: &Value,
    cwd: &Path,
) -> (String, String) {
    if let Some(m) = mcp {
        return (m.servidor.clone(), m.herramienta.clone());
    }
    if herramienta == PREGUNTA {
        let texto = entrada
            .get("questions")
            .and_then(|q| campo(q.get(0)?, &["question"]))
            .unwrap_or("…");
        return ("para ti".into(), limpiar(primera_linea(texto)));
    }
    match tipo {
        Tipo::Bash => (
            "en tu equipo".into(),
            limpiar(primera_linea(
                campo(entrada, &["command"]).unwrap_or(herramienta),
            )),
        ),
        Tipo::Archivo => {
            let ruta = ruta_de(entrada).map(|r| ruta_corta(r, cwd));
            let patron = campo(entrada, &["pattern"]).map(str::to_owned);
            (
                herramienta.into(),
                ruta.or(patron)
                    .or_else(|| campo(entrada, &["path"]).map(|r| ruta_corta(r, cwd)))
                    .unwrap_or_else(|| "…".into()),
            )
        }
        Tipo::Api => {
            if let Some(q) = campo(entrada, &["query"]) {
                return ("búsqueda web".into(), q.into());
            }
            let url = campo(entrada, &["url"]).unwrap_or("…");
            let sin = url.split_once("://").map_or(url, |(_, r)| r);
            let (host, resto) = sin.split_once('/').unwrap_or((sin, ""));
            (host.into(), format!("GET /{resto}"))
        }
        Tipo::Agente => (
            campo(entrada, &["subagent_type"])
                .unwrap_or("subagente")
                .into(),
            campo(entrada, &["description"]).unwrap_or("…").into(),
        ),
        Tipo::Otra | Tipo::Mcp => (
            "de Claude Code".into(),
            match campo(entrada, &["query", "skill", "description"]) {
                Some(x) => format!("{herramienta} {}", primera_linea(x)),
                None => herramienta.into(),
            },
        ),
    }
}

/// Nombre y objeto para una tarjeta, sin repetir uno en el otro.
pub fn nombre_y_objeto(t: &Tarjeta, llamada: &str) -> (String, String) {
    if t.herramienta == PREGUNTA {
        return ("Pregunta".into(), llamada.into());
    }
    let objeto = llamada
        .strip_prefix(t.herramienta.as_str())
        .unwrap_or(llamada)
        .trim_start();
    (t.herramienta.clone(), objeto.into())
}

pub fn resumir(t: &Tarjeta, cwd: &Path) -> (Tipo, String, String) {
    let tipo = Tipo::de(t);
    let (d, l) = destino_y_llamada(tipo, &t.herramienta, t.mcp.as_ref(), &t.entrada, cwd);
    (tipo, d, l)
}

/// Texto plano de un `tool_result`.
pub fn texto_salida(t: &Tarjeta) -> String {
    let s = match &t.resultado {
        None => return String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(b)) => b
            .iter()
            .map(|b| match campo(b, &["text"]) {
                Some(t) => t.to_owned(),
                None => format!("[{}]", campo(b, &["type"]).unwrap_or("contenido")),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(v) => v.to_string(),
    };
    let s = s
        .trim()
        .trim_start_matches("<tool_use_error>")
        .trim_end_matches("</tool_use_error>")
        .to_owned();
    recortar(limpiar(&s))
}

pub fn texto_entrada(t: &Tarjeta) -> String {
    if let Some(c) = campo(&t.entrada, &["command"]) {
        return recortar(limpiar(c));
    }
    let s = argumentos(&t.entrada)
        .into_iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n");
    recortar(limpiar(&s))
}

/// Argumentos en pares para la tarjeta MCP.
pub fn argumentos(entrada: &Value) -> Vec<(String, String)> {
    entrada
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| {
            let v = match v {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            (k.clone(), v)
        })
        .collect()
}

pub fn estado_tarjeta(e: EstadoTarjeta) -> (Estado, &'static str) {
    match e {
        EstadoTarjeta::Preparando => (Estado::Ejecutando, "Preparando"),
        EstadoTarjeta::Ejecutando => (Estado::Ejecutando, "Ejecutando"),
        EstadoTarjeta::EsperandoPermiso => (Estado::EsperaPermiso, "Espera permiso"),
        EstadoTarjeta::Completada => (Estado::Terminado, "Terminado"),
        EstadoTarjeta::Fallida => (Estado::Error, "Error"),
        EstadoTarjeta::Denegada => (Estado::Error, "Denegado"),
        EstadoTarjeta::Interrumpida => (Estado::EnCola, "Interrumpido"),
    }
}

/// Sin mayúsculas ni tildes, para buscar.
pub fn plano(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            c => c,
        })
        .collect()
}

/// Todas las palabras de `q` (ya en `plano`) están en `s`.
pub fn coincide(s: &str, q: &str) -> bool {
    let s = plano(s);
    q.split_whitespace().all(|p| s.contains(p))
}

pub fn porcentaje(f: f64) -> String {
    format!("{:.0} %", f * 100.)
}

/// Lo reciente se cuenta hacia atrás; lo demás lleva su fecha.
pub fn hace(ms: u64, ahora: u64) -> String {
    let min = ahora.saturating_sub(ms) / 60_000;
    match min {
        0 => "ahora".into(),
        1..60 => format!("hace {min} min"),
        60..1440 => format!("hace {} h", min / 60),
        1440..10_080 => format!("hace {}", plural((min / 1440) as usize, "día", "días")),
        _ => {
            let (anio, mes, dia, _, _) = fecha_local(ms);
            let mes = MESES[(mes as usize).clamp(1, 12) - 1];
            if anio == fecha_local(ahora).0 {
                format!("{dia} {mes}")
            } else {
                format!("{dia} {mes} {anio}")
            }
        }
    }
}

const MESES: [&str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
];

/// Hora local de un instante: `13:28`, con la fecha si no es de hoy.
pub fn fecha_completa(ms: u64) -> String {
    let (anio, mes, dia, h, m) = fecha_local(ms);
    let mes = MESES[(mes as usize).clamp(1, 12) - 1];
    format!("{dia} {mes} {anio}, {h}:{m:02}")
}

pub fn hora(ms: u64) -> String {
    let (anio, mes, dia, h, m) = fecha_local(ms);
    let hoy = fecha_local(crate::app::ahora_ms());
    if (anio, mes, dia) == (hoy.0, hoy.1, hoy.2) {
        return format!("{h}:{m:02}");
    }
    let mes = MESES[(mes as usize).clamp(1, 12) - 1];
    format!("{dia} {mes}, {h}:{m:02}")
}

#[cfg(windows)]
fn fecha_local(ms: u64) -> (u16, u16, u16, u16, u16) {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(f: *const u64, s: *mut [u16; 8]) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            zona: *const c_void,
            utc: *const [u16; 8],
            local: *mut [u16; 8],
        ) -> i32;
    }
    // FILETIME cuenta tramos de 100 ns desde 1601.
    let f = ms.saturating_add(11_644_473_600_000).saturating_mul(10_000);
    let (mut utc, mut l) = ([0u16; 8], [0u16; 8]);
    // SAFETY: SYSTEMTIME son ocho u16 y FILETIME ocho bytes; ambos viven aquí.
    unsafe {
        FileTimeToSystemTime(&f, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut l);
    }
    // Año, mes, día de la semana, día, hora, minuto…
    (l[0], l[1], l[3], l[4], l[5])
}

#[cfg(not(windows))]
fn fecha_local(ms: u64) -> (u16, u16, u16, u16, u16) {
    let m = ms / 60_000;
    (
        0,
        1,
        (m / 1440 % 28) as u16,
        (m / 60 % 24) as u16,
        (m % 60) as u16,
    )
}

/// Última línea del nodo: qué pasa o cómo acabó. Siempre nombra el estado o su
/// resultado, para que no dependa del color.
pub fn resultado_corto(t: &Tarjeta, ahora: u64) -> String {
    let d = duracion(t.duracion_ms(ahora));
    match t.estado {
        EstadoTarjeta::Preparando => "Preparando la llamada".into(),
        EstadoTarjeta::EsperandoPermiso => "Espera permiso".into(),
        EstadoTarjeta::Ejecutando if t.mcp.is_some() => {
            format!("En espera, {}", reloj(t.duracion_ms(ahora)))
        }
        EstadoTarjeta::Ejecutando => format!("Ejecutando, {}", reloj(t.duracion_ms(ahora))),
        EstadoTarjeta::Denegada => "Denegado".into(),
        EstadoTarjeta::Interrumpida => "Interrumpido".into(),
        EstadoTarjeta::Fallida => {
            let s = texto_salida(t);
            let l = primera_linea(&s);
            match l
                .to_lowercase()
                .strip_prefix("exit code ")
                .map(str::to_owned)
            {
                Some(c) => format!("Código {c} en {d}"),
                None => format!("Error: {}", acortar(l, 80)),
            }
        }
        EstadoTarjeta::Completada => match lineas_diff(t) {
            Some(l) => {
                let (mas, menos) = conteo(&l);
                format!("+{mas} −{menos} líneas, {d}")
            }
            None => match texto_salida(t).lines().count() {
                0 => format!("Sin salida, {d}"),
                n => format!("{}, {d}", plural(n, "línea", "líneas")),
            },
        },
    }
}

/// Frase que empieza por el verbo.
pub fn frase(t: &Tarjeta, cwd: &Path) -> String {
    let (tipo, destino, llamada) = resumir(t, cwd);
    let corta = acortar(&llamada, 60);
    let ruta = llamada.rsplit('/').next().unwrap_or(&llamada).to_owned();
    let (infinitivo, presente, objeto) = match (tipo, t.herramienta.as_str()) {
        (Tipo::Mcp, _) => ("consultar", "Consulta", format!("{destino} / {corta}")),
        (Tipo::Bash, _) => ("ejecutar", "Ejecuta", corta),
        (Tipo::Agente, _) => ("lanzar", "Lanza", format!("un agente: {corta}")),
        (Tipo::Api, "WebSearch") => ("buscar", "Busca", format!("en la web {corta}")),
        (Tipo::Api, _) => ("pedir", "Pide", format!("{destino} {corta}")),
        (_, "Read") => ("leer", "Lee", ruta),
        (_, "Edit" | "MultiEdit" | "NotebookEdit") => ("editar", "Edita", ruta),
        (_, "Write") => ("escribir", "Escribe", ruta),
        (_, "Glob" | "Grep" | "LS") => ("buscar", "Busca", corta),
        (_, PREGUNTA) => ("preguntarte", "Te pregunta", corta),
        (_, "TodoWrite") => ("actualizar", "Actualiza", "el plan".into()),
        _ => ("usar", "Usa", corta),
    };
    match t.estado {
        EstadoTarjeta::EsperandoPermiso => format!("Quiere {infinitivo} {objeto}"),
        EstadoTarjeta::Fallida => format!("Falló al {infinitivo} {objeto}"),
        EstadoTarjeta::Denegada => format!("No pudo {infinitivo} {objeto}: denegado"),
        _ => format!("{presente} {objeto}"),
    }
}

// ---------------------------------------------------------------- diff

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Signo {
    Igual,
    Mas,
    Menos,
    /// «⋯ N líneas iguales».
    Salto,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Linea {
    pub numero: Option<u64>,
    pub signo: Signo,
    pub texto: String,
}

pub fn lineas_diff(t: &Tarjeta) -> Option<Vec<Linea>> {
    let mut r = Vec::new();
    let fragmentos = t.diff().unwrap_or_default();
    if !fragmentos.is_empty() {
        let mut siguiente = 1;
        for f in fragmentos {
            let iguales = f.inicio_nuevo.saturating_sub(siguiente);
            if iguales > 0 {
                r.push(Linea {
                    numero: None,
                    signo: Signo::Salto,
                    texto: format!(
                        "⋯ {}",
                        plural(iguales as usize, "línea igual", "líneas iguales")
                    ),
                });
            }
            let (mut viejo, mut nuevo) = (f.inicio_viejo, f.inicio_nuevo);
            for l in f.lineas {
                let (signo, numero, texto) = match l {
                    LineaDiff::Contexto(s) => {
                        viejo += 1;
                        nuevo += 1;
                        (Signo::Igual, nuevo - 1, s)
                    }
                    LineaDiff::Quitada(s) => {
                        viejo += 1;
                        (Signo::Menos, viejo - 1, s)
                    }
                    LineaDiff::Agregada(s) => {
                        nuevo += 1;
                        (Signo::Mas, nuevo - 1, s)
                    }
                };
                r.push(Linea {
                    numero: Some(numero),
                    signo,
                    texto: limpiar(&texto),
                });
            }
            siguiente = nuevo;
        }
        return Some(r);
    }
    // Un archivo nuevo llega sin parche, y una edición sin aprobar todavía no
    // tiene resultado: en los dos casos el cambio está en la entrada.
    diff_de_entrada(&t.herramienta, &t.entrada)
}

pub fn diff_de_entrada(herramienta: &str, entrada: &Value) -> Option<Vec<Linea>> {
    let bloque = |texto: &str, signo: Signo, numerar: bool| {
        texto
            .lines()
            .enumerate()
            .map(|(i, l)| Linea {
                numero: numerar.then_some(i as u64 + 1),
                signo,
                texto: limpiar(l),
            })
            .collect::<Vec<_>>()
    };
    let edicion = |e: &Value| {
        let viejo = bloque(campo(e, &["old_string"])?, Signo::Menos, false);
        let nuevo = bloque(campo(e, &["new_string"])?, Signo::Mas, false);
        // El modelo cita líneas de contexto que no cambian: solo cuentan las
        // que quedan entre el comienzo y el final comunes.
        let iguales = |(a, b): &(&Linea, &Linea)| a.texto == b.texto;
        let antes = viejo.iter().zip(&nuevo).take_while(iguales).count();
        let despues = viejo[antes..]
            .iter()
            .rev()
            .zip(nuevo[antes..].iter().rev())
            .take_while(iguales)
            .count();
        let igual = |l: &Linea| Linea {
            signo: Signo::Igual,
            ..l.clone()
        };
        let fin = nuevo.len() - despues;
        Some(
            nuevo[..antes]
                .iter()
                .map(igual)
                .chain(viejo[antes..viejo.len() - despues].iter().cloned())
                .chain(nuevo[antes..fin].iter().cloned())
                .chain(nuevo[fin..].iter().map(igual))
                .collect(),
        )
    };
    match herramienta {
        "Write" => Some(bloque(campo(entrada, &["content"])?, Signo::Mas, true)),
        "Edit" => edicion(entrada),
        "MultiEdit" => Some(
            entrada
                .get("edits")?
                .as_array()?
                .iter()
                .filter_map(edicion)
                .flatten()
                .collect(),
        ),
        _ => None,
    }
}

pub fn edita_archivos(herramienta: &str) -> bool {
    matches!(herramienta, "Edit" | "MultiEdit" | "Write" | "NotebookEdit")
}

pub fn conteo(l: &[Linea]) -> (usize, usize) {
    let n = |s: Signo| l.iter().filter(|x| x.signo == s).count();
    (n(Signo::Mas), n(Signo::Menos))
}

// ---------------------------------------------------------------- agentes

pub fn estado_agente(a: &Actividad, ag: &Agente, detenida: bool) -> (Estado, &'static str) {
    if a.permisos.iter().any(|p| p.agente == ag.id) {
        return (Estado::EsperaPermiso, Estado::EsperaPermiso.nombre());
    }
    let de = |e: Estado| (e, e.nombre());
    match ag.estado {
        EstadoAgente::Completado => de(Estado::Terminado),
        EstadoAgente::Fallido => de(Estado::Error),
        EstadoAgente::Interrumpido => (Estado::EnCola, "Interrumpido"),
        EstadoAgente::Trabajando => {
            let ejecuta = a.llamadas(&ag.id).any(|t| !t.estado.terminada());
            de(if ejecuta {
                Estado::Ejecutando
            } else {
                Estado::Pensando
            })
        }
        EstadoAgente::EnReposo => {
            let ultimo = a.linea.iter().rev().find_map(|e| match e {
                Entrada::FinTurno { resumen, .. } => Some(resumen.exito),
                _ => None,
            });
            match ultimo {
                Some(false) if detenida => (Estado::EnCola, "Interrumpido"),
                Some(false) => de(Estado::Error),
                Some(true) => de(Estado::Terminado),
                None if a.linea.is_empty() => (Estado::EnCola, "En reposo"),
                None => de(Estado::Terminado),
            }
        }
    }
}

/// Estado de la pestaña. Un subagente que falló no la deja en rojo para
/// siempre: cuenta mientras el turno sigue. Uno en segundo plano que aún
/// trabaja la mantiene ejecutando aunque el turno haya terminado.
pub fn estado_pestana(a: &Actividad, detenida: bool) -> (Estado, &'static str) {
    a.agentes
        .iter()
        .map(|g| (g, estado_agente(a, g, detenida)))
        .filter(|(g, (e, _))| g.id == PRINCIPAL || a.ocupado || *e == Estado::Ejecutando)
        .map(|(_, e)| e)
        .min_by_key(|(e, _)| e.urgencia())
        .unwrap_or((Estado::EnCola, "En reposo"))
}

pub fn nombre_agente(g: &Agente) -> String {
    if g.id == PRINCIPAL {
        return "Principal".into();
    }
    g.descripcion
        .clone()
        .or_else(|| g.tipo.clone())
        .unwrap_or_else(|| "Subagente".into())
}

pub fn frase_agente(a: &Actividad, g: &Agente, cwd: &Path, detenida: bool) -> String {
    let (e, nombre) = estado_agente(a, g, detenida);
    match e {
        Estado::EsperaPermiso | Estado::Ejecutando => {
            let abiertas = || a.llamadas(&g.id).filter(|t| !t.estado.terminada());
            match (abiertas().rfind(|t| !t.lanza_agente), abiertas().count()) {
                (Some(t), _) => frase(t, cwd),
                (None, 0) => nombre.into(),
                (None, 1) => "Espera a 1 agente".into(),
                (None, n) => format!("Espera a {n} agentes"),
            }
        }
        Estado::Pensando => "Decide el siguiente paso".into(),
        Estado::Error => match (&g.resumen, a.ultima_llamada(&g.id)) {
            (Some(r), _) => format!("Falló: {}", acortar(primera_linea(r), 80)),
            (None, Some(t)) if t.estado == EstadoTarjeta::Fallida => frase(t, cwd),
            _ => "Terminó con error".into(),
        },
        Estado::Terminado => "Terminó".into(),
        Estado::EnCola => nombre.into(),
    }
}

pub fn vivo(g: &Agente) -> bool {
    g.estado == EstadoAgente::Trabajando
}

/// Última llamada del agente sin contar las que lanzan subagentes, que ya
/// tienen su propio nodo.
pub fn llamada_visible<'a>(a: &'a Actividad, agente: &str) -> Option<&'a Tarjeta> {
    a.llamadas(agente).rev().find(|t| !t.lanza_agente)
}

pub fn titulo_permiso(a: &Actividad, p: &Permiso) -> String {
    let quien = a
        .agente(&p.agente)
        .map(nombre_agente)
        .unwrap_or_else(|| "Principal".into());
    format!("{} pide permiso", acortar(&quien, 40))
}

// ---------------------------------------------------------------- chat

/// De quién era una llamada, recordado cuando ya salió de memoria.
#[derive(Clone, PartialEq, Debug)]
pub struct Vista {
    pub agente: String,
    pub tipo: Tipo,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Fila {
    /// Índices en `Actividad::linea`.
    Usuario(usize),
    Texto(usize),
    Pensamiento(usize),
    Compactacion(usize),
    /// El usuario detuvo el turno.
    Corte,
    /// Turno terminado con éxito.
    Fin(usize),
    Fallo(usize),
    Agentes(Vec<String>),
    Herramientas(Vec<String>),
}

/// El chat solo cuenta la conversación con el agente principal: las llamadas
/// seguidas se resumen en una fila y su detalle vive en la vista de agentes.
pub fn filas(a: &Actividad, vistas: &HashMap<String, Vista>) -> Vec<Fila> {
    let mut r: Vec<Fila> = Vec::new();
    for (i, e) in a.linea.iter().enumerate() {
        match e {
            Entrada::Usuario { texto, .. } if es_corte(texto) => r.push(Fila::Corte),
            Entrada::Usuario { texto, .. } if es_inyectado(texto) => {}
            Entrada::Usuario { .. } => r.push(Fila::Usuario(i)),
            Entrada::Texto { agente, texto, .. }
                if agente == PRINCIPAL && !texto.trim().is_empty() && !es_relleno(texto) =>
            {
                r.push(Fila::Texto(i))
            }
            Entrada::Pensamiento { agente, .. } if agente == PRINCIPAL => {
                r.push(Fila::Pensamiento(i))
            }
            Entrada::Compactacion { .. } => r.push(Fila::Compactacion(i)),
            Entrada::FinTurno { resumen, .. } => match resumen.desenlace {
                Desenlace::Completado => r.push(Fila::Fin(i)),
                _ if r.last() == Some(&Fila::Corte) => {}
                Desenlace::Interrumpido => r.push(Fila::Corte),
                Desenlace::Error => r.push(Fila::Fallo(i)),
            },
            Entrada::Tarjeta { id } => {
                let dueno = a
                    .tarjeta(id)
                    .map(|t| t.agente.as_str())
                    .or_else(|| vistas.get(id).map(|v| v.agente.as_str()))
                    .unwrap_or(PRINCIPAL);
                if dueno != PRINCIPAL {
                    continue;
                }
                let lanza = a.agente(id).is_some();
                match r.last_mut() {
                    Some(Fila::Agentes(ids)) if lanza => ids.push(id.clone()),
                    Some(Fila::Herramientas(ids)) if !lanza => ids.push(id.clone()),
                    _ if lanza => r.push(Fila::Agentes(vec![id.clone()])),
                    _ => r.push(Fila::Herramientas(vec![id.clone()])),
                }
            }
            _ => {}
        }
    }
    r
}

/// Respuesta que el CLI inventa para cerrar un turno interrumpido.
fn es_relleno(texto: &str) -> bool {
    texto.trim() == "No response requested."
}

/// El CLI anota la interrupción como si la hubiera escrito el usuario.
pub fn es_corte(texto: &str) -> bool {
    texto
        .trim_start()
        .starts_with("[Request interrupted by user")
}

/// Avisos que el CLI guarda en el transcript con el rol del usuario.
fn es_inyectado(texto: &str) -> bool {
    let t = texto.trim_start();
    ["<task-notification", "<system-reminder", "<local-command"]
        .iter()
        .any(|x| t.starts_with(x))
        // Cambiar de modelo desde la app también deja un mensaje.
        || comando_escrito(t).is_some_and(|c| c.starts_with("/model"))
}

/// El transcript guarda los comandos con barra envueltos en etiquetas.
pub fn comando_escrito(texto: &str) -> Option<String> {
    let entre =
        |abre: &str, cierra: &str| Some(texto.split_once(abre)?.1.split_once(cierra)?.0.trim());
    if !texto.trim_start().starts_with("<command-") {
        return None;
    }
    let nombre = entre("<command-name>", "</command-name>")?;
    let args = entre("<command-args>", "</command-args>").unwrap_or("");
    Some(format!("{nombre} {args}").trim().to_owned())
}

#[cfg(test)]
mod pruebas_comandos {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn los_comandos_se_leen_como_se_escribieron() {
        let t = "<command-name>/compact</command-name>\n  <command-args>breve</command-args>";
        assert_eq!(comando_escrito(t).as_deref(), Some("/compact breve"));
        assert!(!es_inyectado(t));
        assert!(es_inyectado(
            "<command-name>/model</command-name><command-args>haiku</command-args>"
        ));
        assert_eq!(comando_escrito("usa <command-name>"), None);
    }
}

/// Lo escribió el usuario: ni aviso del CLI ni salida de un comando.
pub fn es_mensaje(texto: &str) -> bool {
    !es_corte(texto) && !texto.trim_start().starts_with('<')
}

/// Texto de la respuesta que termina en la entrada `hasta` (sin incluirla).
pub fn respuesta_desde(a: &Actividad, hasta: usize) -> String {
    let mut partes: Vec<&str> = a.linea[..hasta.min(a.linea.len())]
        .iter()
        .rev()
        .take_while(|e| !matches!(e, Entrada::Usuario { .. }))
        .filter_map(|e| match e {
            Entrada::Texto { agente, texto, .. }
                if agente == PRINCIPAL && !texto.trim().is_empty() && !es_relleno(texto) =>
            {
                Some(texto.trim())
            }
            _ => None,
        })
        .collect();
    partes.reverse();
    partes.join("\n\n")
}

pub fn contexto_agente(g: &Agente) -> Option<f64> {
    let v = g.ventana_contexto.filter(|v| *v > 0)?;
    (g.contexto_usado > 0).then_some(g.contexto_usado as f64 / v as f64)
}

#[derive(Clone, Debug)]
pub struct CambioArchivo {
    pub ruta: String,
    pub mas: usize,
    pub menos: usize,
    /// La última llamada que lo tocó.
    pub tarjeta: Tarjeta,
}

/// Archivos que cambió el turno que termina en la entrada `n`, subagentes
/// incluidos, en el orden en que se tocaron.
pub fn cambios_de_turno(a: &Actividad, n: usize) -> Vec<CambioArchivo> {
    let mut r: Vec<CambioArchivo> = Vec::new();
    let inicio = a.linea[..n.min(a.linea.len())]
        .iter()
        .rposition(|e| match e {
            Entrada::Usuario { texto, .. } => !es_inyectado(texto),
            Entrada::FinTurno { .. } => true,
            _ => false,
        })
        .map_or(0, |i| i + 1);
    for e in &a.linea[inicio..n.min(a.linea.len())] {
        let Entrada::Tarjeta { id } = e else { continue };
        let Some(t) = a
            .tarjeta(id)
            .filter(|t| t.estado == EstadoTarjeta::Completada)
        else {
            continue;
        };
        let edita = matches!(
            t.herramienta.as_str(),
            "Edit" | "MultiEdit" | "Write" | "NotebookEdit"
        );
        let (true, Some(ruta)) = (edita, ruta_de(&t.entrada)) else {
            continue;
        };
        let (mas, menos) = conteo(&lineas_diff(t).unwrap_or_default());
        match r.iter_mut().find(|c| c.ruta == ruta) {
            Some(c) => {
                c.mas += mas;
                c.menos += menos;
                c.tarjeta = t.clone();
            }
            None => r.push(CambioArchivo {
                ruta: ruta.to_owned(),
                mas,
                menos,
                tarjeta: t.clone(),
            }),
        }
    }
    r
}

/// Texto del mensaje al que responde el turno que termina en `n`.
pub fn mensaje_de_turno(a: &Actividad, n: usize) -> Option<String> {
    a.linea[..n.min(a.linea.len())]
        .iter()
        .rev()
        .find_map(|e| match e {
            Entrada::Usuario { texto, .. } if es_mensaje(texto) => Some(texto.clone()),
            _ => None,
        })
        .filter(|t| !t.trim().is_empty())
}

/// Cuándo se envió el último mensaje.
pub fn inicio_turno(a: &Actividad) -> Option<u64> {
    a.linea.iter().rev().find_map(|e| match e {
        Entrada::Usuario { ms, .. } => Some(*ms),
        _ => None,
    })
}

/// Lo que se pide aprobar, en una línea: el comando, la ruta o la pregunta.
pub fn objeto_permiso(p: &Permiso) -> String {
    let tipo = if p.mcp.is_some() {
        Tipo::Mcp
    } else {
        Tipo::de_nombre(&p.herramienta)
    };
    let (destino, llamada) = destino_y_llamada(
        tipo,
        &p.herramienta,
        p.mcp.as_ref(),
        &p.entrada,
        Path::new(""),
    );
    match tipo {
        Tipo::Mcp => format!("{destino} / {llamada}"),
        Tipo::Archivo => format!("{} {llamada}", p.herramienta),
        _ => llamada,
    }
}

pub fn titulo_sesion(a: &Actividad) -> Option<String> {
    a.linea.iter().find_map(|e| match e {
        Entrada::Usuario { texto, .. } if !texto.trim_start().starts_with(['<', '/']) => {
            Some(acortar(primera_linea(texto), 80)).filter(|s| !s.is_empty())
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_protocol::parsear_linea;

    fn reproducir(nombre: &str) -> Actividad {
        let ruta = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../claude-protocol/tests/fixtures")
            .join(nombre);
        let mut a = Actividad::new();
        for l in std::fs::read_to_string(ruta).unwrap().lines() {
            let v: Value = serde_json::from_str(l).unwrap();
            if v["dir"] == "out" {
                let m = parsear_linea(&v["msg"].to_string()).unwrap();
                a.aplicar(&m, v["t"].as_u64().unwrap());
            }
        }
        a
    }

    #[test]
    fn formatos() {
        assert_eq!(duracion(8_200), "8,2 s");
        assert_eq!(duracion(276_000), "4:36");
        assert_eq!(reloj(14_000), "0:14");
        assert_eq!(tokens(68_300), "68,3k");
        assert_eq!(tokens(3_600_000), "3,6M");
        assert_eq!(costo(16.918), "$16,92");
    }

    #[test]
    fn nombres_de_modelo() {
        assert_eq!(nombre_modelo("claude-opus-5-6"), "Opus 5.6");
        assert_eq!(nombre_modelo("claude-haiku-4-5-20251001"), "Haiku 4.5");
        assert_eq!(nombre_modelo("claude-sonnet-5-6[1m]"), "Sonnet 5.6");
        assert_eq!(nombre_modelo("haiku"), "Haiku");
    }

    #[test]
    fn rutas_relativas_al_proyecto() {
        let c = Path::new(r"C:\Proy");
        assert_eq!(ruta_corta(r"c:\proy\src\a.rs", c), "src/a.rs");
        assert_eq!(ruta_corta(r"C:\Proyecto\a.rs", c), r"C:\Proyecto\a.rs");
    }

    #[test]
    fn la_hora_de_hoy_va_sin_fecha() {
        assert!(!hora(crate::app::ahora_ms()).contains(' '));
        assert!(hora(1_000_000_000_000).contains("sep, "));
    }

    #[test]
    fn limpia_ansi_y_tabuladores() {
        assert_eq!(limpiar("\u{1b}[31mrojo\u{1b}[0m\ta\r\n"), "rojo    a\n");
    }

    #[test]
    fn diff_de_la_captura_de_edicion() {
        let a = reproducir("editar.jsonl");
        let t = a.tarjetas().find(|t| t.herramienta == "Edit").unwrap();
        let l = lineas_diff(t).unwrap();
        let (mas, menos) = conteo(&l);
        assert!(mas > 0 && menos > 0);
        assert!(
            l.iter()
                .all(|l| l.signo == Signo::Salto || l.numero.is_some())
        );
    }

    #[test]
    fn archivo_nuevo_se_muestra_entero_como_agregado() {
        let l = diff_de_entrada("Write", &serde_json::json!({"content":"a\nb"})).unwrap();
        assert_eq!(conteo(&l), (2, 0));
        assert_eq!(l[1].numero, Some(2));
    }

    #[test]
    fn la_vista_previa_de_una_edicion_no_cuenta_el_contexto() {
        let l = diff_de_entrada(
            "Edit",
            &serde_json::json!({"old_string":"a\n}\n}","new_string":"a\n}\n\nb\n}"}),
        )
        .unwrap();
        assert_eq!(conteo(&l), (2, 0));
        assert_eq!(l.len(), 5);
    }

    #[test]
    fn el_chat_agrupa_agentes_y_omite_lo_de_los_subagentes() {
        let a = reproducir("subagente.jsonl");
        let f = filas(&a, &HashMap::new());
        let agentes: usize = f
            .iter()
            .map(|f| match f {
                Fila::Agentes(ids) => ids.len(),
                _ => 0,
            })
            .sum();
        assert!(agentes > 0);
        assert_eq!(agentes, a.hijos(PRINCIPAL).count());
        for x in &f {
            if let Fila::Herramientas(ids) = x {
                assert!(
                    ids.iter()
                        .all(|i| a.tarjeta(i).unwrap().agente == PRINCIPAL)
                );
            }
        }
    }

    #[test]
    fn una_interrupcion_no_es_un_mensaje_del_usuario() {
        let mut a = Actividad::new();
        for l in [
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]},"parent_tool_use_id":null}"#,
            r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#,
        ] {
            a.aplicar(&parsear_linea(l).unwrap(), 0);
        }
        assert_eq!(filas(&a, &HashMap::new()), vec![Fila::Corte]);
    }

    #[test]
    fn mcp_muestra_servidor_y_herramienta() {
        let a = reproducir("mcp.jsonl");
        let t = a.tarjetas().find(|t| t.mcp.is_some()).unwrap();
        let (tipo, destino, llamada) = resumir(t, Path::new("C:\\"));
        let m = t.mcp.as_ref().unwrap();
        assert_eq!(
            (tipo, destino, llamada),
            (Tipo::Mcp, m.servidor.clone(), m.herramienta.clone())
        );
    }
}
