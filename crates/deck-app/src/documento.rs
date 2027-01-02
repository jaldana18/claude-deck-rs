//! Documentos abiertos dentro de la app: Markdown con el motor del chat y
//! texto tal cual. Son de solo lectura y nada de lo que contienen se ejecuta.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use gpui::{prelude::*, *};
use regex::{Regex, RegexBuilder};

use crate::abrir::Como;
use crate::app::{Deck, Pestana, Vista};
use crate::campo::{self, Campo, EventoCampo};
use crate::componentes::*;
use crate::markdown::{self, Bloque, Sitio, Trozo};
use crate::presentacion::{limpiar, plano};
use crate::registro::EnFondo;
use crate::rutas::{Buscador, Referencia};
use crate::tema::{Tema, espacio, fuente, radio, texto};
use crate::texto_sel::{self, DOCUMENTO, Hallazgos, LINEA, Texto, Textos, pieza};

pub const TIPOS: [&str; 3] = ["md", "markdown", "txt"];
/// Por encima no se lee: se ofrece VS Code.
pub const MAXIMO: u64 = 20 * 1024 * 1024;
const MAX_ABIERTOS: usize = 5;
const MAX_IMAGEN: u64 = 20 * 1024 * 1024;

const ANCHO_LECTURA: f32 = 820.;
const ALTO_LINEA: f32 = 19.;
/// Una fila de la lista se maqueta entera aunque solo se vea un trozo.
const LINEAS_POR_TROZO: usize = 150;
const FILAS_POR_TROZO: usize = 60;
const LARGO_LINEA: usize = 2000;
const MAX_HALLAZGOS: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    Markdown,
    Texto,
}

pub fn tipo(ruta: &Path) -> Option<Tipo> {
    let ext = ruta.extension()?.to_string_lossy().to_lowercase();
    match ext.as_str() {
        "md" | "markdown" => Some(Tipo::Markdown),
        "txt" => Some(Tipo::Texto),
        _ => None,
    }
}

/// UTF-8, o UTF-16 si lo dice su marca. `None` si no es texto.
pub fn decodificar(b: &[u8]) -> Option<String> {
    let utf16 = |b: &[u8], de: fn([u8; 2]) -> u16| {
        let (pares, resto) = b.as_chunks::<2>();
        let u: Vec<u16> = pares.iter().map(|x| de(*x)).collect();
        String::from_utf16(&u).ok().filter(|_| resto.is_empty())
    };
    let s = match b {
        [0xff, 0xfe, r @ ..] => utf16(r, u16::from_le_bytes)?,
        [0xfe, 0xff, r @ ..] => utf16(r, u16::from_be_bytes)?,
        [0xef, 0xbb, 0xbf, r @ ..] => std::str::from_utf8(r).ok()?.to_owned(),
        _ => std::str::from_utf8(b).ok()?.to_owned(),
    };
    (!s.contains('\0')).then_some(s)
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
                "Aquí se abren documentos de hasta 20 MB. VS Code puede con él.",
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

#[derive(Clone, Debug, PartialEq)]
struct Linea {
    rango: Range<usize>,
    /// `None` si sigue a la anterior, que era demasiado larga.
    numero: Option<u32>,
}

#[derive(Debug, PartialEq)]
struct Titulo {
    fila: usize,
    nivel: u8,
    texto: String,
    ancla: String,
}

/// Lo que se enseña de un archivo. Se prepara fuera del hilo de la interfaz.
#[derive(Debug, Default)]
pub struct Contenido {
    texto: String,
    lineas: Vec<Linea>,
    mas_larga: usize,
    bloques: Vec<Bloque>,
    filas: Vec<Fila>,
    titulos: Vec<Titulo>,
}

pub type Sello = (Option<SystemTime>, u64);

fn sello(ruta: &Path) -> Option<Sello> {
    let m = std::fs::metadata(ruta).ok().filter(|m| m.is_file())?;
    Some((m.modified().ok(), m.len()))
}

fn cargar(ruta: &Path, cwd: &Path) -> (Option<Sello>, Result<Contenido, Fallo>) {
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
            Some(t) => Ok(Contenido::nuevo(t, ruta, cwd)),
        },
    };
    (Some(s), r)
}

impl Contenido {
    fn nuevo(original: String, ruta: &Path, cwd: &Path) -> Self {
        let texto = limpiar(&original);
        let lineas = lineas(&texto);
        let mas_larga = (0..lineas.len())
            .max_by_key(|i| lineas[*i].rango.len())
            .unwrap_or(0);
        let mut c = Contenido {
            lineas,
            mas_larga,
            texto,
            ..Default::default()
        };
        if tipo(ruta) == Some(Tipo::Markdown) {
            c.interpretar(ruta, cwd);
        }
        c
    }

