//! Documentos abiertos dentro de la app: Markdown con el motor del chat y
//! texto tal cual. Son de solo lectura y nada de lo que contienen se ejecuta.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{prelude::*, *};
use gpui_base::input::{
    self, Diagnostic, Editor, EditorState, InputEvent, OverviewRulerDecoration,
    OverviewRulerDecorationCollection, OverviewRulerLane, Position, RopeExt as _,
};
use regex::{Regex, RegexBuilder};

use crate::abrir::{Como, tipo_de};
use crate::app::{Deck, Pestana, Vista};
use crate::barra::{self, Carril, Desplazable as _, Pesos, alto_de, con_barra};
use crate::campo::{self, Campo, EventoCampo};
use crate::componentes::*;
use crate::edicion::{
    self, ErrorJson, FalloAlGuardar, Formato, Lenguaje, Sello, decodificar, sello,
};
use crate::markdown::{self, Bloque, Sitio, Trozo};
use crate::ordenes::{Edicion, Ejecutar, Orden};
use crate::presentacion::{Linea, limpiar, plano, plural};
use crate::registro::EnFondo;
use crate::rutas::{Buscador, Referencia};
use crate::tema::{Tema, espacio, fuente, radio, texto};
use crate::texto_sel::{self, DOCUMENTO, Hallazgos, Texto, Textos};

/// Tipos que se abren aquí, con el nombre que les da `tipo_de`.
pub const TIPOS: [&str; 9] = [
    "md", "markdown", "txt", "json", "jsonc", "yaml", "yml", "toml", "env",
];
/// Por encima solo se lee.
pub const EDITABLE: u64 = 20 * 1024 * 1024;
/// Por encima ni se lee: se ofrece VS Code.
pub const MAXIMO: u64 = 60 * 1024 * 1024;
const MAX_ABIERTOS: usize = 5;
const MAX_IMAGEN: u64 = 20 * 1024 * 1024;

const ANCHO_LECTURA: f32 = 820.;
const ALTO_LINEA: f32 = 19.;
/// Una fila de la lista se maqueta entera aunque solo se vea un trozo.
const LINEAS_POR_TROZO: usize = 150;
const FILAS_POR_TROZO: usize = 60;
const MAX_HALLAZGOS: usize = 20_000;
const MAX_MARCAS: usize = 2_000;
/// Lo que se espera sin teclear para validar y rehacer la vista previa.
const PAUSA: Duration = Duration::from_millis(300);