    fn interpretar(&mut self, ruta: &Path, cwd: &Path) {
        let carpeta = ruta.parent().unwrap_or(cwd);
        let (cabecera, resto) = separar_cabecera(&self.texto);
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

    fn cuantas(&self, lectura: bool) -> usize {
        if lectura {
            self.filas.len()
        } else {
            self.lineas.len()
        }
    }

    /// Lo que registra cada fila al pintarse, para copiar y buscar en las que
    /// no están a la vista.
    fn textos(&self, lectura: bool, i: usize) -> Vec<Texto> {
        if !lectura {
            let l = &self.lineas[i];
            let antes = if l.numero.is_some() { LINEA } else { "" };
            return vec![Texto::nuevo(
                self.texto[l.rango.clone()].to_owned(),
                antes,
                String::new(),
            )];
        }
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

    fn buscar(&self, lectura: bool, patron: &Regex) -> Vec<Hallazgo> {
        (0..self.cuantas(lectura))
            .flat_map(|f| {
                self.textos(lectura, f)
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

fn lineas(texto: &str) -> Vec<Linea> {
    let mut r = Vec::new();
    let mut desde = 0;
    let fin = texto.strip_suffix('\n').map_or(texto.len(), str::len);
    for (n, l) in texto[..fin].split('\n').enumerate() {
        let hasta = desde + l.len();
        let mut numero = Some(n as u32 + 1);
        let mut a = desde;
        while hasta - a > LARGO_LINEA {
            let b = texto.floor_char_boundary(a + LARGO_LINEA);
            r.push(Linea {
                rango: a..b,
                numero: numero.take(),
            });
            a = b;
        }
        r.push(Linea {
            rango: a..hasta,
            numero,
        });
        desde = hasta + 1;
    }
    r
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

/// Sin distinguir mayúsculas ni acentos.
fn patron(busca: &str) -> Option<Regex> {
    let s: String = plano(busca.trim())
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
        .collect();
    (!s.is_empty())
        .then(|| RegexBuilder::new(&s).case_insensitive(true).build().ok())
        .flatten()
}

type Hallazgo = (usize, usize, Range<usize>);

struct Busqueda {
    campo: Entity<Campo>,
    hallazgos: Rc<Vec<Hallazgo>>,
    marcas: Rc<Hallazgos>,
    actual: usize,
    /// Descarta lo que llegue de una búsqueda anterior.
    vez: usize,
}

pub struct Documento {
    pub ruta: PathBuf,
    tipo: Tipo,
    cwd: PathBuf,
    deck: WeakEntity<Deck>,
    pub foco: FocusHandle,
    contenido: Option<Arc<Contenido>>,
    fallo: Option<Fallo>,
    leyendo: bool,
    sello: Option<Sello>,
    /// Ya no está en el disco; se sigue enseñando lo último.
    falta: bool,
    fuente: bool,
    numeros: bool,
    ajuste: bool,
    indice: bool,
    bloques: ListState,
    lineas: ListState,
    sin_ajuste: UniformListScrollHandle,
    busqueda: Option<Busqueda>,
    ir_a: Option<u32>,
}

impl Documento {
    pub fn nuevo(ruta: PathBuf, cwd: PathBuf, deck: WeakEntity<Deck>, cx: &mut App) -> Self {
        let lista = || ListState::new(0, ListAlignment::Top, px(400.));
        Documento {
            tipo: tipo(&ruta).unwrap_or(Tipo::Texto),
            ruta,
            cwd,
            deck,
            foco: cx.focus_handle(),
            contenido: None,
            fallo: None,
            leyendo: false,
            sello: None,
            falta: false,
            fuente: false,
            numeros: true,
            ajuste: true,
            indice: false,
            bloques: lista(),
            lineas: lista(),
            sin_ajuste: UniformListScrollHandle::new(),
            busqueda: None,
            ir_a: None,
        }
    }

    pub fn nombre(&self) -> String {
        self.ruta
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    fn lectura(&self) -> bool {
        self.tipo == Tipo::Markdown && !self.fuente
    }

    fn leer(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.leyendo, true) {
            return;
        }
        let (ruta, cwd) = (self.ruta.clone(), self.cwd.clone());
        let tarea = cx
            .background_executor()
            .en_fondo(async move { cargar(&ruta, &cwd) });
        cx.spawn(async move |this, cx| {
            let (sello, r) = tarea.await;
            this.update(cx, |d, cx| d.leido(sello, r, cx)).ok();
        })
        .detach();
    }

    fn leido(&mut self, sello: Option<Sello>, r: Result<Contenido, Fallo>, cx: &mut Context<Self>) {
        self.leyendo = false;
        cx.notify();
        match r {
            // Mientras otro programa lo escribe puede estar bloqueado: con algo
            // que enseñar, se vuelve a intentar en el siguiente repaso.
            Err(Fallo::Lectura(_)) if self.contenido.is_some() => {}
            Err(f) => {
                self.sello = sello;
                self.fallo = Some(f);
                self.contenido = None;
                self.bloques.reset(0);
                self.lineas.reset(0);
            }
            Ok(c) => {
                self.sello = sello;
                self.fallo = None;
                self.poner(Arc::new(c), cx);
            }
        }
    }

    /// Solo se cambian las filas distintas: lo que se estaba leyendo no se mueve.
    fn poner(&mut self, c: Arc<Contenido>, cx: &mut Context<Self>) {
        let vacio = Arc::default();
        let antes = self.contenido.as_ref().unwrap_or(&vacio);
        let filas = comunes(antes.filas.len(), c.filas.len(), |i, j| {
            let (a, b) = (&antes.filas[i], &c.filas[j]);
            a.trozo == b.trozo
                && a.imagenes == b.imagenes
                && antes.bloques[a.bloque] == c.bloques[b.bloque]
        });
        let lineas = comunes(antes.lineas.len(), c.lineas.len(), |i, j| {
            antes.texto[antes.lineas[i].rango.clone()] == c.texto[c.lineas[j].rango.clone()]
        });
        cambiar(&self.bloques, antes.filas.len(), c.filas.len(), filas);
        let (n, m) = (antes.lineas.len(), c.lineas.len());
        cambiar(&self.lineas, n, m, lineas);
        let base = self.sin_ajuste.0.borrow().base_handle.clone();
        let o = base.offset();
        if (f32::from(-o.y) / ALTO_LINEA) as usize >= n - lineas.1 && m != n {
            let d = (m as f32 - n as f32) * ALTO_LINEA;
            base.set_offset(point(o.x, (o.y - px(d)).min(px(0.))));
        }
        let (iguales, _) = if self.lectura() { filas } else { lineas };
        Textos::de(cx).cambiaron(DOCUMENTO, iguales);
        self.contenido = Some(c);
        if let Some(l) = self.ir_a.take() {
            self.ir_a_linea(l, cx);
        }
        self.buscar(false, cx);
    }

    /// Cada segundo, con el documento a la vista.
    pub fn vigilar(&mut self, cx: &mut Context<Self>) {
        if self.leyendo || (self.contenido.is_none() && self.fallo.is_none()) {
            return;
        }
        let ruta = self.ruta.clone();
        let tarea = cx
            .background_executor()
            .en_fondo(async move { sello(&ruta) });
        cx.spawn(async move |this, cx| {
            let ahora = tarea.await;
            this.update(cx, |d, cx| {
                if d.falta != ahora.is_none() {
                    d.falta = ahora.is_none();
                    cx.notify();
                }
                if ahora.is_some() && ahora != d.sello {
                    d.leer(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn ir_a_linea(&mut self, linea: u32, cx: &mut Context<Self>) {
        let Some(c) = &self.contenido else {
            self.ir_a = Some(linea);
            return;
        };
        let i = c
            .lineas
            .partition_point(|l| l.numero.is_none_or(|n| n < linea));
        self.lineas.scroll_to(ListOffset {
            item_ix: i.min(c.lineas.len().saturating_sub(1)),
            offset_in_item: px(0.),
        });
        self.sin_ajuste.scroll_to_item(i, ScrollStrategy::Top);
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

    // -------------------------------------------------------------- selección

    pub fn copiar(&self, cx: &mut Context<Self>) {
        let Some(c) = &self.contenido else { return };
        let lectura = self.lectura();
        let n = c.cuantas(lectura);
        let fila = |i| {
            if i < n {
                c.textos(lectura, i)
            } else {
                Vec::new()
            }
        };
        if let Some(s) = Textos::de(cx).texto_de(DOCUMENTO, fila) {
            copiar("seleccion", s, cx);
        }
    }

    pub fn seleccionar_todo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = &self.contenido else { return };
        Textos::de(cx).seleccionar_zona(DOCUMENTO, c.cuantas(self.lectura()));
        window.focus(&self.foco, cx);
        cx.notify();
    }

    fn pulsar(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.foco, cx);
        if !Textos::de(cx).pulsar(DOCUMENTO, e.position, e.click_count, e.modifiers.shift) {
            return;
        }
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(texto_sel::LATIDO).await;
                let sigue = this.update_in(cx, |d, window, cx| d.seguir_arrastre(window, cx));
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
        let v = self.caja();
        let paso = if en.y < v.top() {
            en.y - v.top()
        } else {
            (en.y - v.bottom()).max(px(0.))
        };
        if paso != px(0.) && v.size.height > px(0.) {
            self.desplazar((paso * 0.4).clamp(px(-60.), px(60.)), cx);
            textos.mover(en);
        }
        true
    }

    /// Primera fila a la vista.
    fn primera(&self) -> usize {
        if self.lectura() {
            self.bloques.logical_scroll_top().item_ix
        } else if self.ajuste {
            self.lineas.logical_scroll_top().item_ix
        } else {
            let o = self.sin_ajuste.0.borrow().base_handle.offset();
            (f32::from(-o.y) / ALTO_LINEA) as usize
        }
    }

    fn caja(&self) -> Bounds<Pixels> {
        if self.lectura() {
            self.bloques.viewport_bounds()
        } else if self.ajuste {
            self.lineas.viewport_bounds()
        } else {
            self.sin_ajuste.0.borrow().base_handle.bounds()
        }
    }

    fn desplazar(&mut self, d: Pixels, cx: &mut Context<Self>) {
        if self.lectura() {
            self.bloques.scroll_by(d);
        } else if self.ajuste {
            self.lineas.scroll_by(d);
        } else {
            let base = self.sin_ajuste.0.borrow().base_handle.clone();
            let (o, max) = (base.offset(), base.max_offset());
            base.set_offset(point(o.x, (o.y - d).min(px(0.)).max(-max.y)));
        }
        cx.notify();
    }

    fn tecla(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Las del campo de búsqueda pasan por aquí al subir.
        if !self.foco.is_focused(window) || e.keystroke.modifiers.modified() {
            return;
        }
        let pagina = self.caja().size.height - px(40.);
        let d = match e.keystroke.key.as_str() {
            "up" => px(-40.),
            "down" => px(40.),
            "pageup" => -pagina,
            "pagedown" | "space" => pagina,
            "home" => px(-1e7),
            "end" => px(1e7),
            _ => return,
        };
        self.desplazar(d, cx);
        cx.stop_propagation();
    }

    // --------------------------------------------------------------- búsqueda

    pub fn abrir_busqueda(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = &self.busqueda {
            b.campo.update(cx, |c, cx| c.seleccionar_todo(cx));
            return window.focus(&b.campo.focus_handle(cx), cx);
        }
        let campo = cx.new(|cx| Campo::de_una_linea("Buscar en este documento", cx));
        campo.update(cx, |c, _| c.con_lista(true));
        cx.subscribe(&campo, |d, _, e, cx| match e {
            EventoCampo::Cambio => d.buscar(true, cx),
            EventoCampo::Mover(n) => d.mover_busqueda(*n, cx),
            EventoCampo::Elegir => d.mover_busqueda(1, cx),
            _ => {}
        })
        .detach();
        window.focus(&campo.focus_handle(cx), cx);
        self.busqueda = Some(Busqueda {
            campo,
            hallazgos: Rc::default(),
            marcas: Rc::default(),
            actual: 0,
            vez: 0,
        });
        cx.notify();
    }

    /// Devuelve si estaba abierta.
    pub fn cerrar_busqueda(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busqueda.take().is_none() {
            return false;
        }
        window.focus(&self.foco, cx);
        cx.notify();
        true
    }

    fn buscar(&mut self, ir: bool, cx: &mut Context<Self>) {
        let lectura = self.lectura();
        let desde = self.primera();
        let (Some(b), Some(c)) = (&mut self.busqueda, self.contenido.clone()) else {
            return;
        };
        b.vez += 1;
        let vez = b.vez;
        let Some(patron) = patron(b.campo.read(cx).texto()) else {
            b.hallazgos = Rc::default();
            b.marcas = Rc::default();
            return cx.notify();
        };
        let tarea = cx
            .background_executor()
            .en_fondo(async move { c.buscar(lectura, &patron) });
        cx.spawn(async move |this, cx| {
            let hallazgos = tarea.await;
            this.update(cx, |d, cx| {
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

    fn mover_busqueda(&mut self, n: i32, cx: &mut Context<Self>) {
        let Some(b) = self.busqueda.as_mut().filter(|b| !b.hallazgos.is_empty()) else {
            return;
        };
        b.actual = (b.actual as i32 + n).rem_euclid(b.hallazgos.len() as i32) as usize;
        self.marcar(true, cx);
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
            if self.lectura() {
                let bajo = (self.contenido.as_ref()).map_or(0., |c| c.bajada(f, n, r.start));
                revelar(&self.bloques, f, px(bajo));
            } else {
                revelar(&self.lineas, f, px(0.));
                self.sin_ajuste.scroll_to_item(f, ScrollStrategy::Center);
            }
        }
    }

    // ---------------------------------------------------------------- pintado

    fn fila(&mut self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(c) = self.contenido.clone() else {
            return Empty.into_any_element();
        };
        if i >= c.cuantas(self.lectura()) {
            return Empty.into_any_element();
        }
        let t = *cx.global::<Tema>();
        texto_sel::empezar(DOCUMENTO + i, cx);
        let r = if self.lectura() {
            let este = cx.weak_entity();
            let sitio = Sitio {
                deck: &self.deck,
                documento: Some(&este),
            };
            fila_lectura(&c, i, &sitio, &t, cx).into_any_element()
        } else {
            self.fila_texto(&c, i, &t, cx).into_any_element()
        };
        texto_sel::acabar(cx);
        r
    }

    fn fila_texto(&self, c: &Contenido, i: usize, t: &Tema, cx: &App) -> Div {
        let l = &c.lineas[i];
        let cifras = c
            .lineas
            .iter()
            .rev()
            .find_map(|l| l.numero)
            .unwrap_or(1)
            .to_string()
            .len()
            .max(3);
        let antes = if l.numero.is_some() { LINEA } else { "" };
        div()
            .flex()
            .min_h(px(ALTO_LINEA))
            .when(self.ajuste, |d| d.w_full())
            .pr(px(18.))
            .when(!self.numeros, |d| d.pl(px(18.)))
            .font_family(fuente::CODIGO)
            .text_size(px(texto::CODIGO.0))
            .line_height(px(ALTO_LINEA))
            .when(self.numeros, |d| {
                d.child(
                    div()
                        .flex_none()
                        .w(px(cifras as f32 * 7.3 + 30.))
                        .pr(px(14.))
                        .text_right()
                        .text_color(t.texto_3)
                        .children(l.numero.map(|n| n.to_string())),
                )
            })
            .child(
                pieza(c.texto[l.rango.clone()].to_owned())
                    .tras(antes, String::new())
                    .pintar(t, cx)
                    .map(|d| match self.ajuste {
                        true => d.flex_1().min_w_0(),
                        false => d.flex_none().whitespace_nowrap(),
                    }),
            )
    }

    fn barra(&self, t: &Tema, cx: &mut Context<Self>) -> Div {
        let hover = t.hover;
        let conmutador = |id: &'static str, nombre: &'static str, activo: bool| {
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
        };
        let md = self.tipo == Tipo::Markdown;
        let lectura = self.lectura();
        let hay_indice = self
            .contenido
            .as_ref()
            .is_some_and(|c| !c.titulos.is_empty());
        div()
            .flex_none()
            .h(px(34.))
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(12.))
            .border_b_1()
            .border_color(t.borde_suave)
            .when(md, |d| {
                d.child(
                    conmutador("doc-fuente", "Ver fuente", self.fuente).on_click(cx.listener(
                        |d, _, _, cx| {
                            d.fuente = !d.fuente;
                            // Las filas de una vista no son las de la otra.
                            Textos::de(cx).soltar_seleccion();
                            d.buscar(true, cx);
                            cx.notify();
                        },
                    )),
                )
            })
            .when(lectura && hay_indice, |d| {
                d.child(
                    conmutador("doc-indice", "Índice", self.indice).on_click(cx.listener(
                        |d, _, _, cx| {
                            d.indice = !d.indice;
                            d.bloques.remeasure();
                            cx.notify();
                        },
                    )),
                )
            })
            .when(!lectura, |d| {
                d.child(
                    conmutador("doc-numeros", "Números de línea", self.numeros).on_click(
                        cx.listener(|d, _, _, cx| {
                            d.numeros = !d.numeros;
                            d.lineas.remeasure();
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    conmutador("doc-ajuste", "Ajustar líneas", self.ajuste).on_click(cx.listener(
                        |d, _, _, cx| {
                            d.cambiar_ajuste();
                            cx.notify();
                        },
                    )),
                )
            })
            .child(div().flex_1())
            .when(self.falta, |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(texto::META.0))
                        .text_color(t.espera)
                        .child("Ya no está en el disco: se ve lo último que se leyó"),
                )
            })
            .child(
                boton_icono("doc-buscar", "ui/buscar.svg", 13., "Buscar (Ctrl F)", t)
                    .on_click(cx.listener(|d, _, w, cx| d.abrir_busqueda(w, cx))),
            )
    }

    /// Las dos vistas tienen su desplazamiento: se pasa de una a otra.
    fn cambiar_ajuste(&mut self) {
        let base = self.sin_ajuste.0.borrow().base_handle.clone();
        if self.ajuste {
            let i = self.lineas.logical_scroll_top().item_ix;
            base.set_offset(point(px(0.), px(-(i as f32) * ALTO_LINEA)));
        } else {
            self.lineas.scroll_to(ListOffset {
                item_ix: self.primera(),
                offset_in_item: px(0.),
            });
        }
        self.ajuste = !self.ajuste;
    }

    fn barra_busqueda(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let b = self.busqueda.as_ref()?;
        let vacia = b.campo.read(cx).texto().trim().is_empty();
        let cuenta = match b.hallazgos.len() {
            _ if vacia => String::new(),
            0 => "Sin resultados".into(),
            MAX_HALLAZGOS => format!("{} de más de {MAX_HALLAZGOS}", b.actual + 1),
            n => format!("{} de {n}", b.actual + 1),
        };
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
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
                .child(div().flex_1().min_w_0().child(b.campo.clone()))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(texto::META.0))
                        .text_color(t.texto_2)
                        .child(cuenta),
                )
                .child(
                    boton_icono("doc-antes", "ui/arriba.svg", 10., "Anterior (Arriba)", t)
                        .on_click(cx.listener(|d, _, _, cx| d.mover_busqueda(-1, cx))),
                )
                .child(
                    boton_icono("doc-luego", "ui/abajo.svg", 10., "Siguiente (Enter)", t)
                        .on_click(cx.listener(|d, _, _, cx| d.mover_busqueda(1, cx))),
                )
                .child(
                    boton_icono("doc-cierra", "ui/cerrar.svg", 9., "Cerrar (Esc)", t).on_click(
                        cx.listener(|d, _, w, cx| {
                            d.cerrar_busqueda(w, cx);
                        }),
                    ),
                ),
        )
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

/// `splice` deja arriba del todo lo que se estaba viendo si es lo que cambió.
fn cambiar(l: &ListState, n: usize, m: usize, (antes, despues): (usize, usize)) {
    let estaba = l.logical_scroll_top();
    l.splice(antes..n - despues, m - despues - antes);
    if m > 0 && (antes..n - despues).contains(&estaba.item_ix) {
        l.scroll_to(ListOffset {
            item_ix: estaba.item_ix.min(m - 1),
            ..estaba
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Tema>();
        if self.contenido.is_none() && self.fallo.is_none() {
            self.leer(cx);
        }
        Textos::de(cx).poner_hallazgos(self.busqueda.as_ref().map(|b| b.marcas.clone()));
        let cuerpo = match (&self.contenido, &self.fallo) {
            (_, Some(f)) => {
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
            }
            (None, None) => Self::centrado(&t).child("Leyendo el documento…"),
            (Some(c), None) => {
                let lectura = self.lectura();
                let n = c.cuantas(lectura);
                let fila =
                    |d: &mut Self, i: usize, _: &mut Window, cx: &mut Context<Self>| d.fila(i, cx);
                let lista = if n == 0 || c.texto.is_empty() {
                    Self::centrado(&t)
                        .child("El documento está vacío")
                        .into_any_element()
                } else if lectura {
                    list(self.bloques.clone(), cx.processor(fila))
                        .size_full()
                        .into_any_element()
                } else if self.ajuste {
                    list(self.lineas.clone(), cx.processor(fila))
                        .size_full()
                        .into_any_element()
                } else {
                    uniform_list(
                        "doc-lineas",
                        n,
                        cx.processor(|d, r: Range<usize>, _, cx| {
                            r.map(|i| d.fila(i, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .with_width_from_item(Some(c.mas_larga))
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .track_scroll(&self.sin_ajuste)
                    .size_full()
                    .into_any_element()
                };
                let indice =
                    (lectura && self.indice).then(|| self.indice_lateral(&c.clone(), &t, cx));
                div()
                    .size_full()
                    .flex()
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
                                        .update(cx, |x, cx| {
                                            x.menu_de_texto(DOCUMENTO, e.position, cx)
                                        })
                                        .ok();
                                }),
                            )
                            .child(lista),
                    )
                    .children(indice)
            }
        };
        div()
            .track_focus(&self.foco)
            .key_context("Documento")
            .on_action(cx.listener(|d, _: &campo::Copiar, _, cx| d.copiar(cx)))
            .on_action(
                cx.listener(|d, _: &campo::SeleccionarTodo, w, cx| d.seleccionar_todo(w, cx)),
            )
            .on_key_down(cx.listener(Self::tecla))
            .size_full()
            .flex()
            .flex_col()
            .bg(t.superficie)
            .child(self.barra(&t, cx))
            .children(self.barra_busqueda(&t, cx))
            .child(div().flex_1().min_h_0().child(cuerpo))
    }
}

pub fn atajos() -> Vec<KeyBinding> {
    let c = Some("Documento && !Campo");
    vec![
        KeyBinding::new("ctrl-c", campo::Copiar, c),
        KeyBinding::new("ctrl-a", campo::SeleccionarTodo, c),
    ]
}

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
            p.documentos.remove(0);
        }
        if i == p.documentos.len() {
            let cwd = p.cwd.clone();
            p.documentos
                .push(cx.new(|cx| Documento::nuevo(ruta, cwd, deck, cx)));
        }
        if let Some(l) = linea {
            p.documentos[i].update(cx, |d, cx| d.ir_a_linea(l, cx));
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
        let d = p.documentos.remove(i);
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
        self.guardar_disposicion(cx);
        cx.notify();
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
                    d.aviso = Some("Aquí se abren documentos .md, .markdown y .txt".into());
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
                    window.focus(&x.read(cx).foco.clone(), cx);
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
            Some(p.vista).filter(|_| p.documento.is_none()),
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
        let chips: Vec<(String, String)> = nombres(&rutas)
            .into_iter()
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
            (d.nombre(), d.ruta.display().to_string())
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
    struct Marco(Entity<Documento>);

    impl Render for Marco {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            Textos::de(cx).cuadro("p");
            div().size_full().child(self.0.clone())
        }
    }

    fn montar(cx: &mut TestAppContext, ruta: &Path) -> (Entity<Documento>, VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(Tema::claro());
            cx.set_global(Textos::default());
            cx.bind_keys(campo::atajos());
            cx.bind_keys(atajos());
        });
        let (ruta, cwd) = (ruta.to_owned(), ruta.parent().unwrap().to_owned());
        let (marco, v) = cx.add_window_view(|_, cx| {
            Marco(cx.new(|cx| Documento::nuevo(ruta, cwd, WeakEntity::new_invalid(), cx)))
        });
        v.simulate_resize(size(px(900.), px(600.)));
        v.run_until_parked();
        let d = v.read(|cx| marco.read(cx).0.clone());
        (d, v.clone())
    }

    fn cargado(ruta: &Path) -> Result<Contenido, Fallo> {
        cargar(ruta, ruta.parent().unwrap()).1
    }

    #[test]
    fn solo_son_documentos_los_de_texto() {
        for (n, t) in [
            ("a.md", Some(Tipo::Markdown)),
            ("A.MarkDown", Some(Tipo::Markdown)),
            ("a.TXT", Some(Tipo::Texto)),
            ("a.mdx", None),
            ("a.txt.exe", None),
            ("txt", None),
        ] {
            assert_eq!(tipo(Path::new(n)), t, "{n}");
            let ext = Path::new(n)
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase());
            assert_eq!(
                ext.is_some_and(|e| TIPOS.contains(&e.as_str())),
                t.is_some()
            );
        }
    }

    #[test]
    fn codificaciones() {
        let utf16 = |s: &str, de: fn(u16) -> [u8; 2]| s.encode_utf16().flat_map(de).collect();
        let con = |marca: &[u8], r: Vec<u8>| [marca, &r].concat();
        let s = "ñandú 🦤";
        for b in [
            s.as_bytes().to_vec(),
            con(&[0xef, 0xbb, 0xbf], s.into()),
            con(&[0xff, 0xfe], utf16(s, u16::to_le_bytes)),
            con(&[0xfe, 0xff], utf16(s, u16::to_be_bytes)),
        ] {
            assert_eq!(decodificar(&b).as_deref(), Some(s));
        }
        assert_eq!(decodificar(b"").as_deref(), Some(""));
        for malo in [
            &b"caf\xe9"[..],
            b"a\0b",
            b"\xff\xfea",
            b"\xff\xfe\x00\xd8",
            b"\x89PNG\r\n\x1a\n\0",
        ] {
            assert_eq!(decodificar(malo), None, "{malo:?}");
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
        let r = format!("{:?}", r.unwrap().bloques);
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
        assert_eq!(r.textos(true, 2)[0].texto(), "tres");
        assert_eq!(r.textos(true, 3)[0].texto(), "x.svg");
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
        let junto: Vec<String> = (0..4)
            .map(|i| r.textos(true, i)[0].texto().to_owned())
            .collect();
        assert_eq!(junto.join("\n"), codigo.join("\n"));
        assert_eq!(
            (4..7).map(|i| r.textos(true, i).len()).sum::<usize>(),
            131 * 2
        );

        let largo = "é".repeat(LARGO_LINEA * 2);
        let l = lineas(&format!("a\n{largo}\n\nb\n"));
        let n: Vec<_> = l.iter().filter_map(|l| l.numero).collect();
        assert_eq!(n, [1, 2, 3, 4]);
        assert!(l.iter().all(|l| l.rango.len() <= LARGO_LINEA));
        assert_eq!(lineas("").len(), 1);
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
                    Some(c.textos(true, i)),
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
        d.update(&mut v, |d, cx| {
            d.fuente = true;
            cx.notify();
        });
        v.simulate_keystrokes("ctrl-a ctrl-c");
        assert_eq!(
            v.read_from_clipboard().and_then(|c| c.text()).unwrap(),
            MD.trim_end()
        );
    }

    #[test]
    fn si_cambia_en_disco_se_recarga_donde_se_estaba_leyendo() {
        let c = Carpeta::nueva("recarga");
        let texto = |extra: &str| {
            let cuerpo: String = (0..400).map(|i| format!("línea {i}\n")).collect();
            format!("{extra}{cuerpo}")
        };
        let ruta = c.con("a.txt", texto(""));
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        let arriba = |v: &mut VisualTestContext| {
            d.read_with(v, |d, _| {
                let c = d.contenido.as_ref().unwrap();
                c.texto[c.lineas[d.primera()].rango.clone()].to_owned()
            })
        };
        let repasar = |v: &mut VisualTestContext| {
            d.update(v, |d, cx| d.vigilar(cx));
            v.run_until_parked();
        };
        for ajuste in [true, false] {
            std::fs::write(&ruta, texto("")).unwrap();
            repasar(&mut v);
            d.update(&mut v, |d, cx| {
                d.ajuste = ajuste;
                d.ir_a_linea(201, cx)
            });
            v.run_until_parked();
            assert_eq!(arriba(&mut v), "línea 200");
            std::fs::write(&ruta, texto("nueva\notra\n")).unwrap();
            repasar(&mut v);
            assert_eq!(arriba(&mut v), "línea 200", "ajuste {ajuste}");
            d.read_with(&v, |d, _| {
                assert_eq!(d.contenido.as_ref().unwrap().lineas.len(), 402)
            });
        }
        // Borrado se sigue viendo, y si vuelve se recarga.
        std::fs::remove_file(&ruta).unwrap();
        repasar(&mut v);
        d.read_with(&v, |d, _| assert!(d.falta && d.contenido.is_some()));
        std::fs::write(&ruta, "de vuelta").unwrap();
        repasar(&mut v);
        d.read_with(&v, |d, _| {
            assert!(!d.falta);
            assert_eq!(d.contenido.as_ref().unwrap().texto, "de vuelta");
        });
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
        v.update(|w, cx| d.update(cx, |d, cx| d.abrir_busqueda(w, cx)));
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
            assert_eq!(d.busqueda.as_ref().unwrap().actual, 2);
            assert!(d.primera() > 200);
        });
        v.simulate_keystrokes("enter");
        d.read_with(&v, |d, _| assert_eq!(d.primera(), 0));
        assert!(patron("a.b*").unwrap().is_match("xÁ.b*"));
        assert!(patron("  ").is_none());
    }

    #[test]
    fn los_enlaces_a_secciones_y_la_rueda_del_teclado() {
        let c = Carpeta::nueva("seccion");
        let ruta = c.con("a.md", format!("{}\n# Final\n\nfin\n", "x\n\n".repeat(200)));
        let mut cx = TestAppContext::single();
        let (d, mut v) = montar(&mut cx, &ruta);
        d.update(&mut v, |d, cx| d.ir_a_seccion("Final", cx));
        v.run_until_parked();
        d.read_with(&v, |d, _| assert!(d.primera() > 150));
        v.update(|w, cx| w.focus(&d.read(cx).foco.clone(), cx));
        v.simulate_keystrokes("home");
        d.read_with(&v, |d, _| assert_eq!(d.primera(), 0));
        v.simulate_keystrokes("pagedown");
        d.read_with(&v, |d, _| assert!(d.primera() > 5));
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