pub fn tipo(ruta: &Path) -> Option<Lenguaje> {
    Some(match tipo_de(ruta).as_str() {
        "md" | "markdown" => Lenguaje::Markdown,
        "txt" => Lenguaje::Texto,
        "json" | "jsonc" => Lenguaje::Json,
        "yaml" | "yml" => Lenguaje::Yaml,
        "toml" => Lenguaje::Toml,
        "env" => Lenguaje::Env,
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fallo {
    Grande(u64),
    NoEsTexto,
    Lectura(String),
}

impl Fallo {
    fn mensaje(&self) -> (String, &'static str) {
        match self {
            Fallo::Grande(n) => (
                format!("El archivo ocupa {} MB", n / (1024 * 1024)),
                "Aquí se abren archivos de hasta 60 MB. VS Code puede con él.",
            ),
            Fallo::NoEsTexto => (
                "No parece un archivo de texto".into(),
                "No está en UTF-8 ni en UTF-16, así que se vería como símbolos sin sentido.",
            ),
            Fallo::Lectura(e) => (
                "No se pudo leer el archivo".into(),
                if e.is_empty() {
                    ""
                } else {
                    "Puede que otro programa lo tenga bloqueado o que falten permisos."
                },
            ),
        }
    }
}

#[derive(Debug)]
struct Fila {
    bloque: usize,
    trozo: Option<Trozo>,
    imagenes: Vec<PathBuf>,
    /// El párrafo no es más que imágenes: no se escribe su texto alternativo.
    solo_imagen: bool,
}

#[derive(Debug, PartialEq)]
struct Titulo {
    fila: usize,
    nivel: u8,
    texto: String,
    ancla: String,
}

/// Un Markdown listo para leerse. Se prepara fuera del hilo de la interfaz.
#[derive(Debug, Default)]
pub struct Contenido {
    bloques: Vec<Bloque>,
    filas: Vec<Fila>,
    titulos: Vec<Titulo>,
    pesos: Pesos,
}

/// Lo que se lee de un archivo.
#[derive(Debug)]
struct Leido {
    texto: Arc<str>,
    formato: Formato,
    /// Solo en Markdown.
    contenido: Option<Contenido>,
}

fn cargar(ruta: &Path, cwd: &Path) -> (Option<Sello>, Result<Leido, Fallo>) {
    // El sello va antes: lo que se escriba mientras se lee se verá como cambio.
    let Some(s) = sello(ruta) else {
        return (None, Err(Fallo::Lectura(String::new())));
    };
    if s.1 > MAXIMO {
        return (Some(s), Err(Fallo::Grande(s.1)));
    }
    let r = match std::fs::read(ruta) {
        Err(e) => Err(Fallo::Lectura(e.to_string())),
        Ok(b) => match decodificar(&b) {
            None => Err(Fallo::NoEsTexto),
            Some((t, formato)) => Ok(Leido {
                contenido: (tipo(ruta) == Some(Lenguaje::Markdown))
                    .then(|| Contenido::nuevo(&t, ruta, cwd)),
                texto: t.into(),
                formato,
            }),
        },
    };
    (Some(s), r)
}

impl Contenido {
    fn nuevo(texto: &str, ruta: &Path, cwd: &Path) -> Self {
        let mut c = Contenido::default();
        c.interpretar(&limpiar(texto), ruta, cwd);
        c
    }

    fn interpretar(&mut self, texto: &str, ruta: &Path, cwd: &Path) {
        let carpeta = ruta.parent().unwrap_or(cwd);
        let (cabecera, resto) = separar_cabecera(texto);
        if let Some(c) = cabecera {
            self.bloques = markdown::interpretar(&format!("~~~~yaml\n{c}\n~~~~"));
        }
        self.bloques.extend(markdown::interpretar(resto));
        let existe = |r: &Path| r.exists();
        markdown::enlazar(
            &mut self.bloques,
            &Buscador::nuevo(cwd, &existe).de_documento(carpeta),
        );
        let mut anclas = HashMap::new();
        let bloques = std::mem::take(&mut self.bloques);
        for (bloque, b) in bloques.iter().enumerate() {
            let entera = Fila {
                bloque,
                trozo: None,
                imagenes: Vec::new(),
                solo_imagen: false,
            };
            match b {
                Bloque::Parrafo { rico, titulo, .. } => {
                    if *titulo > 0 {
                        self.titulos.push(Titulo {
                            fila: self.filas.len(),
                            nivel: *titulo,
                            texto: rico.texto.clone(),
                            ancla: ancla(&rico.texto, &mut anclas),
                        });
                    }
                    let mut imagenes = Vec::new();
                    let mut hasta = 0;
                    let mut solo = true;
                    for (r, de) in rico.imagenes() {
                        let hay = imagen(de, carpeta);
                        solo &= hay.is_some() && rico.texto[hasta..r.start].trim().is_empty();
                        hasta = r.end;
                        imagenes.extend(hay);
                    }
                    self.filas.push(Fila {
                        solo_imagen: solo
                            && !imagenes.is_empty()
                            && rico.texto[hasta..].trim().is_empty(),
                        imagenes,
                        ..entera
                    });
                }
                Bloque::Codigo { texto, .. } => {
                    let cortes = texto
                        .match_indices('\n')
                        .map(|(i, _)| i)
                        .skip(LINEAS_POR_TROZO - 1)
                        .step_by(LINEAS_POR_TROZO);
                    self.trocear(bloque, texto.len(), 1, cortes.collect());
                }
                Bloque::Tabla(filas) => {
                    let cortes = (FILAS_POR_TROZO..filas.len()).step_by(FILAS_POR_TROZO);
                    self.trocear(bloque, filas.len(), 0, cortes.collect());
                }
                Bloque::Regla => self.filas.push(entera),
            }
        }
        self.bloques = bloques;
        self.pesos = Pesos::de(self.filas.iter().map(|f| self.alto(f)));
    }

    fn alto(&self, f: &Fila) -> f32 {
        let fotos = 240. * f.imagenes.len() as f32;
        fotos
            + match &self.bloques[f.bloque] {
                Bloque::Parrafo { rico, titulo, .. } => {
                    alto_de(&rico.texto) + if *titulo > 0 { 16. } else { 0. }
                }
                Bloque::Codigo { texto, .. } => {
                    let r = f.trozo.as_ref().map_or(0..texto.len(), |x| x.rango.clone());
                    20. + ALTO_LINEA * texto[r].lines().count() as f32
                }
                Bloque::Tabla(filas) => {
                    32. * f.trozo.as_ref().map_or(filas.len(), |x| x.rango.len()) as f32
                }
                Bloque::Regla => 24.,
            }
    }

    /// `salto`: lo que ocupa lo que hay entre dos trozos.
    fn trocear(&mut self, bloque: usize, total: usize, salto: usize, cortes: Vec<usize>) {
        let mut desde = 0;
        let n = cortes.len();
        for (i, fin) in cortes.into_iter().chain([total]).enumerate() {
            self.filas.push(Fila {
                bloque,
                trozo: (n > 0).then_some(Trozo {
                    rango: desde..fin,
                    primero: i == 0,
                    ultimo: i == n,
                }),
                imagenes: Vec::new(),
                solo_imagen: false,
            });
            desde = fin + salto;
        }
    }

    /// Lo que registra cada fila al pintarse, para copiar y buscar en las que
    /// no están a la vista.
    fn textos(&self, i: usize) -> Vec<Texto> {
        let f = &self.filas[i];
        if f.solo_imagen {
            return Vec::new();
        }
        markdown::textos(&self.bloques, f.bloque, f.trozo.as_ref())
    }

    /// A qué altura de su fila está, más o menos, algo encontrado en ella.
    fn bajada(&self, fila: usize, pieza: usize, byte: usize) -> f32 {
        let f = &self.filas[fila];
        match &self.bloques[f.bloque] {
            Bloque::Codigo { texto, .. } => {
                let desde = f.trozo.as_ref().map_or(0, |x| x.rango.start);
                texto[desde..desde + byte].matches('\n').count() as f32 * ALTO_LINEA
            }
            Bloque::Tabla(filas) => {
                (pieza / filas.first().map_or(1, Vec::len).max(1)) as f32 * ALTO_LINEA
            }
            _ => 0.,
        }
    }

    fn buscar(&self, patron: &Regex) -> Vec<Hallazgo> {
        (0..self.filas.len())
            .flat_map(|f| {
                self.textos(f)
                    .iter()
                    .enumerate()
                    .flat_map(|(n, p)| {
                        patron
                            .find_iter(p.texto())
                            .map(|m| (f, n, m.range()))
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
            .take(MAX_HALLAZGOS)
            .collect()
    }
}

/// El bloque de metadatos entre `---` con el que empiezan skills y agentes.
fn separar_cabecera(s: &str) -> (Option<&str>, &str) {
    let partes = || {
        let r = s.strip_prefix("---\n")?;
        let (c, r) = r.split_once("\n---")?;
        let r = r.strip_prefix('\n').or(r.is_empty().then_some(r))?;
        (c.contains(':')).then_some((Some(c), r))
    };
    partes().unwrap_or((None, s))
}

/// Como las genera GitHub, para que sirvan los enlaces `#seccion`.
fn ancla(titulo: &str, vistas: &mut HashMap<String, usize>) -> String {
    let base: String = titulo
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect();
    let n = vistas.entry(base.clone()).or_default();
    *n += 1;
    match *n {
        1 => base,
        n => format!("{base}-{}", n - 1),
    }
}

/// Solo las que están en el equipo: pedir una remota avisaría a su servidor.
fn imagen(de: &str, carpeta: &Path) -> Option<PathBuf> {
    let existe =
        |r: &Path| std::fs::metadata(r).is_ok_and(|m| m.is_file() && m.len() <= MAX_IMAGEN);
    let r = Buscador::nuevo(carpeta, &existe).enlace(de)?.ruta;
    let ext = r.extension()?.to_string_lossy().to_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp"]
        .contains(&ext.as_str())
        .then_some(r)
}

/// Cuántos elementos coinciden al principio y al final.
fn comunes(a: usize, b: usize, igual: impl Fn(usize, usize) -> bool) -> (usize, usize) {
    let n = a.min(b);
    let antes = (0..n).take_while(|i| igual(*i, *i)).count();
    let despues = (1..=n - antes).take_while(|i| igual(a - i, b - i)).count();
    (antes, despues)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Opciones {
    mayusculas: bool,
    palabra: bool,
    regex: bool,
}

/// Para la vista de lectura, que salvo que se pida no distingue acentos.
fn patron(busca: &str, o: Opciones) -> Option<Regex> {
    let s: String = if o.regex {
        busca.to_owned()
    } else if o.mayusculas {
        regex::escape(busca)
    } else {
        plano(busca)
            .chars()
            .map(|c| match c {
                'a' => "[aáàäâ]".into(),
                'e' => "[eéèëê]".into(),
                'i' => "[iíìïî]".into(),
                'o' => "[oóòöô]".into(),
                'u' => "[uúùüû]".into(),
                'n' => "[nñ]".into(),
                c => regex::escape(&c.to_string()),
            })
            .collect()
    };
    if busca.trim().is_empty() {
        return None;
    }
    let s = match o.palabra {
        true => format!(r"\b(?:{s})\b"),
        false => s,
    };
    RegexBuilder::new(&s)
        .case_insensitive(!o.mayusculas)
        .multi_line(true)
        .build()
        .ok()
}

type Hallazgo = (usize, usize, Range<usize>);

/// En la lectura las apariciones las busca y las marca esta vista; en el
/// editor, su motor.
struct Busqueda {
    campo: Entity<Campo>,
    reemplazo: Option<Entity<Campo>>,
    opciones: Opciones,
    hallazgos: Rc<Vec<Hallazgo>>,
    marcas: Rc<Hallazgos>,
    actual: usize,
    /// Descarta lo que llegue de una búsqueda anterior.
    vez: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Modo {
    Lectura,
    Edicion,
    Dividido,
}

/// Lo que otro programa escribió con cambios aquí sin guardar.
struct Conflicto {
    disco: Leido,
    sello: Option<Sello>,
}

pub struct Documento {
    pub ruta: PathBuf,
    lenguaje: Lenguaje,
    cwd: PathBuf,
    deck: WeakEntity<Deck>,
    pub foco: FocusHandle,
    /// Lo que llega en segundo plano la necesita para tocar el editor.
    ventana: Option<AnyWindowHandle>,
    /// Lo último leído o escrito. `None` hasta la primera lectura.
    guardado: Option<Arc<str>>,
    formato: Formato,
    sello: Option<Sello>,
    fallo: Option<Fallo>,
    leyendo: bool,
    guardando: bool,
    /// Ya no está en el disco; se sigue enseñando lo último.
    falta: bool,
    solo_lectura: bool,
    modificado: bool,
    conflicto: Option<Conflicto>,
    diferencias: Option<Rc<Vec<Linea>>>,
    aviso: Option<String>,
    error_json: Option<ErrorJson>,

    editor: Option<Entity<EditorState>>,
    /// Cuenta los cambios del texto: descarta lo calculado sobre uno anterior.
    version: usize,
    /// Texto del que salió `contenido`.
    interpretada: usize,
    contenido: Option<Arc<Contenido>>,
    modo: Modo,
    numeros: bool,
    ajuste: bool,
    indice: bool,
    bloques: ListState,
    carril: Carril,
    /// Las marcas de la barra del editor.
    regla: Option<OverviewRulerDecorationCollection>,
    busqueda: Option<Busqueda>,
    ir: Option<Entity<Campo>>,
    ir_a: Option<u32>,
    menu: Option<Point<Pixels>>,
}

impl Documento {
    pub fn nuevo(ruta: PathBuf, cwd: PathBuf, deck: WeakEntity<Deck>, cx: &mut App) -> Self {
        let bloques = ListState::new(0, ListAlignment::Top, px(400.));
        let lenguaje = tipo(&ruta).unwrap_or(Lenguaje::Texto);
        let prosa = matches!(lenguaje, Lenguaje::Markdown | Lenguaje::Texto);
        Documento {
            solo_lectura: edicion::protegido(&ruta),
            lenguaje,
            ruta,
            cwd,
            deck,
            foco: cx.focus_handle(),
            ventana: None,
            guardado: None,
            formato: Formato {
                codificacion: edicion::Codificacion::Utf8,
                crlf: false,
            },
            sello: None,
            fallo: None,
            leyendo: false,
            guardando: false,
            falta: false,
            modificado: false,
            conflicto: None,
            diferencias: None,
            aviso: None,
            error_json: None,
            editor: None,
            version: 0,
            interpretada: 0,
            contenido: None,
            modo: match lenguaje {
                Lenguaje::Markdown => Modo::Lectura,
                _ => Modo::Edicion,
            },
            numeros: true,
            ajuste: prosa,
            indice: false,
            carril: Carril::nuevo(&bloques, false),
            bloques,
            regla: None,
            busqueda: None,
            ir: None,
            ir_a: None,
            menu: None,
        }
    }

    pub fn nombre(&self) -> String {
        self.ruta
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    pub fn modificado(&self) -> bool {
        self.modificado
    }

    /// Con el foco aquí, a dónde va lo que se teclee.
    pub fn enfocar(&self, window: &mut Window, cx: &mut App) {
        let foco = match &self.editor {
            Some(e) if self.modo != Modo::Lectura => e.focus_handle(cx),
            _ => self.foco.clone(),
        };
        window.focus(&foco, cx);
    }

    fn texto(&self, cx: &App) -> Arc<str> {
        match &self.editor {
            Some(e) => e.read(cx).text().to_string().into(),
            None => self.guardado.clone().unwrap_or_default(),
        }
    }

    fn avisar(&mut self, e: impl Into<String>, cx: &mut Context<Self>) {
        let e = e.into();
        log::warn!("documento: {e}");
        self.aviso = Some(e);
        cx.notify();
    }

    // ------------------------------------------------------------------ disco

    fn leer(&mut self, cx: &mut Context<Self>) {
        let Some(ventana) = self.ventana else { return };
        if std::mem::replace(&mut self.leyendo, true) {
            return;
        }
        let (ruta, cwd) = (self.ruta.clone(), self.cwd.clone());
        let tarea = cx
            .background_executor()
            .en_fondo(async move { cargar(&ruta, &cwd) });
        cx.spawn(async move |este, cx| {
            let (sello, r) = tarea.await;
            ventana
                .update(cx, |_, window, cx| {
                    este.update(cx, |d, cx| d.leido(sello, r, window, cx))
                })
                .ok();
        })
        .detach();
    }

    fn leido(
        &mut self,
        sello: Option<Sello>,
        r: Result<Leido, Fallo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leyendo = false;
        cx.notify();
        match r {
            // Mientras otro programa lo escribe puede estar bloqueado: con algo
            // que enseñar, se vuelve a intentar en el siguiente repaso.
            Err(Fallo::Lectura(_)) if self.guardado.is_some() => {}
            Err(f) if self.modificado => {
                self.sello = sello;
                self.avisar(
                    format!(
                        "El archivo cambió en disco y ya no se puede abrir: {}",
                        f.mensaje().0
                    ),
                    cx,
                );
            }
            Err(f) => {
                self.sello = sello;
                self.fallo = Some(f);
                self.guardado = None;
                self.editor = None;
                self.contenido = None;
                self.bloques.reset(0);
            }
            Ok(l) if self.modificado && *l.texto != *self.texto(cx) => {
                // Cambió la fecha pero no el texto: no hay nada que decidir.
                if self.guardado.as_ref() == Some(&l.texto) {
                    self.sello = sello;
                    return;
                }
                self.diferencias = None;
                self.conflicto = Some(Conflicto { disco: l, sello });
            }
            Ok(l) => {
                self.sello = sello;
                self.adoptar(l, window, cx);
            }
        }
    }

    /// Lo del disco pasa a ser lo que hay aquí.
    fn adoptar(&mut self, l: Leido, window: &mut Window, cx: &mut Context<Self>) {
        self.fallo = None;
        self.conflicto = None;
        self.diferencias = None;
        self.formato = l.formato;
        self.solo_lectura =
            edicion::protegido(&self.ruta) || self.sello.is_some_and(|s| s.1 > EDITABLE);
        self.guardado = Some(l.texto.clone());
        if let Some(e) = &self.editor {
            poner_texto(e, &l.texto, window, cx);
        }
        self.version += 1;
        if let Some(c) = l.contenido {
            self.interpretada = self.version;
            self.poner_contenido(Arc::new(c), cx);
        }
        self.comparar(cx);
        self.validar(cx);
        cx.notify();
    }

    /// Cada segundo, con el documento a la vista.
    pub fn vigilar(&mut self, cx: &mut Context<Self>) {
        if self.leyendo || self.guardando || (self.guardado.is_none() && self.fallo.is_none()) {
            return;
        }
        let ruta = self.ruta.clone();
        let tarea = cx
            .background_executor()
            .en_fondo(async move { sello(&ruta) });
        cx.spawn(async move |este, cx| {
            let ahora = tarea.await;
            este.update(cx, |d, cx| {
                if d.guardando {
                    return;
                }
                if d.falta != ahora.is_none() {
                    d.falta = ahora.is_none();
                    cx.notify();
                }
                let visto = match &d.conflicto {
                    Some(c) => c.sello,
                    None => d.sello,
                };
                if ahora.is_some() && ahora != visto {
                    d.leer(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn guardar(&mut self, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        let motivo = if self.conflicto.is_some() {
            Some("El archivo cambió en disco: elige antes con qué versión te quedas")
        } else if self.solo_lectura {
            Some("Este archivo es de solo lectura")
        } else {
            None
        };
        if let Some(m) = motivo {
            self.avisar(m, cx);
            return Task::ready(Err(m.into()));
        }
        if self.guardado.is_none() || (!self.modificado && !self.falta) {
            return Task::ready(Ok(()));
        }
        if self.guardando {
            // Lo que se teclee mientras se escribe va en otra vuelta.
            return cx.spawn(async move |este, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                match este.update(cx, |d, cx| d.guardar(cx)) {
                    Ok(t) => t.await,
                    Err(_) => Ok(()),
                }
            });
        }
        self.guardando = true;
        let (ruta, formato, esperado) = (self.ruta.clone(), self.formato, self.sello);
        let texto = self.texto(cx);
        let escrito = texto.clone();
        let tarea = cx
            .background_executor()
            .en_fondo(async move { edicion::guardar(&ruta, &formato.codificar(&texto), esperado) });
        cx.spawn(async move |este, cx| {
            let r = tarea.await;
            este.update(cx, |d, cx| {
                d.guardando = false;
                match r {
                    Ok(sello) => {
                        d.sello = sello;
                        d.falta = false;
                        d.aviso = None;
                        d.guardado = Some(escrito);
                        d.comparar(cx);
                        cx.notify();
                        Ok(())
                    }
                    Err(FalloAlGuardar::Cambiado) => {
                        d.leer(cx);
                        Err("El archivo cambió en disco y no se ha sobrescrito".into())
                    }
                    Err(FalloAlGuardar::Error(e)) => {
                        let e = format!("No se pudo guardar {}: {e}", d.nombre());
                        d.avisar(e.clone(), cx);
                        Err(e)
                    }
                }
            })
            .unwrap_or(Ok(()))
        })
    }

    fn recargar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.conflicto.take() {
            self.sello = c.sello;
            self.adoptar(c.disco, window, cx);
        }
    }

    /// Lo del disco se sustituirá al guardar.
    fn mantener(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.conflicto.take() {
            self.sello = c.sello;
            self.formato = c.disco.formato;
            self.guardado = Some(c.disco.texto);
            self.diferencias = None;
            self.comparar(cx);
            cx.notify();
        }
    }

    fn ver_diferencias(&mut self, cx: &mut Context<Self>) {
        let Some(c) = &self.conflicto else { return };
        if self.diferencias.take().is_some() {
            return cx.notify();
        }
        let (disco, mio) = (c.disco.texto.clone(), self.texto(cx));
        let tarea = cx
            .background_executor()
            .en_fondo(async move { edicion::diferencias(&disco, &mio) });
        cx.spawn(async move |este, cx| {
            let l = tarea.await;
            este.update(cx, |d, cx| {
                if d.conflicto.is_some() {
                    d.diferencias = Some(Rc::new(l));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // ----------------------------------------------------------------- editor

    fn asegurar_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (None, Some(texto)) = (&self.editor, self.guardado.clone()) else {
            return;
        };
        if self.modo == Modo::Lectura {
            return;
        }
        let prosa = matches!(self.lenguaje, Lenguaje::Markdown | Lenguaje::Texto);
        let (clave, numeros, ajuste) = (self.lenguaje.clave(), self.numeros, self.ajuste);
        let e = cx.new(|cx| {
            let mut e = EditorState::new(window, cx)
                .language(clave)
                .line_number(numeros)
                .soft_wrap(ajuste)
                .auto_close(!prosa)
                // La búsqueda es la barra de este visor.
                .searchable(false)
                .context_menu(false);
            e.set_highlighter_factory(edicion::fabrica(), cx);
            e.set_value(SharedString::from(texto.to_string()), window, cx);
            e
        });
        cx.subscribe(&e, |d, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                d.al_cambiar(cx);
            }
        })
        .detach();
        cx.observe(&e, |_, _, cx| cx.notify()).detach();
        self.regla = Some(e.update(cx, |e, cx| {
            e.create_overview_ruler_decorations_collection(vec![], cx)
        }));
        self.editor = Some(e);
        if let Some(l) = self.ir_a.take() {
            self.ir_a_linea(l, 1, cx);
        }
        self.buscar(false, cx);
        self.validar(cx);
    }

    fn al_cambiar(&mut self, cx: &mut Context<Self>) {
        self.version += 1;
        self.comparar(cx);
        self.marcar_carril(cx);
        self.validar(cx);
        if self.modo == Modo::Dividido {
            self.interpretar_luego(PAUSA, cx);
        }
        cx.notify();
    }

    fn comparar(&mut self, cx: &App) {
        self.modificado = match (&self.editor, &self.guardado) {
            (Some(e), Some(g)) => {
                let t = e.read(cx).text();
                t.len() != g.len() || *t != **g
            }
            _ => false,
        };
    }

    fn interpretar_luego(&mut self, pausa: Duration, cx: &mut Context<Self>) {
        if self.lenguaje != Lenguaje::Markdown || self.interpretada == self.version {
            return;
        }
        let version = self.version;
        cx.spawn(async move |este, cx| {
            if !pausa.is_zero() {
                cx.background_executor().timer(pausa).await;
            }
            let tarea = este.update(cx, |d, cx| {
                (d.version == version).then(|| {
                    let (texto, ruta, cwd) = (d.texto(cx), d.ruta.clone(), d.cwd.clone());
                    cx.background_executor()
                        .en_fondo(async move { Contenido::nuevo(&texto, &ruta, &cwd) })
                })
            });
            let Ok(Some(tarea)) = tarea else { return };
            let c = tarea.await;
            este.update(cx, |d, cx| {
                if d.version == version {
                    d.interpretada = version;
                    d.poner_contenido(Arc::new(c), cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn validar(&mut self, cx: &mut Context<Self>) {
        if self.lenguaje != Lenguaje::Json || self.editor.is_none() {
            return;
        }
        let version = self.version;
        cx.spawn(async move |este, cx| {
            cx.background_executor().timer(PAUSA).await;
            let tarea = este.update(cx, |d, cx| {
                (d.version == version).then(|| {
                    let (texto, libre) = (d.texto(cx), edicion::con_comentarios(&d.ruta));
                    cx.background_executor()
                        .en_fondo(async move { edicion::validar_json(&texto, libre) })
                })
            });
            let Ok(Some(tarea)) = tarea else { return };
            let r = tarea.await;
            este.update(cx, |d, cx| {
                if d.version == version {
                    d.poner_error(r.err(), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn poner_error(&mut self, e: Option<ErrorJson>, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |x, cx| {
                let texto = x.text().clone();
                let marca = e.as_ref().map(|e| {
                    let ini = texto.offset_to_position(e.en);
                    let fin = texto.offset_to_position((e.en + 1).min(texto.len()).max(e.en));
                    Diagnostic::new(ini..fin, e.mensaje.clone())
                        .with_severity(input::DiagnosticSeverity::Error)
                });
                if let Some(d) = x.diagnostics_mut() {
                    d.reset(&texto);
                    d.extend(marca);
                }
                cx.notify();
            });
        }
        self.error_json = e;
        self.marcar_carril(cx);
        cx.notify();
    }

    /// Las coincidencias de la búsqueda y el error, en la barra del editor.
    fn marcar_carril(&self, cx: &mut Context<Self>) {
        let (Some(e), Some(regla)) = (&self.editor, &self.regla) else {
            return;
        };
        let t = *cx.global::<Tema>();
        let marca = |r: Range<usize>, c: Rgba| {
            OverviewRulerDecoration::new(r)
                .with_lane(OverviewRulerLane::Full)
                .with_color(c.into())
        };
        let hallazgos = match self.busqueda {
            Some(_) => e.read(cx).search_session().matcher.matched_ranges(),
            None => Rc::default(),
        };
        // Con miles no se distinguen: basta una muestra repartida.
        let cada = hallazgos.len() / MAX_MARCAS + 1;
        let mut v: Vec<_> = (hallazgos.iter().step_by(cada))
            .map(|r| marca(r.clone(), t.espera))
            .collect();
        v.extend(self.error_json.as_ref().map(|e| marca(e.en..e.en, t.error)));
        regla.set(v, cx);
    }

    fn formatear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.solo_lectura || self.guardado.is_none() {
            return;
        }
        if self.modo == Modo::Lectura {
            self.cambiar_modo(Modo::Edicion, window, cx);
            self.asegurar_editor(window, cx);
        }
        let viejo = self.texto(cx);
        let nuevo = match self.lenguaje {
            Lenguaje::Json => {
                match edicion::formatear_json(&viejo, edicion::con_comentarios(&self.ruta)) {
                    Ok(s) => s,
                    Err(e) => {
                        let linea = viejo[..e.en].matches('\n').count() + 1;
                        self.avisar(
                            format!(
                                "No se formatea un JSON con errores. Línea {linea}: {}",
                                e.mensaje
                            ),
                            cx,
                        );
                        return self.poner_error(Some(e), cx);
                    }
                }
            }
            l => edicion::limpiar_finales(&viejo, l == Lenguaje::Markdown),
        };
        self.aviso = None;
        let Some(e) = self.editor.clone() else { return };
        let antes = e.read(cx).cursor_position();
        if poner_texto(&e, &nuevo, window, cx) {
            e.update(cx, |e, cx| e.set_cursor_position(antes, window, cx));
        }
        cx.notify();
    }

    fn cambiar_modo(&mut self, modo: Modo, window: &mut Window, cx: &mut Context<Self>) {
        if self.lenguaje != Lenguaje::Markdown || self.modo == modo {
            return;
        }
        let con_foco = self.foco.contains_focused(window, cx);
        self.modo = modo;
        self.diferencias = None;
        Textos::de(cx).soltar_seleccion();
        self.asegurar_editor(window, cx);
        if modo != Modo::Edicion {
            self.interpretar_luego(Duration::ZERO, cx);
            self.bloques.remeasure();
        }
        if modo == Modo::Lectura
            && let Some(b) = &mut self.busqueda
        {
            b.reemplazo = None;
        }
        if con_foco && self.busqueda.is_none() {
            self.enfocar(window, cx);
        }
        self.buscar(false, cx);
        cx.notify();
    }

    pub fn orden(&mut self, o: Edicion, window: &mut Window, cx: &mut Context<Self>) {
        match o {
            Edicion::Guardar => self.guardar(cx).detach(),
            Edicion::Formatear => self.formatear(window, cx),
            Edicion::Reemplazar => self.abrir_busqueda(true, window, cx),
            Edicion::Siguiente => self.mover_busqueda(1, cx),
            Edicion::Anterior => self.mover_busqueda(-1, cx),
            Edicion::IrALinea => self.pedir_linea(window, cx),
            Edicion::Editar => {
                let m = match self.modo {
                    Modo::Lectura => Modo::Edicion,
                    _ => Modo::Lectura,
                };
                self.cambiar_modo(m, window, cx);
                self.enfocar(window, cx);
            }
            Edicion::Dividir => {
                let m = match self.modo {
                    Modo::Dividido => Modo::Edicion,
                    _ => Modo::Dividido,
                };
                self.cambiar_modo(m, window, cx);
                self.enfocar(window, cx);
            }
            Edicion::Plegar | Edicion::Desplegar => {
                if let Some(e) = &self.editor {
                    e.update(cx, |e, cx| match o {
                        Edicion::Plegar => e.fold_all(cx),
                        _ => e.unfold_all(cx),
                    });
                }
            }
            o => {
                let (Some(a), Some(_), true) =
                    (o.accion(), &self.editor, self.modo != Modo::Lectura)
                else {
                    return;
                };
                self.enfocar(window, cx);
                window.dispatch_action(a, cx);
            }
        }
    }

    // ---------------------------------------------------------- lectura

    /// Solo se cambian las filas distintas: lo que se estaba leyendo no se mueve.
    fn poner_contenido(&mut self, c: Arc<Contenido>, cx: &mut Context<Self>) {
        let vacio = Arc::default();
        let antes = self.contenido.as_ref().unwrap_or(&vacio);
        let (n, m) = (antes.filas.len(), c.filas.len());
        let (iguales, despues) = comunes(n, m, |i, j| {
            let (a, b) = (&antes.filas[i], &c.filas[j]);
            a.trozo == b.trozo
                && a.imagenes == b.imagenes
                && antes.bloques[a.bloque] == c.bloques[b.bloque]
        });
        let l = &self.bloques;
        let estaba = l.logical_scroll_top();
        l.splice(iguales..n - despues, m - despues - iguales);
        // `splice` deja arriba del todo lo que se veía si es lo que cambió.
        if m > 0 && (iguales..n - despues).contains(&estaba.item_ix) {
            l.scroll_to(ListOffset {
                item_ix: estaba.item_ix.min(m - 1),
                ..estaba
            });
        }
        Textos::de(cx).cambiaron(DOCUMENTO, iguales);
        *self.carril.pesos() = c.pesos.clone();
        self.contenido = Some(c);
        if self.modo == Modo::Lectura {
            self.buscar(false, cx);
        }
    }

    /// `linea` y `columna`, desde 1.
    pub fn ir_a_linea(&mut self, linea: u32, columna: u32, cx: &mut Context<Self>) {
        let Some(e) = &self.editor else {
            self.ir_a = Some(linea);
            return;
        };
        e.update(cx, |e, cx| {
            let n = e.text().lines_len() as u32;
            let p = Position::new(linea.clamp(1, n.max(1)) - 1, columna.max(1) - 1);
            e.unfold_at(p, cx);
            let o = e.text().position_to_offset(&p);
            e.set_selected_range(o..o, cx);
        });
        cx.notify();
    }

    fn pedir_linea(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_none() || self.modo == Modo::Lectura {
            return;
        }
        let campo = cx.new(|cx| Campo::de_una_linea("Línea, o línea:columna", cx));
        cx.subscribe_in(&campo, window, |d, campo, e, window, cx| {
            if !matches!(e, EventoCampo::Enviar) {
                return;
            }
            let texto = campo.read(cx).texto().to_owned();
            let mut n = texto
                .split([':', ','])
                .map(|x| x.trim().parse::<u32>().ok());
            if let Some(Some(l)) = n.next() {
                d.ir_a_linea(l, n.next().flatten().unwrap_or(1), cx);
            }
            d.ir = None;
            d.enfocar(window, cx);
            cx.notify();
        })
        .detach();
        window.focus(&campo.focus_handle(cx), cx);
        self.ir = Some(campo);
        cx.notify();
    }

    fn ir_a_fila(&mut self, fila: usize, cx: &mut Context<Self>) {
        self.bloques.scroll_to(ListOffset {
            item_ix: fila,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    pub fn ir_a_seccion(&mut self, ancla: &str, cx: &mut Context<Self>) {
        let ancla = ancla.to_lowercase();
        let fila = self.contenido.as_ref().and_then(|c| {
            let t = c.titulos.iter().find(|t| t.ancla == ancla)?;
            Some(t.fila)
        });
        if let Some(f) = fila {
            self.ir_a_fila(f, cx);
        }
    }

    pub fn copiar(&self, cx: &mut Context<Self>) {
        let Some(c) = &self.contenido else { return };
        let n = c.filas.len();
        let fila = |i| if i < n { c.textos(i) } else { Vec::new() };
        if let Some(s) = Textos::de(cx).texto_de(DOCUMENTO, fila) {
            copiar("seleccion", s, cx);
        }
    }

    pub fn seleccionar_todo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = &self.contenido else { return };
        Textos::de(cx).seleccionar_zona(DOCUMENTO, c.filas.len());
        window.focus(&self.foco, cx);
        cx.notify();
    }

    fn pulsar(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.foco, cx);
        if !Textos::de(cx).pulsar(DOCUMENTO, e.position, e.click_count, e.modifiers.shift) {
            return;
        }
        cx.notify();
        cx.spawn_in(window, async move |este, cx| {
            loop {
                cx.background_executor().timer(texto_sel::LATIDO).await;
                let sigue = este.update_in(cx, |d, window, cx| d.seguir_arrastre(window, cx));
                if !sigue.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Con el puntero fuera del documento, avanza solo.
    fn seguir_arrastre(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let textos = Textos::de(cx);
        if !textos.arrastrando() {
            return false;
        }
        let en = window.mouse_position();
        let v = self.bloques.viewport_bounds();
        let paso = if en.y < v.top() {
            en.y - v.top()
        } else {
            (en.y - v.bottom()).max(px(0.))
        };
        if paso != px(0.) && v.size.height > px(0.) {
            self.bloques
                .scroll_by((paso * 0.4).clamp(px(-60.), px(60.)));
            textos.mover(en);
            cx.notify();
        }
        true
    }

    /// En el editor las maneja su motor.
    fn tecla(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.foco.is_focused(window) || e.keystroke.modifiers.modified() {
            return;
        }
        let pagina = self.bloques.viewport_bounds().size.height - px(40.);
        if e.keystroke.key == "space" {
            barra::avanzar(&self.bloques, pagina, window);
            return cx.stop_propagation();
        }
        let d = match e.keystroke.key.as_str() {
            "up" => px(-40.),
            "down" => px(40.),
            "home" => return self.saltar(Orden::IrAlPrincipio, window, cx),
            "end" => return self.saltar(Orden::IrAlFinal, window, cx),
            _ => return,
        };
        self.bloques.scroll_by(d);
        cx.notify();
        cx.stop_propagation();
    }

    /// Con el foco en el texto del editor lo hace su motor.
    fn saltar(&mut self, o: Orden, window: &mut Window, cx: &mut Context<Self>) {
        if let (Modo::Edicion, Some(e)) = (self.modo, &self.editor) {
            return e.update(cx, |e, cx| {
                let pagina = f64::from(f32::from(window.viewport_size().height)) * 0.7;
                match o {
                    Orden::IrAlPrincipio => e.set_scroll_y_f64(0., cx),
                    Orden::IrAlFinal => e.set_scroll_y_f64(-e.content_height_f64(), cx),
                    Orden::PaginaArriba => e.scroll_by_y_f64(pagina, cx),
                    _ => e.scroll_by_y_f64(-pagina, cx),
                }
            });
        }
        match o {
            Orden::IrAlPrincipio => self.bloques.scroll_to(ListOffset::default()),
            Orden::IrAlFinal => self.bloques.scroll_to_end(),
            Orden::PaginaArriba => barra::pagina(&self.bloques, -1., window),
            _ => barra::pagina(&self.bloques, 1., window),
        }
        cx.notify();
    }

    // --------------------------------------------------------------- búsqueda

    pub fn abrir_busqueda(
        &mut self,
        reemplazar: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reemplazar = reemplazar && !self.solo_lectura;
        if reemplazar && self.modo == Modo::Lectura {
            self.cambiar_modo(Modo::Edicion, window, cx);
        }
        let elegido = (self.editor.as_ref())
            .filter(|_| self.modo != Modo::Lectura)
            .map(|e| e.read(cx).selected_value().to_string())
            .filter(|s| !s.is_empty() && !s.contains('\n'));
        if self.busqueda.is_none() {
            let campo = cx.new(|cx| Campo::de_una_linea("Buscar en este documento", cx));
            campo.update(cx, |c, _| c.con_lista(true));
            cx.subscribe(&campo, |d, _, e, cx| match e {
                EventoCampo::Cambio => d.buscar(true, cx),
                EventoCampo::Mover(n) => d.mover_busqueda(*n, cx),
                EventoCampo::Elegir => d.mover_busqueda(1, cx),
                _ => {}
            })
            .detach();
            self.busqueda = Some(Busqueda {
                campo,
                reemplazo: None,
                opciones: Opciones::default(),
                hallazgos: Rc::default(),
                marcas: Rc::default(),
                actual: 0,
                vez: 0,
            });
        }
        if reemplazar
            && self
                .busqueda
                .as_ref()
                .is_some_and(|b| b.reemplazo.is_none())
        {
            let campo = cx.new(|cx| Campo::de_una_linea("Reemplazar por", cx));
            cx.subscribe_in(&campo, window, |d, _, e, window, cx| {
                if matches!(e, EventoCampo::Enviar) {
                    d.reemplazar(false, window, cx);
                }
            })
            .detach();
            if let Some(b) = &mut self.busqueda {
                b.reemplazo = Some(campo);
            }
        }
        if let Some(b) = &self.busqueda {
            b.campo.update(cx, |c, cx| {
                if let Some(s) = elegido {
                    c.poner(&s, cx);
                }
                c.seleccionar_todo(cx)
            });
            window.focus(&b.campo.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Cierra lo que haya abierto encima del texto. Devuelve si había algo.
    pub fn escapar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let habia = self.menu.take().is_some()
            || self.ir.take().is_some()
            || self.busqueda.take().is_some()
            || self.diferencias.take().is_some();
        if habia {
            if let Some(e) = &self.editor {
                e.update(cx, |e, cx| e.close_search(cx));
            }
            self.marcar_carril(cx);
            self.enfocar(window, cx);
            cx.notify();
        }
        habia
    }

    fn buscar(&mut self, ir: bool, cx: &mut Context<Self>) {
        let desde = self.bloques.logical_scroll_top().item_ix;
        let Some(b) = &mut self.busqueda else { return };
        b.vez += 1;
        let (vez, o) = (b.vez, b.opciones);
        let busca = b.campo.read(cx).texto().to_owned();
        if let (Some(e), true) = (&self.editor, self.modo != Modo::Lectura) {
            b.hallazgos = Rc::default();
            b.marcas = Rc::default();
            e.update(cx, |e, cx| {
                e.set_search_whole_word(o.palabra, cx);
                e.set_search_regex(o.regex, cx);
                e.set_search_query(busca, !o.mayusculas, cx);
            });
            self.marcar_carril(cx);
            if ir {
                self.revelar_hallazgo(cx);
            }
            return cx.notify();
        }
        let Some(patron) = patron(&busca, o) else {
            b.hallazgos = Rc::default();
            b.marcas = Rc::default();
            return cx.notify();
        };
        let Some(c) = self.contenido.clone() else {
            return;
        };
        let tarea = cx
            .background_executor()
            .en_fondo(async move { c.buscar(&patron) });
        cx.spawn(async move |este, cx| {
            let hallazgos = tarea.await;
            este.update(cx, |d, cx| {
                let Some(b) = d.busqueda.as_mut().filter(|b| b.vez == vez) else {
                    return;
                };
                if ir {
                    let i = hallazgos.partition_point(|h| h.0 < desde);
                    b.actual = if i < hallazgos.len() { i } else { 0 };
                }
                b.actual = b.actual.min(hallazgos.len().saturating_sub(1));
                b.hallazgos = Rc::new(hallazgos);
                d.marcar(ir, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Trae a la vista la aparición actual sin moverse de ella.
    fn revelar_hallazgo(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &self.editor else { return };
        e.update(cx, |e, cx| {
            if e.search_session().matcher.len() > 1 {
                e.next_search_match(cx);
                e.previous_search_match(cx);
            } else {
                e.next_search_match(cx);
            }
        });
    }

    fn mover_busqueda(&mut self, n: i32, cx: &mut Context<Self>) {
        cx.notify();
        if let (Some(e), true) = (&self.editor, self.modo != Modo::Lectura) {
            if self.busqueda.is_none() {
                return;
            }
            return e.update(cx, |e, cx| {
                let r = match n {
                    1.. => e.next_search_match(cx),
                    _ => e.previous_search_match(cx),
                };
                // Al cerrar la búsqueda se sigue escribiendo ahí.
                if let Some(r) = r {
                    e.set_selected_range(r, cx);
                }
            });
        }
        let Some(b) = self.busqueda.as_mut().filter(|b| !b.hallazgos.is_empty()) else {
            return;
        };
        b.actual = (b.actual as i32 + n).rem_euclid(b.hallazgos.len() as i32) as usize;
        self.marcar(true, cx);
    }

    fn reemplazar(&mut self, todos: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(e), Some(con)) = (
            self.editor.clone(),
            (self.busqueda.as_ref())
                .and_then(|b| Some(b.reemplazo.as_ref()?.read(cx).texto().to_owned())),
        ) else {
            return;
        };
        e.update(cx, |e, cx| {
            if todos {
                e.replace_all_search_matches(&con, window, cx);
            } else {
                e.replace_current_search_match(&con, window, cx);
            }
        });
        cx.notify();
    }

    fn opcion(&mut self, f: impl FnOnce(&mut Opciones), cx: &mut Context<Self>) {
        if let Some(b) = &mut self.busqueda {
            f(&mut b.opciones);
        }
        self.buscar(true, cx);
    }

    /// Posición y total; `None` si la expresión no es válida.
    fn cuenta(&self, cx: &App) -> Option<(usize, usize)> {
        let b = self.busqueda.as_ref()?;
        match &self.editor {
            Some(e) if self.modo != Modo::Lectura => {
                let m = &e.read(cx).search_session().matcher;
                (!m.is_invalid()).then(|| (m.current().unwrap_or(0) + 1, m.len()))
            }
            _ => {
                let busca = b.campo.read(cx).texto();
                let mal = !busca.trim().is_empty() && patron(busca, b.opciones).is_none();
                (!mal).then(|| (b.actual + 1, b.hallazgos.len()))
            }
        }
    }

    fn marcar(&mut self, ir: bool, cx: &mut Context<Self>) {
        cx.notify();
        let Some(b) = &mut self.busqueda else { return };
        let mut de: HashMap<_, Vec<_>> = HashMap::new();
        for (f, n, r) in b.hallazgos.iter() {
            de.entry((DOCUMENTO + f, *n)).or_default().push(r.clone());
        }
        let actual = b.hallazgos.get(b.actual).cloned();
        b.marcas = Rc::new(Hallazgos {
            de,
            actual: actual.clone().map(|(f, n, r)| (DOCUMENTO + f, n, r)),
        });
        if let (true, Some((f, n, r))) = (ir, actual) {
            let bajo = (self.contenido.as_ref()).map_or(0., |c| c.bajada(f, n, r.start));
            revelar(&self.bloques, f, px(bajo));
        }
    }

    // ---------------------------------------------------------------- pintado

    fn fila(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(c) = self.contenido.clone().filter(|c| i < c.filas.len()) else {
            return Empty.into_any_element();
        };
        let t = *cx.global::<Tema>();
        let este = cx.weak_entity();
        let sitio = Sitio {
            deck: &self.deck,
            documento: Some(&este),
        };
        texto_sel::empezar(DOCUMENTO + i, cx);
        let r = fila_lectura(&c, i, &sitio, &t, cx).into_any_element();
        texto_sel::acabar(cx);
        r
    }

    fn barra(&self, t: &Tema, cx: &mut Context<Self>) -> Div {
        let lectura = self.modo != Modo::Edicion;
        let editor = self.modo != Modo::Lectura;
        let hay_indice = self
            .contenido
            .as_ref()
            .is_some_and(|c| !c.titulos.is_empty());
        let este = cx.weak_entity();
        div()
            .flex_none()
            .h(px(38.))
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(12.))
            .border_b_1()
            .border_color(t.borde_suave)
            .when(self.lenguaje == Lenguaje::Markdown, |d| {
                d.child(segmentos(
                    "doc-modo",
                    &[
                        (Modo::Lectura, "Leer"),
                        (
                            Modo::Edicion,
                            if self.solo_lectura {
                                "Fuente"
                            } else {
                                "Editar"
                            },
                        ),
                        (Modo::Dividido, "Dividir"),
                    ],
                    self.modo,
                    t,
                    move |m, w, cx| {
                        este.update(cx, |d, cx| d.cambiar_modo(m, w, cx)).ok();
                    },
                ))
            })
            .when(lectura && hay_indice, |d| {
                d.child(
                    conmutador("doc-indice", "Índice", self.indice, t).on_click(cx.listener(
                        |d, _, _, cx| {
                            d.indice = !d.indice;
                            d.bloques.remeasure();
                            cx.notify();
                        },
                    )),
                )
            })
            .when(editor, |d| {
                d.child(
                    conmutador("doc-numeros", "Números", self.numeros, t)
                        .tooltip(pista_de("Números de línea"))
                        .on_click(cx.listener(|d, _, w, cx| {
                            d.numeros = !d.numeros;
                            let si = d.numeros;
                            if let Some(e) = &d.editor {
                                e.update(cx, |e, cx| e.set_line_number(si, w, cx));
                            }
                            cx.notify();
                        })),
                )
                .child(
                    conmutador("doc-ajuste", "Ajustar", self.ajuste, t)
                        .tooltip(pista_de("Partir las líneas que no caben"))
                        .on_click(cx.listener(|d, _, w, cx| {
                            d.ajuste = !d.ajuste;
                            let si = d.ajuste;
                            if let Some(e) = &d.editor {
                                e.update(cx, |e, cx| e.set_soft_wrap(si, w, cx));
                            }
                            cx.notify();
                        })),
                )
                .when(!self.solo_lectura, |d| {
                    d.child(
                        conmutador("doc-formatear", "Formatear", false, t)
                            .tooltip(pista_de("Formatear (Mayús Alt F)"))
                            .on_click(cx.listener(|d, _, w, cx| d.formatear(w, cx))),
                    )
                })
            })
            .child(div().flex_1())
            .when(self.modificado, |d| {
                d.child(
                    boton_primario("doc-guardar", "Guardar", 26., t)
                        .tooltip(pista_de("Guardar (Ctrl S)"))
                        .on_click(cx.listener(|d, _, _, cx| d.guardar(cx).detach())),
                )
            })
            .child(
                boton_icono("doc-buscar", "ui/buscar.svg", 13., "Buscar (Ctrl F)", t)
                    .on_click(cx.listener(|d, _, w, cx| d.abrir_busqueda(false, w, cx))),
            )
    }

    /// Una franja por cada cosa que hay que saber antes de seguir.
    fn franjas(&self, t: &Tema, cx: &mut Context<Self>) -> Vec<Div> {
        let franja = |texto: String, fondo: Rgba, borde: Rgba| {
            div()
                .flex_none()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .py(px(6.))
                .bg(fondo)
                .border_b_1()
                .border_color(borde)
                .child(div().flex_1().min_w(px(160.)).child(texto))
        };
        let mut r = Vec::new();
        if self.conflicto.is_some() {
            let viendo = self.diferencias.is_some();
            r.push(
                franja(
                    "El archivo cambió en disco".into(),
                    t.espera_suave,
                    t.espera_borde,
                )
                .child(
                    boton_secundario("doc-recargar", "Recargar", 26., t)
                        .tooltip(pista_de("Perder tus cambios y quedarte con lo del disco"))
                        .on_click(cx.listener(|d, _, w, cx| d.recargar(w, cx))),
                )
                .child(
                    boton_secundario("doc-mantener", "Mantener el mío", 26., t)
                        .tooltip(pista_de("Al guardar se sustituirá lo del disco"))
                        .on_click(cx.listener(|d, _, _, cx| d.mantener(cx))),
                )
                .child(
                    boton_secundario(
                        "doc-diferencias",
                        if viendo {
                            "Volver al texto"
                        } else {
                            "Ver diferencias"
                        },
                        26.,
                        t,
                    )
                    .on_click(cx.listener(|d, _, _, cx| d.ver_diferencias(cx))),
                ),
            );
        }
        if let Some(a) = &self.aviso {
            r.push(franja(a.clone(), t.error_suave, t.borde).child(
                boton_icono("doc-aviso", "ui/cerrar.svg", 9., "Descartar", t).on_click(
                    cx.listener(|d, _, _, cx| {
                        d.aviso = None;
                        cx.notify();
                    }),
                ),
            ));
        }
        if self.falta {
            let m = if self.modificado {
                "Ya no está en el disco: al guardar se vuelve a crear"
            } else {
                "Ya no está en el disco: se ve lo último que se leyó"
            };
            r.push(franja(m.into(), t.espera_suave, t.espera_borde));
        }
        if self.solo_lectura && self.fallo.is_none() && self.guardado.is_some() {
            let m = if edicion::protegido(&self.ruta) {
                "Solo lectura: son datos que Claude Deck escribe por su cuenta"
            } else {
                "Solo lectura: ocupa más de 20 MB"
            };
            r.push(franja(m.into(), t.panel, t.borde_suave));
        }
        r
    }

    fn barra_busqueda(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let b = self.busqueda.as_ref()?;
        let vacia = b.campo.read(cx).texto().trim().is_empty();
        let cuenta = match self.cuenta(cx) {
            _ if vacia => String::new(),
            None => "La expresión no es válida".into(),
            Some((_, 0)) => "Sin resultados".into(),
            Some((i, MAX_HALLAZGOS)) if self.modo == Modo::Lectura => {
                format!("{i} de más de {MAX_HALLAZGOS}")
            }
            Some((i, n)) => format!("{i} de {n}"),
        };
        let o = b.opciones;
        let fila = || div().flex().items_center().gap(px(4.));
        let buscar = fila()
            .child(div().flex_1().min_w_0().child(b.campo.clone()))
            .child(
                div()
                    .flex_none()
                    .px(px(4.))
                    .text_size(px(texto::META.0))
                    .text_color(t.texto_2)
                    .child(cuenta),
            )
            .child(
                conmutador("busca-mayus", "Aa", o.mayusculas, t)
                    .tooltip(pista_de("Distinguir mayúsculas y minúsculas"))
                    .on_click(
                        cx.listener(|d, _, _, cx| d.opcion(|o| o.mayusculas = !o.mayusculas, cx)),
                    ),
            )
            .child(
                conmutador("busca-palabra", "ab", o.palabra, t)
                    .tooltip(pista_de("Solo la palabra completa"))
                    .on_click(cx.listener(|d, _, _, cx| d.opcion(|o| o.palabra = !o.palabra, cx))),
            )
            .child(
                conmutador("busca-regex", ".*", o.regex, t)
                    .tooltip(pista_de("Expresión regular"))
                    .on_click(cx.listener(|d, _, _, cx| d.opcion(|o| o.regex = !o.regex, cx))),
            )
            .child(
                boton_icono(
                    "doc-antes",
                    "ui/arriba.svg",
                    10.,
                    "Anterior (Mayús Enter)",
                    t,
                )
                .on_click(cx.listener(|d, _, _, cx| d.mover_busqueda(-1, cx))),
            )
            .child(
                boton_icono("doc-luego", "ui/abajo.svg", 10., "Siguiente (Enter)", t)
                    .on_click(cx.listener(|d, _, _, cx| d.mover_busqueda(1, cx))),
            )
            .child(
                boton_icono("doc-cierra", "ui/cerrar.svg", 9., "Cerrar (Esc)", t).on_click(
                    cx.listener(|d, _, w, cx| {
                        d.escapar(w, cx);
                    }),
                ),
            );
        let reemplazar = b.reemplazo.clone().map(|c| {
            fila()
                .pt(px(6.))
                .border_t_1()
                .border_color(t.borde_suave)
                .child(div().flex_1().min_w_0().child(c))
                .child(
                    boton_secundario("doc-reemplaza", "Reemplazar", 24., t)
                        .on_click(cx.listener(|d, _, w, cx| d.reemplazar(false, w, cx))),
                )
                .child(
                    boton_secundario("doc-reemplaza-todo", "Todo", 24., t)
                        .on_click(cx.listener(|d, _, w, cx| d.reemplazar(true, w, cx))),
                )
        });
        Some(
            caja_flotante(t)
                .key_context("BuscaDocumento")
                .child(buscar)
                .children(reemplazar),
        )
    }

    fn pie(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let e = self
            .editor
            .as_ref()
            .filter(|_| self.modo != Modo::Lectura)?;
        let (p, cursores, elegido) = {
            let e = e.read(cx);
            let r = e.selected_range();
            (e.cursor_position(), e.selections().len(), r.len())
        };
        let error = self.error_json.clone();
        Some(
            div()
                .flex_none()
                .h(px(24.))
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(14.))
                .border_t_1()
                .border_color(t.borde_suave)
                .bg(t.panel)
                .text_size(px(texto::ATAJO.0))
                .text_color(t.texto_2)
                .child(
                    div()
                        .id("doc-posicion")
                        .flex_none()
                        .cursor_pointer()
                        .tooltip(pista_de("Ir a una línea (Ctrl G)"))
                        .on_click(cx.listener(|d, _, w, cx| d.pedir_linea(w, cx)))
                        .child(format!("Línea {}, columna {}", p.line + 1, p.character + 1)),
                )
                .when(cursores > 1, |d| {
                    d.child(div().flex_none().child(format!("{cursores} cursores")))
                })
                .when(cursores == 1 && elegido > 0, |d| {
                    d.child(div().flex_none().child(plural(
                        elegido,
                        "byte elegido",
                        "bytes elegidos",
                    )))
                })
                .children(error.map(|x| {
                    let linea = (e.read(cx).text()).offset_to_position(x.en).line + 1;
                    div()
                        .id("doc-error")
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_color(t.error)
                        .child(format!("Línea {linea}: {}", x.mensaje))
                        .on_click(cx.listener(move |d, _, w, cx| {
                            if let Some(e) = &d.editor {
                                e.update(cx, |e, cx| e.set_selected_range(x.en..x.en, cx));
                            }
                            d.enfocar(w, cx);
                        }))
                }))
                .child(div().flex_1())
                .child(div().flex_none().child(self.formato.nombre()))
                .child(div().flex_none().child(self.lenguaje.nombre())),
        )
    }

    fn menu_editor(&self, en: Point<Pixels>, t: &Tema, cx: &mut Context<Self>) -> AnyElement {
        let hover = t.hover;
        let hay = (self.editor.as_ref()).is_some_and(|e| !e.read(cx).selected_range().is_empty());
        let opciones = [
            (
                Edicion::Cortar,
                "Cortar",
                "Ctrl X",
                hay && !self.solo_lectura,
            ),
            (Edicion::Copiar, "Copiar", "Ctrl C", hay),
            (Edicion::Pegar, "Pegar", "Ctrl V", !self.solo_lectura),
            (Edicion::Todo, "Seleccionar todo", "Ctrl A", true),
            (
                Edicion::Formatear,
                "Formatear",
                "Mayús Alt F",
                !self.solo_lectura,
            ),
        ];
        let filas = opciones
            .into_iter()
            .enumerate()
            .map(|(i, (o, nombre, tecla, puede))| {
                div()
                    .id(("doc-menu", i))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .px(px(10.))
                    .rounded(radio::CONTROL)
                    .child(nombre)
                    .child(
                        div()
                            .text_size(px(texto::ATAJO.0))
                            .text_color(t.texto_2)
                            .child(tecla),
                    )
                    .when(!puede, |d| d.text_color(t.texto_3))
                    .when(puede, |d| {
                        d.cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |d, _, w, cx| {
                                d.menu = None;
                                d.orden(o, w, cx);
                                cx.notify();
                            }))
                    })
            });
        let menu = div()
            .occlude()
            .w(px(240.))
            .p(px(4.))
            .rounded(radio::TARJETA)
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .shadow_lg()
            .children(filas)
            .on_mouse_down_out(cx.listener(|d, _, _, cx| {
                d.menu = None;
                cx.notify();
            }));
        deferred(anchored().position(en).snap_to_window().child(menu))
            .with_priority(2)
            .into_any_element()
    }

    fn indice_lateral(&self, c: &Contenido, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        let hover = t.hover;
        let menor = c.titulos.iter().map(|x| x.nivel).min().unwrap_or(1);
        let arriba = self.bloques.logical_scroll_top().item_ix;
        let aqui = c
            .titulos
            .partition_point(|x| x.fila <= arriba)
            .saturating_sub(1);
        div()
            .id("doc-secciones")
            .w(px(210.))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .border_l_1()
            .border_color(t.borde)
            .bg(t.panel)
            .py(px(10.))
            .px(px(6.))
            .text_size(px(texto::META.0))
            .line_height(px(texto::META.1))
            .children(c.titulos.iter().enumerate().map(|(i, x)| {
                let fila = x.fila;
                div()
                    .id(("seccion", i))
                    .py(px(4.))
                    .pr(px(6.))
                    .pl(px(8. + 12. * (x.nivel - menor).min(4) as f32))
                    .rounded(radio::CONTROL)
                    .cursor_pointer()
                    .text_color(if i == aqui { t.acento } else { t.texto_2 })
                    .hover(move |s| s.bg(hover))
                    .child(x.texto.clone())
                    .on_click(cx.listener(move |d, _, _, cx| d.ir_a_fila(fila, cx)))
            }))
    }

    fn con_vscode(&self, cx: &mut App) {
        self.fuera(Como::VsCode, cx);
    }

    fn fuera(&self, como: Como, cx: &mut App) {
        let r = Referencia {
            ruta: self.ruta.clone(),
            linea: None,
            columna: None,
        };
        self.deck.update(cx, |d, cx| d.abrir_ruta(r, como, cx)).ok();
    }

    fn centrado(t: &Tema) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .px(px(24.))
            .text_color(t.texto_2)
    }
}

/// Pone el texto cambiando solo lo distinto, para no perder el cursor ni lo que
/// se estaba viendo. Se puede deshacer. Devuelve si cambió algo.
fn poner_texto(e: &Entity<EditorState>, nuevo: &str, window: &mut Window, cx: &mut App) -> bool {
    let viejo = e.read(cx).text().to_string();
    let Some((r, con)) = edicion::cambio(&viejo, nuevo) else {
        return false;
    };
    e.update(cx, |e, cx| {
        let desde = e.visible_row_range().map_or(0, |v| v.start);
        let encima = e.text().offset_to_point(r.end).row < desde;
        let antes = e.text().lines_len() as f64;
        let y = e.scroll_y_f64();
        // El motor dejaría el cursor en lo cambiado.
        let fin = r.start + con.len();
        let mover = |o: usize| {
            if o >= r.end {
                o - r.end + fin
            } else {
                o.min(fin)
            }
        };
        let s = e.selected_range();
        let (s, al_reves) = (mover(s.start)..mover(s.end), e.is_selection_reversed());
        e.replace_ranges([(r, con)], window, cx);
        e.set_selected_range_with_direction(s, al_reves, cx);
        let y = match (encima, e.line_height()) {
            (true, Some(alto)) => y - (e.text().lines_len() as f64 - antes) * f64::from(alto),
            _ => y,
        };
        e.set_scroll_y_f64(y.min(0.), cx);
    });
    true
}

fn conmutador(id: &'static str, nombre: &'static str, activo: bool, t: &Tema) -> Stateful<Div> {
    let hover = t.hover;
    div()
        .id(id)
        .h(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .px(px(8.))
        .rounded(radio::CONTROL)
        .cursor_pointer()
        .text_size(px(texto::META.0))
        .text_color(if activo { t.acento } else { t.texto_2 })
        .when(activo, |d| d.bg(t.acento_suave))
        .hover(move |s| s.bg(hover))
        .child(nombre)
}

fn caja_flotante(t: &Tema) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(6.))
        .mx(px(12.))
        .mt(px(8.))
        .pl(px(12.))
        .pr(px(6.))
        .py(px(5.))
        .rounded(radio::TARJETA)
        .border_1()
        .border_color(t.borde_fuerte)
        .bg(t.superficie)
}

/// `scroll_to_reveal_item` cuenta con que se hayan medido todas las filas.
fn revelar(l: &ListState, fila: usize, bajo: Pixels) {
    let v = l.viewport_bounds();
    let visto = l.bounds_for_item(fila).is_some_and(|b| {
        let y = b.top() + bajo;
        y >= v.top() && y + px(60.) <= v.bottom()
    });
    if !visto {
        l.scroll_to(ListOffset {
            item_ix: fila,
            offset_in_item: (bajo - px(60.)).max(px(0.)),
        });
    }
}

fn fila_lectura(c: &Contenido, i: usize, sitio: &Sitio, t: &Tema, cx: &App) -> Div {
    let f = &c.filas[i];
    let seguido = f.trozo.as_ref().is_some_and(|x| !x.primero);
    div().w_full().flex().justify_center().px(px(28.)).child(
        markdown::lectura()
            .max_w(px(ANCHO_LECTURA))
            .when(!seguido, |d| d.pt(px(markdown::SEPARACION)))
            .when(i == 0, |d| d.pt(px(20.)))
            .when(i + 1 == c.filas.len(), |d| d.pb(px(60.)))
            .when(!f.solo_imagen, |d| {
                d.child(markdown::bloque(
                    "doc",
                    &c.bloques,
                    f.bloque,
                    f.trozo.as_ref(),
                    sitio,
                    t,
                    cx,
                ))
            })
            .children(f.imagenes.iter().map(|r| {
                div().flex().child(
                    img(r.clone())
                        .max_w_full()
                        .max_h(px(480.))
                        .object_fit(ObjectFit::ScaleDown),
                )
            })),
    )
}

impl Render for Documento {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Tema>();
        self.ventana = Some(window.window_handle());
        if self.guardado.is_none() && self.fallo.is_none() {
            self.leer(cx);
        }
        self.asegurar_editor(window, cx);
        Textos::de(cx).poner_hallazgos(
            (self.busqueda.as_ref())
                .filter(|_| self.modo == Modo::Lectura)
                .map(|b| b.marcas.clone()),
        );
        let cuerpo = if let Some(f) = &self.fallo {
            let (titulo, detalle) = f.mensaje();
            Self::centrado(&t)
                .child(
                    div()
                        .text_color(t.texto)
                        .text_size(px(texto::TITULO_2.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(titulo),
                )
                .child(div().text_center().child(detalle))
                .child(
                    boton_primario("doc-fallo", "Abrir con VS Code", 30., &t)
                        .on_click(cx.listener(|d, _, _, cx| d.con_vscode(cx))),
                )
        } else if let Some(l) = self.diferencias.clone() {
            div()
                .size_full()
                .p(px(12.))
                .child(bloque_diff("doc-diff", l, &t).size_full())
        } else if self.guardado.is_none() {
            Self::centrado(&t).child("Leyendo el documento…")
        } else {
            let editor = (self.editor.clone())
                .filter(|_| self.modo != Modo::Lectura)
                .map(|e| self.zona_editor(&e, &t, cx));
            let lectura = (self.modo != Modo::Edicion).then(|| self.zona_lectura(&t, cx));
            div().size_full().flex().children(editor).children(lectura)
        };
        div()
            .track_focus(&self.foco)
            .key_context("Documento")
            .on_action(cx.listener(|d, _: &campo::Copiar, _, cx| d.copiar(cx)))
            .on_action(
                cx.listener(|d, _: &campo::SeleccionarTodo, w, cx| d.seleccionar_todo(w, cx)),
            )
            .on_action(cx.listener(|d, e: &Ejecutar, w, cx| match e.0 {
                Orden::Editor(o) => d.orden(o, w, cx),
                Orden::IrAlPrincipio
                | Orden::IrAlFinal
                | Orden::PaginaArriba
                | Orden::PaginaAbajo => d.saltar(e.0, w, cx),
                _ => cx.propagate(),
            }))
            // Sin forma de comentar, el atajo no debe llegar a la ventana.
            .on_action(|_: &input::ToggleComments, _, _| {})
            .on_key_down(cx.listener(Self::tecla))
            .size_full()
            .flex()
            .flex_col()
            .bg(t.superficie)
            .child(self.barra(&t, cx))
            .children(self.franjas(&t, cx))
            .children(self.barra_busqueda(&t, cx))
            .children(self.ir.clone().map(|c| caja_flotante(&t).child(c)))
            .child(div().flex_1().min_h_0().child(cuerpo))
            .children(self.pie(&t, cx))
            .children(self.menu.map(|en| self.menu_editor(en, &t, cx)))
    }
}

impl Documento {
    fn zona_editor(&self, e: &Entity<EditorState>, t: &Tema, cx: &mut Context<Self>) -> Div {
        let solo = self.solo_lectura;
        e.update(cx, |e, cx| {
            e.set_editor_style(edicion::estilo(t));
            if e.is_editable() == solo {
                e.set_readonly(solo, cx);
            }
        });
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .py(px(6.))
            .pl(px(8.))
            .font_family(fuente::CODIGO)
            .text_size(px(texto::CODIGO.0))
            .line_height(px(ALTO_LINEA))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|d, e: &MouseDownEvent, _, cx| {
                    d.menu = Some(e.position);
                    cx.notify();
                }),
            )
            .child(Editor::new(e))
    }

    fn zona_lectura(&self, t: &Tema, cx: &mut Context<Self>) -> Div {
        let c = self.contenido.clone().unwrap_or_default();
        let lista = if c.filas.is_empty() {
            Self::centrado(t)
                .child("El documento está vacío")
                .into_any_element()
        } else {
            list(
                self.bloques.clone(),
                cx.processor(|d: &mut Self, i: usize, _, cx| d.fila(i, cx)),
            )
            .size_full()
            .into_any_element()
        };
        let marcas = match &self.busqueda {
            Some(b) if self.modo == Modo::Lectura => (b.hallazgos.iter())
                .map(|h| (c.pesos.marca(h.0), t.espera.into()))
                .collect(),
            _ => Vec::new(),
        };
        let indice = self
            .indice
            .then(|| self.indice_lateral(&c, t, cx).con_barra());
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .when(self.modo == Modo::Dividido, |d| {
                d.border_l_1().border_color(t.borde)
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|d, e, w, cx| d.pulsar(e, w, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|d, e: &MouseDownEvent, _, cx| {
                            d.deck
                                .update(cx, |x, cx| x.menu_de_texto(DOCUMENTO, e.position, cx))
                                .ok();
                        }),
                    )
                    .child(con_barra("barra-doc", self.carril.clone(), lista).marcas(marcas)),
            )
            .children(indice)
    }
}

pub fn atajos(cx: &App) -> Vec<KeyBinding> {
    let c = Some("Documento && !Campo");
    let mut r = vec![
        KeyBinding::new("ctrl-c", campo::Copiar, c),
        KeyBinding::new("ctrl-a", campo::SeleccionarTodo, c),
        KeyBinding::new(
            "shift-enter",
            Ejecutar(Orden::Editor(Edicion::Anterior)),
            Some("BuscaDocumento > Campo"),
        ),
        // Las de la ventana con las mismas teclas se registran antes y
        // ganarían a las del motor.
        KeyBinding::new("escape", input::Escape, Some(EN_EDITOR)),
        KeyBinding::new("ctrl-end", input::MoveToEnd, Some(EN_EDITOR)),
        KeyBinding::new("ctrl-home", input::MoveToStart, Some(EN_EDITOR)),
        KeyBinding::new("pageup", input::MovePageUp, Some(EN_EDITOR)),
        KeyBinding::new("pagedown", input::MovePageDown, Some(EN_EDITOR)),
    ];
    r.extend(crate::ordenes::atajos_del_editor(cx));
    r
}

pub const EN_EDITOR: &str = "Documento > Input";

// ---------------------------------------------------------------- pestañas

/// Nombres para los chips; si dos coinciden, con su carpeta.
fn nombres(rutas: &[&Path]) -> Vec<String> {
    let nombre = |r: &Path| {
        r.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    rutas
        .iter()
        .map(|r| {
            let n = nombre(r);
            let repetido = rutas.iter().filter(|x| nombre(x) == n).count() > 1;
            match r.parent().and_then(Path::file_name) {
                Some(c) if repetido => format!("{}\\{n}", c.to_string_lossy()),
                _ => n,
            }
        })
        .collect()
}

fn misma(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Dónde queda `ruta` entre los abiertos y cuál hay que cerrar para que quepa.
fn colocar(abiertos: &[PathBuf], ruta: &Path) -> (usize, bool) {
    match abiertos.iter().position(|r| misma(r, ruta)) {
        Some(i) => (i, false),
        None if abiertos.len() >= MAX_ABIERTOS => (MAX_ABIERTOS - 1, true),
        None => (abiertos.len(), false),
    }
}

/// Pregunta qué hacer con los cambios sin guardar. Devuelve si se puede seguir
/// con lo que se iba a cerrar.
fn confirmar(
    cambiados: Vec<Entity<Documento>>,
    window: &mut Window,
    cx: &mut App,
) -> Task<Result<bool, String>> {
    let titulo = match &cambiados[..] {
        [d] => format!("¿Guardar los cambios de «{}»?", d.read(cx).nombre()),
        v => format!("¿Guardar los cambios de {} documentos?", v.len()),
    };
    let nombres: Vec<_> = cambiados.iter().map(|d| d.read(cx).nombre()).collect();
    let detalle = match nombres.len() {
        1 => "Si no los guardas, se pierden.".to_owned(),
        _ => format!("{}\n\nSi no los guardas, se pierden.", nombres.join("\n")),
    };
    let respuesta = window.prompt(
        PromptLevel::Warning,
        &titulo,
        Some(&detalle),
        &[
            PromptButton::ok("Guardar"),
            PromptButton::new("No guardar"),
            PromptButton::cancel("Cancelar"),
        ],
        cx,
    );
    cx.spawn(async move |cx| {
        match respuesta.await {
            Ok(0) => {}
            Ok(1) => return Ok(true),
            _ => return Ok(false),
        }
        for d in cambiados {
            d.update(cx, |d, cx| d.guardar(cx)).await?;
        }
        Ok(true)
    })
}

impl Pestana {
    pub fn documento_activo(&self) -> Option<Entity<Documento>> {
        self.documentos.get(self.documento?).cloned()
    }

    /// Las de terminal no tienen el panel de la derecha.
    pub fn tiene_visor(&self) -> bool {
        self.modo_pestana == deck_store::ModoPestana::Agentes && self.tui.is_none()
    }
}

impl Deck {
    pub fn abrir_documento(
        &mut self,
        id: &str,
        ruta: PathBuf,
        linea: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self.pestanas.iter().position(|p| p.id == id) else {
            return;
        };
        let deck = cx.weak_entity();
        let p = &mut self.pestanas[n];
        let abiertos: Vec<PathBuf> = p
            .documentos
            .iter()
            .map(|d| d.read(cx).ruta.clone())
            .collect();
        let (i, sobra) = colocar(&abiertos, &ruta);
        if sobra {
            // Con cambios sin guardar no se cierra sin preguntar: se queda de más.
            if let Some(k) = (p.documentos.iter()).position(|d| !d.read(cx).modificado()) {
                p.documentos.remove(k);
            }
        }
        let i = if i < abiertos.len() && !sobra {
            i
        } else {
            p.documentos.len()
        };
        if i == p.documentos.len() {
            let cwd = p.cwd.clone();
            p.documentos
                .push(cx.new(|cx| Documento::nuevo(ruta, cwd, deck, cx)));
        }
        if let Some(l) = linea {
            p.documentos[i].update(cx, |d, cx| d.ir_a_linea(l, 1, cx));
        }
        self.mostrar_documento(n, i, cx);
    }

    fn mostrar_documento(&mut self, n: usize, i: usize, cx: &mut Context<Self>) {
        let p = &mut self.pestanas[n];
        p.documento = Some(i);
        if p.solo_chat {
            p.solo_chat = false;
            p.volver_a_solo_chat = true;
        }
        // El chat cambia de ancho si estaba en «Solo chat» o en «Chat amplio».
        p.lista.remeasure();
        Textos::de(cx).soltar_seleccion();
        self.guardar_disposicion_de(n, cx);
        cx.notify();
    }

    pub fn cerrar_documento(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.actual_mut().filter(|p| i < p.documentos.len()) else {
            return;
        };
        let d = p.documentos[i].clone();
        self.antes_de_cerrar(vec![d.clone()], window, cx, move |x, window, cx| {
            x.cerrar_documento_ya(&d, window, cx)
        });
    }

    fn cerrar_documento_ya(
        &mut self,
        d: &Entity<Documento>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((n, i)) = self
            .pestanas
            .iter()
            .enumerate()
            .find_map(|(n, p)| Some((n, p.documentos.iter().position(|x| x == d)?)))
        else {
            return;
        };
        let p = &mut self.pestanas[n];
        p.documentos.remove(i);
        p.documento = match p.documento {
            Some(a) if a == i => None,
            Some(a) if a > i => Some(a - 1),
            a => a,
        };
        if p.documentos.is_empty() && std::mem::take(&mut p.volver_a_solo_chat) {
            p.solo_chat = true;
        }
        p.lista.remeasure();
        Textos::de(cx).soltar_seleccion();
        if d.read(cx).foco.contains_focused(window, cx) {
            self.enfocar(window, cx);
        }
        self.guardar_disposicion_de(n, cx);
        cx.notify();
    }

    pub fn sin_guardar(&self, cx: &App) -> Vec<Entity<Documento>> {
        (self.pestanas.iter())
            .flat_map(|p| &p.documentos)
            .filter(|d| d.read(cx).modificado())
            .cloned()
            .collect()
    }

    /// Si alguno tiene cambios, pregunta qué hacer con ellos; `luego` no corre
    /// si se cancela o si no se pudieron guardar.
    pub fn antes_de_cerrar(
        &mut self,
        documentos: Vec<Entity<Documento>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        luego: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let cambiados: Vec<_> = documentos
            .into_iter()
            .filter(|d| d.read(cx).modificado())
            .collect();
        if cambiados.is_empty() {
            return luego(self, window, cx);
        }
        if std::mem::replace(&mut self.preguntando, true) {
            return;
        }
        let r = confirmar(cambiados, window, cx);
        cx.spawn_in(window, async move |este, cx| {
            let r = r.await;
            este.update_in(cx, |d, window, cx| {
                d.preguntando = false;
                match r {
                    Ok(true) => luego(d, window, cx),
                    Ok(false) => {}
                    Err(e) => {
                        d.aviso = Some(format!("No se ha cerrado. {e}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// El documento a la vista, si es quien tiene el teclado.
    pub fn documento_enfocado(&self, window: &Window, cx: &App) -> Option<Entity<Documento>> {
        self.actual()
            .filter(|p| !p.solo_chat && !self.centro)
            .and_then(Pestana::documento_activo)
            .filter(|d| d.read(cx).foco.contains_focused(window, cx))
    }

    pub fn pedir_documento(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.actual().map(|p| p.id.clone()) else {
            self.aviso = Some("Abre antes un proyecto: el documento se ve junto a su chat".into());
            return cx.notify();
        };
        let r = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Abrir documento".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(rutas))) = r.await else { return };
            let Some(ruta) = rutas.into_iter().next() else {
                return;
            };
            this.update_in(cx, |d, window, cx| {
                if tipo(&ruta).is_none() {
                    d.aviso = Some("Aquí se abren Markdown, texto, JSON, YAML, TOML y .env".into());
                    return cx.notify();
                }
                if !d.actual().is_some_and(|p| p.id == id && p.tiene_visor()) {
                    d.aviso = Some(
                        "Los documentos se abren junto al chat: pasa a una pestaña de chat".into(),
                    );
                    return cx.notify();
                }
                d.abrir_documento(&id, ruta, None, cx);
                if let Some(x) = d.actual().and_then(Pestana::documento_activo) {
                    x.read(cx).foco.clone().focus(window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Flujo, Global, Detalle y un chip por documento abierto.
    pub fn selector_vista(&self, p: &Pestana, t: &Tema, cx: &mut Context<Self>) -> Div {
        let deck = cx.weak_entity();
        let vistas = segmentos(
            "vista",
            &[
                (Some(Vista::Flujo), "Flujo"),
                (Some(Vista::Global), "Global"),
                (Some(Vista::Detalle), "Detalle"),
            ],
            p.documento.is_none().then_some(p.vista),
            t,
            move |v, _, cx| {
                if let Some(v) = v {
                    deck.update(cx, |d, cx| d.elegir_vista(v, cx)).ok();
                }
            },
        );
        let rutas: Vec<&Path> = p
            .documentos
            .iter()
            .map(|d| d.read(cx).ruta.as_path())
            .collect();
        let cambiado = |i: usize| p.documentos[i].read(cx).modificado();
        let chips: Vec<(String, String)> = (nombres(&rutas).into_iter().enumerate())
            .map(|(i, n)| if cambiado(i) { format!("● {n}") } else { n })
            .zip(rutas.iter().map(|r| r.display().to_string()))
            .collect();
        let hover = t.hover;
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .child(vistas)
            .children(chips.into_iter().enumerate().map(|(i, (nombre, ruta))| {
                let activo = p.documento == Some(i);
                div()
                    .id(("chip-documento", i))
                    .h(px(28.))
                    .min_w(px(48.))
                    .max_w(px(170.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(10.))
                    .pr(px(3.))
                    .rounded(radio::BOTON)
                    .border_1()
                    .border_color(if activo { t.acento } else { t.borde })
                    .when(activo, |d| {
                        d.bg(t.acento_suave).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!activo, |d| d.text_color(t.texto_2))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(div().min_w_0().truncate().child(nombre))
                    .child(
                        boton_icono(
                            ("cerrar-documento", i),
                            "ui/cerrar.svg",
                            8.,
                            "Cerrar el documento",
                            t,
                        )
                        .size(px(20.))
                        .on_click(cx.listener(move |d, _, w, cx| {
                            cx.stop_propagation();
                            d.cerrar_documento(i, w, cx)
                        })),
                    )
                    .tooltip(pista_de(ruta))
                    .on_click(cx.listener(move |d, _, _, cx| d.mostrar_documento(d.activa, i, cx)))
            }))
    }

    pub fn panel_documento(
        &self,
        p: &Pestana,
        d: &Entity<Documento>,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Div {
        let i = p.documento.unwrap_or(0);
        let (nombre, ruta) = {
            let d = d.read(cx);
            let n = match d.modificado() {
                true => format!("● {} (sin guardar)", d.nombre()),
                false => d.nombre(),
            };
            (n, d.ruta.display().to_string())
        };
        let (code, mostrar) = (d.clone(), d.clone());
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(18.))
                    .border_b_1()
                    .border_color(t.borde)
                    .child(self.selector_vista(p, t, cx)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(18.))
                    .py(espacio::E3)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(nombre),
                            )
                            .child(
                                mono(ruta)
                                    .truncate()
                                    .text_size(px(texto::ATAJO.0))
                                    .text_color(t.texto_2),
                            ),
                    )
                    .child(
                        boton_secundario("doc-code", "Abrir con VS Code", 28., t).on_click(
                            move |_, _, cx| {
                                code.update(cx, |d, cx| d.con_vscode(cx));
                            },
                        ),
                    )
                    .child(
                        boton_secundario("doc-mostrar", "Mostrar en el Explorador", 28., t)
                            .on_click(move |_, _, cx| {
                                mostrar.update(cx, |d, cx| d.fuera(Como::Mostrar, cx));
                            }),
                    )
                    .child(
                        boton_secundario("doc-cerrar", "Cerrar", 28., t)
                            .on_click(cx.listener(move |d, _, w, cx| d.cerrar_documento(i, w, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(d.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    struct Carpeta(PathBuf);

    impl Carpeta {
        fn nueva(n: &str) -> Self {
            let d = std::env::temp_dir().join(format!("deck-doc-{n}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Carpeta(d)
        }

        fn con(&self, nombre: &str, datos: impl AsRef<[u8]>) -> PathBuf {
            let r = self.0.join(nombre);
            std::fs::create_dir_all(r.parent().unwrap()).unwrap();
            std::fs::write(&r, datos).unwrap();
            r
        }
    }

    impl Drop for Carpeta {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Lo que hace la ventana antes de pintar cada cuadro.
    struct Marco(Entity<Documento>, Vec<Orden>);

    impl Render for Marco {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            Textos::de(cx).cuadro("p");
            div()
                .size_full()
                .on_action(cx.listener(|m, e: &Ejecutar, _, _| m.1.push(e.0)))
                .child(self.0.clone())
        }
    }

    fn montar(cx: &mut TestAppContext, ruta: &Path) -> (Entity<Documento>, VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(Tema::claro());
            cx.set_global(Textos::default());
            gpui_base::init(cx);
            crate::edicion::vestir(&Tema::claro(), cx);
            cx.bind_keys(campo::atajos());
            cx.bind_keys(crate::ordenes::atajos());
            let del_visor = atajos(cx);
            cx.bind_keys(del_visor);
        });
        let (ruta, cwd) = (ruta.to_owned(), ruta.parent().unwrap().to_owned());
        let (marco, v) = cx.add_window_view(|_, cx| {
            let d = cx.new(|cx| Documento::nuevo(ruta, cwd, WeakEntity::new_invalid(), cx));
            Marco(d, Vec::new())
        });
        v.simulate_resize(size(px(900.), px(600.)));
        v.run_until_parked();
        let d = v.read(|cx| marco.read(cx).0.clone());
        (d, v.clone())
    }

    fn cargado(ruta: &Path) -> Result<Contenido, Fallo> {
        let r = cargar(ruta, ruta.parent().unwrap()).1;
        r.map(|l| l.contenido.unwrap_or_default())
    }

    #[test]
    fn solo_son_documentos_los_de_texto() {
        for (n, t) in [
            ("a.md", Some(Lenguaje::Markdown)),
            ("A.MarkDown", Some(Lenguaje::Markdown)),
            ("a.TXT", Some(Lenguaje::Texto)),
            ("package.json", Some(Lenguaje::Json)),
            ("a.yml", Some(Lenguaje::Yaml)),
            (".env.local", Some(Lenguaje::Env)),
            ("a.mdx", None),
            ("a.txt.exe", None),
            ("txt", None),
        ] {
            assert_eq!(tipo(Path::new(n)), t, "{n}");
            assert_eq!(TIPOS.contains(&tipo_de(Path::new(n)).as_str()), t.is_some());
        }
    }

    #[test]
    fn lo_enorme_o_binario_se_avisa() {
        let c = Carpeta::nueva("fallos");
        let grande = c.con("g.txt", "");
        std::fs::File::options()
            .write(true)
            .open(&grande)
            .unwrap()
            .set_len(MAXIMO + 1)
            .unwrap();
        assert_eq!(cargado(&grande).unwrap_err(), Fallo::Grande(MAXIMO + 1));
        let binario = c.con("b.txt", b"\x7fELF\0\0");
        assert_eq!(cargado(&binario).unwrap_err(), Fallo::NoEsTexto);
        assert!(matches!(
            cargado(&c.0.join("no.md")).unwrap_err(),
            Fallo::Lectura(_)
        ));
    }

    #[test]
    fn los_enlaces_relativos_parten_de_la_carpeta_del_documento() {
        let c = Carpeta::nueva("enlaces");
        c.con("docs/otra guia.md", "");
        c.con("docs/aqui.md", "");
        c.con("aqui.md", "");
        c.con("raiz.md", "");
        let md = c.con(
            "docs/a.md",
            "[uno](otra%20guia.md) [dos](../raiz.md) [tres](aqui.md#paso-1) `raiz.md` \
             [no](falta.md) [web](https://x.y/aqui.md)",
        );
        let (_, r) = cargar(&md, &c.0);
        let r = format!("{:?}", r.unwrap().contenido.unwrap().bloques);
        let hay = |x: &str| r.contains(&format!("{:?}", c.0.join(x)));
        assert!(hay(r"docs\otra guia.md"));
        assert!(hay(r"docs\aqui.md"));
        assert!(!hay("aqui.md"));
        assert_eq!(r.matches(&format!("{:?}", c.0.join("raiz.md"))).count(), 2);
        assert!(!r.contains("falta.md\", linea"));
    }

    #[test]
    fn imagenes_locales_y_nada_de_fuera() {
        let c = Carpeta::nueva("imagenes");
        c.con("i/x.png", "x");
        c.con("i/x.svg", "<svg/>");
        let md = c.con(
            "a.md",
            "![uno](i/x.png)\n\nmira ![dos](i/x.png) esto\n\n![tres](https://x.y/z.png)\n\n\
             ![](i/x.svg)\n\n![cinco](no.png)",
        );
        let r = cargado(&md).unwrap();
        let v: Vec<_> = r
            .filas
            .iter()
            .map(|f| (f.imagenes.len(), f.solo_imagen))
            .collect();
        assert_eq!(
            v,
            [(1, true), (1, false), (0, false), (0, false), (0, false)]
        );
        assert_eq!(r.textos(2)[0].texto(), "tres");
        assert_eq!(r.textos(3)[0].texto(), "x.svg");
    }

    #[test]
    fn indice_y_cabecera() {
        let c = Carpeta::nueva("indice");
        let md = c.con(
            "SKILL.md",
            "---\r\nname: x\r\n---\r\n# Guía Rápida\r\n\r\n## Paso 1: ¡ya!\r\n\r\n## Paso 1: ¡ya!\r\n",
        );
        let r = cargado(&md).unwrap();
        assert!(matches!(&r.bloques[0], Bloque::Codigo { texto, .. } if texto == "name: x"));
        let t: Vec<_> = r
            .titulos
            .iter()
            .map(|t| (t.fila, t.nivel, t.ancla.as_str()))
            .collect();
        assert_eq!(
            t,
            [
                (1, 1, "guía-rápida"),
                (2, 2, "paso-1-ya"),
                (3, 2, "paso-1-ya-1")
            ]
        );
        // Una raya no es una cabecera.
        assert_eq!(separar_cabecera("---\nhola\n---\n").0, None);
    }

    #[test]
    fn lo_largo_se_trocea_sin_perder_nada() {
        let c = Carpeta::nueva("largo");
        let codigo: Vec<String> = (0..500).map(|i| format!("let x{i} = \"{i}\";")).collect();
        let tabla: String = (0..130).map(|i| format!("|{i}|b|\n")).collect();
        let md = c.con(
            "a.md",
            format!(
                "```rust\n{}\n```\n\n|x|y|\n|-|-|\n{tabla}",
                codigo.join("\n")
            ),
        );
        let r = cargado(&md).unwrap();
        assert_eq!(r.filas.len(), 4 + 3);
        let junto: Vec<String> = (0..4).map(|i| r.textos(i)[0].texto().to_owned()).collect();
        assert_eq!(junto.join("\n"), codigo.join("\n"));
        assert_eq!((4..7).map(|i| r.textos(i).len()).sum::<usize>(), 131 * 2);
    }

    const MD: &str = "# Título\n\nHola **ñandú** y [enlace](#dos).\n\n- uno\n- dos\n  - tres\n\n> cita\n\n\
        ```rust\nfn a() {\n\n}\n```\n\n|x|y|\n|-|-|\n|1|2|\n\n---\n\n## Dos\n\nfin\n";

    #[test]
    fn copiar_todo_sale_igual_que_lo_pintado() {
        let c = Carpeta::nueva("copiar");
        let ruta = c.con("a.md", MD);
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        // Lo que registra el pintado es lo que se deduce de los datos.
        v.update(|_, cx| {
            let c = d.read(cx).contenido.clone().unwrap();
            for i in 0..c.filas.len() {
                assert_eq!(
                    Textos::de(cx).fila(DOCUMENTO + i),
                    Some(c.textos(i)),
                    "fila {i}"
                );
            }
        });
        v.update(|w, cx| w.focus(&d.read(cx).foco.clone(), cx));
        v.simulate_keystrokes("ctrl-a ctrl-c");
        assert_eq!(
            v.read_from_clipboard().and_then(|c| c.text()).unwrap(),
            "Título\n\nHola ñandú y enlace.\n\n• uno\n• dos\n  • tres\n\ncita\n\nfn a() {\n\n}\n\n\
             x\ty\n1\t2\n\nDos\n\nfin"
        );
    }

    fn primera(d: &Entity<Documento>, v: &VisualTestContext) -> usize {
        d.read_with(v, |d, _| d.bloques.logical_scroll_top().item_ix)
    }

    fn texto(d: &Entity<Documento>, v: &VisualTestContext) -> String {
        d.read_with(v, |d, cx| d.texto(cx).to_string())
    }

    fn repasar(d: &Entity<Documento>, v: &mut VisualTestContext) {
        d.update(v, |d, cx| d.vigilar(cx));
        v.run_until_parked();
    }

    fn editar(d: &Entity<Documento>, v: &mut VisualTestContext) {
        v.update(|w, cx| d.update(cx, |d, cx| d.enfocar(w, cx)));
        v.run_until_parked();
    }

    fn cursor(d: &Entity<Documento>, v: &mut VisualTestContext, linea: u32, columna: u32) {
        d.update(v, |d, cx| d.ir_a_linea(linea, columna, cx));
    }

    fn cursores(d: &Entity<Documento>, v: &VisualTestContext) -> usize {
        d.read_with(v, |d, cx| {
            d.editor.as_ref().unwrap().read(cx).selections().len()
        })
    }

    fn poner(d: &Entity<Documento>, v: &mut VisualTestContext, s: &str) {
        v.update(|w, cx| {
            let e = d.read(cx).editor.clone().unwrap();
            poner_texto(&e, s, w, cx)
        });
        v.run_until_parked();
    }

    #[test]
    fn varios_cursores() {
        let c = Carpeta::nueva("cursores");
        let ruta = c.con("a.txt", "uno\ndos\nuno\ncuatro");
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        editar(&d, &mut v);
        cursor(&d, &mut v, 1, 1);
        v.simulate_keystrokes("ctrl-alt-down ctrl-alt-down");
        assert_eq!(cursores(&d, &v), 3);
        v.simulate_input("> ");
        assert_eq!(texto(&d, &v), "> uno\n> dos\n> uno\ncuatro");
        v.simulate_keystrokes("backspace");
        assert_eq!(texto(&d, &v), ">uno\n>dos\n>uno\ncuatro");
        v.write_to_clipboard(ClipboardItem::new_string("·".into()));
        v.simulate_keystrokes("ctrl-v");
        assert_eq!(texto(&d, &v), ">·uno\n>·dos\n>·uno\ncuatro");
        v.simulate_keystrokes("ctrl-z");
        assert_eq!(texto(&d, &v), ">uno\n>dos\n>uno\ncuatro");
        v.simulate_keystrokes("ctrl-y");
        assert_eq!(texto(&d, &v), ">·uno\n>·dos\n>·uno\ncuatro");
        for _ in 0..8 {
            v.simulate_keystrokes("ctrl-z");
        }
        assert_eq!(texto(&d, &v), "uno\ndos\nuno\ncuatro");
        d.read_with(&v, |d, _| assert!(!d.modificado()));
        v.simulate_keystrokes("escape");
        assert_eq!(cursores(&d, &v), 1);

        cursor(&d, &mut v, 1, 1);
        v.simulate_keystrokes("ctrl-d ctrl-d");
        assert_eq!(cursores(&d, &v), 2);
        v.simulate_input("1");
        assert_eq!(texto(&d, &v), "1\ndos\n1\ncuatro");
    }

    #[test]
    fn con_el_foco_en_el_editor_mandan_los_suyos() {
        let c = Carpeta::nueva("foco");
        let ruta = c.con("a.md", "uno uno");
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        let llega = |v: &mut VisualTestContext, teclas: &str| {
            v.simulate_keystrokes(teclas);
            v.update(|w, cx| {
                let m = w.root::<Marco>().unwrap().unwrap();
                m.update(cx, |m, _| std::mem::take(&mut m.1))
            })
        };
        editar(&d, &mut v);
        v.simulate_keystrokes("ctrl-shift-v");
        v.run_until_parked();
        assert_eq!(llega(&mut v, "ctrl-d ctrl-/ ctrl-s ctrl-end ctrl-h"), []);
        editar(&d, &mut v);
        assert_eq!(
            llega(&mut v, "ctrl-f ctrl-w"),
            [Orden::BuscarEnChat, Orden::CerrarPestana]
        );
    }

    #[test]
    fn atajos_de_linea() {
        let c = Carpeta::nueva("lineas");
        let ruta = c.con("a.toml", "a = 1\nb = 2\nc = 3");
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        editar(&d, &mut v);
        for (teclas, sale) in [
            ("alt-down", "b = 2\na = 1\nc = 3"),
            ("alt-up", "a = 1\nb = 2\nc = 3"),
            ("shift-alt-down", "a = 1\na = 1\nb = 2\nc = 3"),
            ("ctrl-shift-k", "a = 1\nb = 2\nc = 3"),
            ("shift-alt-up", "a = 1\na = 1\nb = 2\nc = 3"),
            ("ctrl-shift-k", "a = 1\nb = 2\nc = 3"),
            ("ctrl-/", "# a = 1\nb = 2\nc = 3"),
            ("ctrl-/", "a = 1\nb = 2\nc = 3"),
            ("ctrl-]", "  a = 1\nb = 2\nc = 3"),
            ("ctrl-[", "a = 1\nb = 2\nc = 3"),
            ("ctrl-a tab", "  a = 1\n  b = 2\n  c = 3"),
            ("shift-tab", "a = 1\nb = 2\nc = 3"),
        ] {
            if !teclas.starts_with("shift-tab") {
                let l = if teclas == "alt-up" { 2 } else { 1 };
                cursor(&d, &mut v, l, 1);
            }
            v.simulate_keystrokes(teclas);
            assert_eq!(texto(&d, &v), sale, "{teclas}");
        }
        v.simulate_keystrokes("ctrl-g");
        v.simulate_input("3:2");
        v.simulate_keystrokes("enter");
        v.simulate_input("x");
        assert_eq!(texto(&d, &v), "a = 1\nb = 2\ncx = 3");
    }

    #[test]
    fn buscar_y_reemplazar() {
        let c = Carpeta::nueva("reemplazar");
        let ruta = c.con("a.txt", "x1 X2 x3\nxx x4");
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        editar(&d, &mut v);
        let cuenta = |v: &VisualTestContext| d.read_with(v, |d, cx| d.cuenta(cx));
        v.simulate_keystrokes("ctrl-h");
        v.simulate_input(r"x(\d)");
        v.run_until_parked();
        assert_eq!(cuenta(&v), Some((1, 0)));
        d.update(&mut v, |d, cx| d.opcion(|o| o.regex = true, cx));
        assert_eq!(cuenta(&v), Some((1, 4)));
        v.simulate_keystrokes("enter");
        assert_eq!(cuenta(&v), Some((2, 4)));
        v.simulate_keystrokes("shift-enter shift-enter");
        assert_eq!(cuenta(&v), Some((4, 4)));
        v.simulate_keystrokes("f3");
        assert_eq!(cuenta(&v), Some((1, 4)));
        let marcas = |v: &VisualTestContext| {
            d.read_with(v, |d, cx| d.regla.as_ref().unwrap().get_ranges(cx).len())
        };
        assert_eq!(marcas(&v), 4);
        d.update(&mut v, |d, cx| d.opcion(|o| o.mayusculas = true, cx));
        assert_eq!(cuenta(&v).unwrap().1, 3);
        assert_eq!(marcas(&v), 3);
        d.update(&mut v, |d, cx| {
            let r = d.busqueda.as_ref().unwrap().reemplazo.clone().unwrap();
            r.update(cx, |r, cx| r.poner("<$1>", cx));
        });
        v.update(|w, cx| d.update(cx, |d, cx| d.reemplazar(false, w, cx)));
        assert_eq!(cuenta(&v).unwrap().1, 2);
        v.update(|w, cx| d.update(cx, |d, cx| d.reemplazar(true, w, cx)));
        assert_eq!(texto(&d, &v), "<1> X2 <3>\nxx <4>");
        d.update(&mut v, |d, cx| {
            d.busqueda
                .as_ref()
                .unwrap()
                .campo
                .clone()
                .update(cx, |c, cx| c.poner("(", cx));
            d.buscar(true, cx);
        });
        assert_eq!(cuenta(&v), None);
        d.update(&mut v, |d, cx| {
            d.busqueda
                .as_ref()
                .unwrap()
                .campo
                .clone()
                .update(cx, |c, cx| c.poner("x", cx));
            d.opcion(
                |o| {
                    *o = Opciones {
                        palabra: true,
                        ..Default::default()
                    }
                },
                cx,
            );
        });
        assert_eq!(cuenta(&v).unwrap().1, 0);
        v.update(|w, cx| d.update(cx, |d, cx| assert!(d.escapar(w, cx))));
        assert_eq!(marcas(&v), 0);
        v.simulate_keystrokes("ctrl-z");
        assert_ne!(texto(&d, &v), "<1> X2 <3>\nxx <4>");
    }

    #[test]
    fn formatear_json_y_avisar_si_esta_mal() {
        let c = Carpeta::nueva("formatear");
        let ruta = c.con("a.json", "{\"b\":1,\"a\":[1,2]}");
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        editar(&d, &mut v);
        v.simulate_keystrokes("shift-alt-f");
        let bien = "{\n  \"b\": 1,\n  \"a\": [\n    1,\n    2\n  ]\n}\n";
        assert_eq!(texto(&d, &v), bien);
        v.simulate_keystrokes("ctrl-z");
        assert_eq!(texto(&d, &v), "{\"b\":1,\"a\":[1,2]}");

        let mal = "{\n \"a\": 1\n \"b\": 2\n}";
        poner(&d, &mut v, mal);
        v.executor().advance_clock(PAUSA);
        v.run_until_parked();
        d.read_with(&v, |d, _| {
            let e = d.error_json.as_ref().unwrap();
            assert_eq!(mal[..e.en].matches('\n').count(), 2, "{e:?}");
        });
        v.simulate_keystrokes("shift-alt-f");
        assert_eq!(texto(&d, &v), mal);
        d.read_with(&v, |d, _| {
            assert!(d.aviso.as_ref().unwrap().contains("Línea 3"))
        });
    }

    #[test]
    fn guardar_conserva_marca_y_finales() {
        let c = Carpeta::nueva("guardar");
        let ruta = c.con("a.txt", b"\xef\xbb\xbfuno\r\ndos\r\n");
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        editar(&d, &mut v);
        v.simulate_input("ñ");
        d.read_with(&v, |d, _| assert!(d.modificado()));
        v.simulate_keystrokes("enter ctrl-s");
        v.run_until_parked();
        d.read_with(&v, |d, _| assert!(!d.modificado(), "{:?}", d.aviso));
        assert_eq!(
            std::fs::read(&ruta).unwrap(),
            "\u{feff}ñ\r\nuno\r\ndos\r\n".as_bytes()
        );
        // No queda nada a medias ni se toma lo propio por un cambio ajeno.
        assert_eq!(std::fs::read_dir(&c.0).unwrap().count(), 1);
        v.simulate_input("z");
        repasar(&d, &mut v);
        d.read_with(&v, |d, _| assert!(d.conflicto.is_none()));
    }

    #[test]
    fn si_cambia_en_disco() {
        let c = Carpeta::nueva("conflicto");
        let ruta = c.con("a.txt", "uno\ndos\n");
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        editar(&d, &mut v);
        let hay = |v: &VisualTestContext| d.read_with(v, |d, _| d.conflicto.is_some());
        // Sin cambios aquí, se recarga solo y el cursor no se mueve de su línea.
        cursor(&d, &mut v, 2, 4);
        std::fs::write(&ruta, "cero\nuno\ndos\n").unwrap();
        repasar(&d, &mut v);
        assert!(!hay(&v));
        v.simulate_input("!");
        assert_eq!(texto(&d, &v), "cero\nuno\ndos!\n");

        // Con cambios, se pregunta y guardar no pisa lo del disco.
        std::fs::write(&ruta, "otro programa\n").unwrap();
        v.simulate_keystrokes("ctrl-s");
        v.run_until_parked();
        assert!(hay(&v));
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "otro programa\n");
        v.simulate_keystrokes("ctrl-s");
        v.run_until_parked();
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "otro programa\n");
        d.update(&mut v, |d, cx| d.ver_diferencias(cx));
        v.run_until_parked();
        d.read_with(&v, |d, _| assert!(d.diferencias.is_some()));

        d.update(&mut v, |d, cx| d.mantener(cx));
        repasar(&d, &mut v);
        assert!(!hay(&v));
        v.simulate_keystrokes("ctrl-s");
        v.run_until_parked();
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "cero\nuno\ndos!\n");

        v.simulate_input("?");
        std::fs::write(&ruta, "manda el disco\n").unwrap();
        repasar(&d, &mut v);
        assert!(hay(&v));
        v.update(|w, cx| d.update(cx, |d, cx| d.recargar(w, cx)));
        assert_eq!(texto(&d, &v), "manda el disco\n");
        d.read_with(&v, |d, _| assert!(!d.modificado() && d.conflicto.is_none()));

        // Borrado se sigue viendo, y si vuelve se recarga.
        std::fs::remove_file(&ruta).unwrap();
        repasar(&d, &mut v);
        d.read_with(&v, |d, _| assert!(d.falta && d.guardado.is_some()));
        std::fs::write(&ruta, "de vuelta").unwrap();
        repasar(&d, &mut v);
        assert_eq!(texto(&d, &v), "de vuelta");
    }

    #[test]
    fn antes_de_cerrar_se_pregunta() {
        let c = Carpeta::nueva("cerrar");
        let ruta = c.con("a.txt", "");
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        editar(&d, &mut v);
        let mut esperado = String::new();
        for (boton, sigue) in [("Cancelar", false), ("No guardar", true), ("Guardar", true)] {
            v.simulate_input("a");
            let r = v.update(|w, cx| confirmar(vec![d.clone()], w, cx));
            v.run_until_parked();
            assert!(v.has_pending_prompt());
            v.simulate_prompt_answer(boton);
            let hecho = Rc::new(std::cell::Cell::new(None));
            let h = hecho.clone();
            v.update(|_, cx| cx.spawn(async move |_| h.set(r.await.ok())).detach());
            v.run_until_parked();
            assert_eq!(hecho.get(), Some(sigue), "{boton}");
            if boton == "Guardar" {
                esperado = "aaa".into();
            }
            assert_eq!(std::fs::read_to_string(&ruta).unwrap(), esperado);
        }
    }

    #[test]
    fn el_markdown_se_lee_y_se_edita() {
        let c = Carpeta::nueva("modos");
        let ruta = c.con("a.md", "# Uno\n\ndos\n");
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        d.read_with(&v, |d, _| assert!(d.editor.is_none()));
        editar(&d, &mut v);
        v.simulate_keystrokes("ctrl-shift-v");
        v.run_until_parked();
        v.simulate_input("# Cero\n\n");
        v.simulate_keystrokes("ctrl-shift-v");
        v.run_until_parked();
        d.read_with(&v, |d, _| {
            assert!(d.modo == Modo::Lectura && d.modificado());
            assert_eq!(d.contenido.as_ref().unwrap().titulos.len(), 2);
        });
        // La vista previa sigue a lo que se escribe.
        v.update(|w, cx| d.update(cx, |d, cx| d.orden(Edicion::Dividir, w, cx)));
        v.run_until_parked();
        v.simulate_input("# Más\n\n");
        v.executor().advance_clock(PAUSA);
        v.run_until_parked();
        d.read_with(&v, |d, _| {
            assert_eq!(d.contenido.as_ref().unwrap().titulos.len(), 3)
        });
    }

    #[test]
    fn la_lectura_no_se_mueve_al_recargar() {
        let c = Carpeta::nueva("recarga");
        let texto = |extra: &str| {
            let cuerpo: String = (0..300).map(|i| format!("párrafo {i}\n\n")).collect();
            format!("{extra}{cuerpo}")
        };
        let ruta = c.con("a.md", texto(""));
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        d.update(&mut v, |d, cx| d.ir_a_fila(200, cx));
        v.run_until_parked();
        std::fs::write(&ruta, texto("nuevo\n\notro\n\n")).unwrap();
        repasar(&d, &mut v);
        assert_eq!(primera(&d, &v), 202);
    }

    /// `cargo test --release -- --ignored --nocapture cuanto_tarda`
    #[test]
    #[ignore = "mide tiempos"]
    fn cuanto_tarda() {
        for (kb, lineas, nombre) in [
            (1024, true, "a.json"),
            (5 * 1024, true, "a.json"),
            (19 * 1024, true, "a.json"),
            (19 * 1024, true, "a.txt"),
            (50 * 1024, true, "a.json"),
            (256, false, "a.json"),
            (2 * 1024, false, "a.json"),
            (2 * 1024, false, "a.txt"),
        ] {
            let c = Carpeta::nueva("tiempos");
            let mut fila =
                r#"  {"id": 12345, "nombre": "algo de texto", "activo": true},"#.to_owned();
            if lineas {
                fila.push('\n');
            }
            let n = kb * 1024 / fila.len();
            let ruta = c.con(nombre, format!("[{}{{}}]", fila.repeat(n)));
            let mut cx = TestAppContext::single();
            let t = std::time::Instant::now();
            let (d, mut v) = montar(&mut cx, &ruta);
            let abrir = t.elapsed();
            editar(&d, &mut v);
            let mut teclear = |l: usize| {
                cursor(&d, &mut v, l as u32, 1);
                v.run_until_parked();
                let t = std::time::Instant::now();
                for _ in 0..10 {
                    v.simulate_input("1");
                    v.update(|w, cx| w.draw(cx).clear(cx));
                }
                t.elapsed() / 10
            };
            let (arriba, mitad) = (teclear(1), teclear(n / 2));
            let t = std::time::Instant::now();
            v.executor().advance_clock(PAUSA);
            v.run_until_parked();
            let validar = t.elapsed();
            let t = std::time::Instant::now();
            v.update(|w, cx| d.update(cx, |d, cx| d.abrir_busqueda(false, w, cx)));
            v.simulate_input("id");
            println!(
                "{kb} KB, líneas {lineas}, {nombre}: abrir {abrir:?}, tecla {arriba:?}, \
                 a mitad {mitad:?}, validar {validar:?}, buscar {:?}, cambió {}",
                t.elapsed(),
                d.read_with(&v, |d, _| d.modificado())
            );
        }
    }

    #[test]
    fn buscar_recorre_todo_el_documento() {
        let c = Carpeta::nueva("buscar");
        let relleno = "párrafo\n\n".repeat(300);
        let ruta = c.con(
            "a.md",
            format!("Camión\n\n{relleno}un **cam**ion y CAMIÓN\n"),
        );
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        v.update(|w, cx| d.update(cx, |d, cx| d.abrir_busqueda(false, w, cx)));
        v.simulate_input("camion");
        v.run_until_parked();
        let (n, actual) = d.read_with(&v, |d, _| {
            let b = d.busqueda.as_ref().unwrap();
            (b.hallazgos.len(), b.actual)
        });
        assert_eq!((n, actual), (3, 0));
        v.simulate_keystrokes("enter enter");
        v.run_until_parked();
        d.read_with(&v, |d, _| {
            assert_eq!(d.busqueda.as_ref().unwrap().actual, 2)
        });
        assert!(primera(&d, &v) > 200);
        v.simulate_keystrokes("enter");
        v.run_until_parked();
        assert_eq!(primera(&d, &v), 0);
        let o = Opciones::default();
        assert!(patron("a.b*", o).unwrap().is_match("xÁ.b*"));
        assert!(patron("  ", o).is_none());
    }

    #[test]
    fn los_enlaces_a_secciones_y_la_rueda_del_teclado() {
        let c = Carpeta::nueva("seccion");
        let ruta = c.con("a.md", format!("{}\n# Final\n\nfin\n", "x\n\n".repeat(200)));
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        d.update(&mut v, |d, cx| d.ir_a_seccion("Final", cx));
        v.run_until_parked();
        assert!(primera(&d, &v) > 150);
        v.update(|w, cx| w.focus(&d.read(cx).foco.clone(), cx));
        v.simulate_keystrokes("home");
        assert_eq!(primera(&d, &v), 0);
        v.simulate_keystrokes("pagedown");
        assert!(primera(&d, &v) > 5);
    }

    #[test]
    fn principio_final_paginas_y_barra() {
        let c = Carpeta::nueva("saltos");
        let ruta = c.con("a.md", "x\n\n".repeat(300));
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        editar(&d, &mut v);
        v.simulate_keystrokes("ctrl-end");
        v.run_until_parked();
        assert!(primera(&d, &v) > 250);
        v.simulate_keystrokes("pageup");
        v.update(|w, cx| w.draw(cx).clear(cx));
        v.run_until_parked();
        let n = primera(&d, &v);
        assert!((200..280).contains(&n), "{n}");
        v.simulate_keystrokes("ctrl-home");
        v.run_until_parked();
        assert_eq!(primera(&d, &v), 0);
        v.simulate_click(point(px(893.), px(320.)), Modifiers::default());
        v.run_until_parked();
        let n = primera(&d, &v);
        assert!((100..200).contains(&n), "{n}");

        // En el editor mueven el cursor.
        v.simulate_keystrokes("ctrl-shift-v");
        v.run_until_parked();
        let fila = |v: &VisualTestContext| {
            d.read_with(v, |d, cx| {
                d.editor.as_ref().unwrap().read(cx).cursor_position().line
            })
        };
        v.simulate_keystrokes("ctrl-end");
        assert!(fila(&v) > 590);
        v.simulate_keystrokes("pageup");
        assert!(fila(&v) < 590);
        v.simulate_keystrokes("ctrl-home");
        assert_eq!(fila(&v), 0);
    }

    #[test]
    fn como_mucho_cinco_y_sin_repetir() {
        let r = |n: usize| PathBuf::from(format!(r"C:\p\{n}.md"));
        let cuatro: Vec<_> = (0..4).map(r).collect();
        let cinco: Vec<_> = (0..5).map(r).collect();
        assert_eq!(colocar(&cuatro, &r(9)), (4, false));
        assert_eq!(colocar(&cinco, &r(9)), (4, true));
        assert_eq!(colocar(&cinco, Path::new(r"c:\P\2.MD")), (2, false));
        assert_eq!(
            nombres(&[
                Path::new(r"C:\a\README.md"),
                Path::new(r"C:\b\README.md"),
                Path::new(r"C:\b\x.md")
            ]),
            [r"a\README.md", r"b\README.md", "x.md"]
        );
    }
}
