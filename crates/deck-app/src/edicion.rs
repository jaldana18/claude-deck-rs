//! Lo que el editor de documentos necesita alrededor de `gpui_base::input`, que
//! pone el motor: codificaciones, guardado, formato, validación y colores.

use std::ffi::OsString;
use std::io::{self, Write};
use std::ops::Range;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui::{Context, FontStyle, FontWeight, HighlightStyle, SharedString, Window};
use gpui_base::input::{
    DiagnosticColors, EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputEditorStyle,
    InputHighlighter, Rope, RopeExt,
};
use windows_sys::Win32::Storage::FileSystem::{
    REPLACEFILE_IGNORE_ACL_ERRORS, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
};

use crate::presentacion::{Linea, Signo, limpiar, plural};
use crate::tema::Tema;

// ------------------------------------------------------------ codificación

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codificacion {
    Utf8,
    Utf8ConMarca,
    Utf16Le,
    Utf16Be,
}

/// Lo que hay que respetar al volver a escribir el archivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Formato {
    pub codificacion: Codificacion,
    pub crlf: bool,
}

impl Formato {
    pub fn nombre(self) -> String {
        let c = match self.codificacion {
            Codificacion::Utf8 => "UTF-8",
            Codificacion::Utf8ConMarca => "UTF-8 con BOM",
            Codificacion::Utf16Le => "UTF-16 LE",
            Codificacion::Utf16Be => "UTF-16 BE",
        };
        format!("{c} · {}", if self.crlf { "CRLF" } else { "LF" })
    }

    pub fn codificar(self, texto: &str) -> Vec<u8> {
        let con_crlf;
        let s = if self.crlf {
            con_crlf = texto.replace('\n', "\r\n");
            &con_crlf
        } else {
            texto
        };
        let utf16 = |marca: [u8; 2], de: fn(u16) -> [u8; 2]| {
            let mut r = marca.to_vec();
            r.extend(s.encode_utf16().flat_map(de));
            r
        };
        match self.codificacion {
            Codificacion::Utf8 => s.as_bytes().to_vec(),
            Codificacion::Utf8ConMarca => [&[0xef, 0xbb, 0xbf], s.as_bytes()].concat(),
            Codificacion::Utf16Le => utf16([0xff, 0xfe], u16::to_le_bytes),
            Codificacion::Utf16Be => utf16([0xfe, 0xff], u16::to_be_bytes),
        }
    }
}

/// UTF-8, o UTF-16 si lo dice su marca. `None` si no es texto. Los finales de
/// línea salen como `\n`; con varios mezclados, al guardar manda el más usado.
pub fn decodificar(b: &[u8]) -> Option<(String, Formato)> {
    let utf16 = |b: &[u8], de: fn([u8; 2]) -> u16| {
        let (pares, resto) = b.as_chunks::<2>();
        let u: Vec<u16> = pares.iter().map(|x| de(*x)).collect();
        String::from_utf16(&u).ok().filter(|_| resto.is_empty())
    };
    let utf8 = |b: &[u8]| std::str::from_utf8(b).ok().map(str::to_owned);
    let (s, codificacion) = match b {
        [0xff, 0xfe, r @ ..] => (utf16(r, u16::from_le_bytes)?, Codificacion::Utf16Le),
        [0xfe, 0xff, r @ ..] => (utf16(r, u16::from_be_bytes)?, Codificacion::Utf16Be),
        [0xef, 0xbb, 0xbf, r @ ..] => (utf8(r)?, Codificacion::Utf8ConMarca),
        _ => (utf8(b)?, Codificacion::Utf8),
    };
    if s.contains('\0') {
        return None;
    }
    let crlf = s.matches("\r\n").count();
    let formato = Formato {
        codificacion,
        crlf: crlf > 0 && crlf * 2 >= s.matches('\n').count(),
    };
    let s = if s.contains('\r') {
        s.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        s
    };
    Some((s, formato))
}

// ---------------------------------------------------------------- guardado

pub type Sello = (Option<SystemTime>, u64);

pub fn sello(ruta: &Path) -> Option<Sello> {
    let m = std::fs::metadata(ruta).ok().filter(|m| m.is_file())?;
    Some((m.modified().ok(), m.len()))
}

#[derive(Debug, PartialEq)]
pub enum FalloAlGuardar {
    /// Alguien lo cambió desde que se leyó.
    Cambiado,
    Error(String),
}

/// Escribe al lado y sustituye de una vez: si algo falla a medias, el archivo
/// sigue como estaba. `esperado` es el sello de lo que se leyó.
pub fn guardar(
    ruta: &Path,
    datos: &[u8],
    esperado: Option<Sello>,
) -> Result<Option<Sello>, FalloAlGuardar> {
    let fallo = |e: io::Error| FalloAlGuardar::Error(e.to_string());
    if protegido(ruta) {
        return Err(FalloAlGuardar::Error(
            "pertenece a los datos de Claude Deck".into(),
        ));
    }
    // A través de un enlace simbólico se cambia el archivo, no el enlace.
    let real = crate::abrir::real(ruta).unwrap_or_else(|_| ruta.to_owned());
    if protegido(&real) {
        return Err(FalloAlGuardar::Error(
            "pertenece a los datos de Claude Deck".into(),
        ));
    }
    let mut nombre = OsString::from(".");
    nombre.push(real.file_name().unwrap_or_default());
    nombre.push(format!(".{}.deck-tmp", std::process::id()));
    let temporal = real.with_file_name(nombre);
    let r = (|| {
        let mut f = std::fs::File::create(&temporal).map_err(fallo)?;
        f.write_all(datos).map_err(fallo)?;
        f.sync_all().map_err(fallo)?;
        drop(f);
        let ahora = sello(&real);
        if ahora.is_some() && ahora != esperado {
            return Err(FalloAlGuardar::Cambiado);
        }
        sustituir(&temporal, &real, ahora.is_some()).map_err(fallo)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&temporal);
    }
    r.map(|()| sello(&real))
}

fn sustituir(nuevo: &Path, ruta: &Path, existe: bool) -> io::Result<()> {
    if existe {
        let wide = |r: &Path| -> Vec<u16> { r.as_os_str().encode_wide().chain([0]).collect() };
        let (a, b) = (wide(ruta), wide(nuevo));
        // A diferencia de un renombrado, conserva los permisos y la fecha de
        // creación del original.
        // SAFETY: cadenas terminadas en cero que viven durante la llamada.
        let bien = unsafe {
            ReplaceFileW(
                a.as_ptr(),
                b.as_ptr(),
                std::ptr::null(),
                REPLACEFILE_IGNORE_ACL_ERRORS | REPLACEFILE_IGNORE_MERGE_ERRORS,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if bien != 0 {
            return Ok(());
        }
    }
    // Algunas unidades de red no tienen `ReplaceFile`.
    std::fs::rename(nuevo, ruta)
}

/// El estado de las dos versiones de la app no se edita a mano: lo reescriben.
pub fn protegido(ruta: &Path) -> bool {
    let ruta = ruta.to_string_lossy().to_lowercase().replace('/', "\\");
    std::env::var("APPDATA").is_ok_and(|a| {
        ["claude-deck", "claudedeckrs"]
            .iter()
            .any(|d| ruta.starts_with(&format!("{}\\{d}\\", a.to_lowercase())))
    })
}

// ------------------------------------------------------------------- JSON

#[derive(Clone, Debug, PartialEq)]
pub struct ErrorJson {
    /// Byte del texto.
    pub en: usize,
    pub mensaje: String,
}

/// Archivos `.json` en los que sus programas aceptan comentarios.
pub fn con_comentarios(ruta: &Path) -> bool {
    let nombre = ruta
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    nombre.ends_with(".jsonc")
        || nombre.starts_with("tsconfig")
        || nombre.starts_with("jsconfig")
        || ruta
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|c| c.eq_ignore_ascii_case(".vscode"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pieza {
    Signo(u8),
    Cadena,
    Valor,
    /// Hasta el final de la línea.
    Comentario,
    Bloque,
}

/// No valida: las comillas sin cerrar llegan hasta el final de la línea.
fn piezas(s: &str) -> Vec<(Range<usize>, Pieza)> {
    let b = s.as_bytes();
    let mut r = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let ini = i;
        let p = match b[i] {
            b' ' | b'\n' | b'\t' | b'\r' => {
                i += 1;
                continue;
            }
            c @ (b'{' | b'}' | b'[' | b']' | b',' | b':') => {
                i += 1;
                Pieza::Signo(c)
            }
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(b.len());
                while !s.is_char_boundary(i) {
                    i += 1;
                }
                Pieza::Cadena
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                i = s[i..].find('\n').map_or(b.len(), |n| i + n);
                Pieza::Comentario
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = s[i + 2..].find("*/").map_or(b.len(), |n| i + n + 4);
                Pieza::Bloque
            }
            _ => {
                while i < b.len() && !b" \n\t\r{}[],:\"/".contains(&b[i]) {
                    i += 1;
                }
                i = i.max(ini + 1);
                Pieza::Valor
            }
        };
        r.push((ini..i, p));
    }
    r
}

pub fn validar_json(s: &str, comentarios: bool) -> Result<(), ErrorJson> {
    if s.trim().is_empty() {
        return Ok(());
    }
    let limpio;
    let texto = if comentarios {
        // Se tapan con espacios para que las posiciones sigan valiendo.
        let mut b = s.as_bytes().to_vec();
        let ps = piezas(s);
        let utiles: Vec<_> = ps
            .iter()
            .filter(|(_, p)| !matches!(p, Pieza::Comentario | Pieza::Bloque))
            .collect();
        let mut tapar: Vec<Range<usize>> = ps
            .iter()
            .filter(|(_, p)| matches!(p, Pieza::Comentario | Pieza::Bloque))
            .map(|(r, _)| r.clone())
            .collect();
        for w in utiles.windows(3) {
            let (antes, cierre) = (w[0].1, w[2].1);
            if w[1].1 == Pieza::Signo(b',')
                && matches!(cierre, Pieza::Signo(b'}' | b']'))
                && !matches!(antes, Pieza::Signo(b',' | b'{' | b'[' | b':'))
            {
                tapar.push(w[1].0.clone());
            }
        }
        for r in tapar {
            b[r].iter_mut()
                .filter(|c| **c != b'\n')
                .for_each(|c| *c = b' ');
        }
        limpio = String::from_utf8(b).unwrap_or_default();
        &limpio
    } else {
        s
    };
    serde_json::from_str::<serde::de::IgnoredAny>(texto)
        .map(drop)
        .map_err(|e| {
            let desde = s
                .split_inclusive('\n')
                .take(e.line().saturating_sub(1))
                .map(str::len)
                .sum::<usize>();
            let fin = s[desde..].find('\n').map_or(s.len(), |n| desde + n);
            ErrorJson {
                en: s.floor_char_boundary((desde + e.column().saturating_sub(1)).min(fin)),
                mensaje: en_espanol(&e.to_string()),
            }
        })
}

fn en_espanol(e: &str) -> String {
    let e = e.split(" at line").next().unwrap_or(e);
    const MENSAJES: &[(&str, &str)] = &[
        ("expected `:`", "Falta «:» después de la clave"),
        ("expected `,` or `}`", "Falta «,» o «}»"),
        ("expected `,` or `]`", "Falta «,» o «]»"),
        ("EOF while parsing a string", "Falta cerrar las comillas"),
        ("EOF while parsing an object", "Falta cerrar con «}»"),
        ("EOF while parsing a list", "Falta cerrar con «]»"),
        ("EOF while parsing a value", "Falta un valor"),
        ("trailing comma", "Sobra la coma"),
        ("trailing characters", "Sobra texto después del final"),
        (
            "key must be a string",
            "La clave debe ir entre comillas dobles",
        ),
        ("expected value", "Aquí debe ir un valor"),
        ("expected ident", "Aquí debe ir true, false o null"),
        ("invalid number", "El número no es válido"),
        ("number out of range", "El número es demasiado grande"),
        ("invalid escape", "La secuencia con «\\» no es válida"),
        (
            "control character",
            "Hay un salto de línea o un tabulador dentro de las comillas",
        ),
        ("recursion limit exceeded", "Tiene demasiados niveles"),
    ];
    MENSAJES
        .iter()
        .find(|(x, _)| e.starts_with(x))
        .map_or_else(|| e.to_owned(), |(_, m)| (*m).to_owned())
}

/// Dos espacios por nivel. Solo cambia el espacio en blanco: el orden de las
/// claves, los números y los comentarios quedan como estaban.
pub fn formatear_json(s: &str, comentarios: bool) -> Result<String, ErrorJson> {
    validar_json(s, comentarios)?;
    let ps = piezas(s);
    let mut r = String::with_capacity(s.len() + s.len() / 4);
    let mut nivel = 0usize;
    let salto = |r: &mut String, nivel: usize| {
        if !r.is_empty() && !r.ends_with('\n') {
            r.push('\n');
        }
        r.extend(std::iter::repeat_n("  ", nivel));
    };
    for (i, (rango, p)) in ps.iter().enumerate() {
        let trozo = &s[rango.clone()];
        let anterior = i.checked_sub(1).map(|j| &ps[j]);
        let misma_linea = anterior.is_some_and(|(x, _)| !s[x.end..rango.start].contains('\n'));
        match p {
            Pieza::Comentario | Pieza::Bloque => {
                if misma_linea {
                    r.push(' ');
                } else {
                    salto(&mut r, nivel);
                }
                r += trozo.trim_end();
                continue;
            }
            Pieza::Signo(c @ (b'}' | b']')) => {
                nivel = nivel.saturating_sub(1);
                let vacio = matches!(anterior, Some((_, Pieza::Signo(b'{' | b'['))));
                if !vacio {
                    salto(&mut r, nivel);
                }
                r.push(*c as char);
                continue;
            }
            Pieza::Signo(b',') => r.push(','),
            Pieza::Signo(b':') => r += ": ",
            p => {
                let tras_clave = matches!(
                    ps[..i]
                        .iter()
                        .rev()
                        .find(|(_, p)| !matches!(p, Pieza::Comentario | Pieza::Bloque)),
                    Some((_, Pieza::Signo(b':')))
                );
                let tras_comentario = matches!(anterior, Some((_, Pieza::Comentario)));
                if !tras_clave || tras_comentario {
                    salto(&mut r, nivel);
                }
                r += trozo;
                if matches!(p, Pieza::Signo(_)) {
                    nivel += 1;
                }
            }
        }
    }
    if !r.is_empty() {
        r.push('\n');
    }
    Ok(r)
}

/// Quita los espacios del final de cada línea. En Markdown, dos tras un texto
/// son un salto de línea y dentro de un bloque de código son parte de él.
pub fn limpiar_finales(s: &str, markdown: bool) -> String {
    let mut en_codigo = false;
    let mut r: Vec<&str> = s
        .split('\n')
        .map(|l| {
            let corta = l.trim_end_matches([' ', '\t', '\r']);
            if markdown && es_valla(l) {
                en_codigo = !en_codigo;
            } else if markdown && en_codigo {
                return l;
            } else if markdown && !corta.is_empty() && l[corta.len()..].starts_with("  ") {
                return &l[..corta.len() + 2];
            }
            corta
        })
        .collect();
    while r.len() > 1 && r.last().is_some_and(|l| l.is_empty()) {
        r.pop();
    }
    let mut r = r.join("\n");
    if !r.is_empty() {
        r.push('\n');
    }
    r
}

fn es_valla(l: &str) -> bool {
    let l = l.trim_start();
    l.starts_with("```") || l.starts_with("~~~")
}

/// El único tramo que hay que cambiar para pasar de un texto a otro: así el
/// editor conserva el cursor y lo que se estaba viendo.
pub fn cambio<'a>(viejo: &str, nuevo: &'a str) -> Option<(Range<usize>, &'a str)> {
    if viejo == nuevo {
        return None;
    }
    let (a, b) = (viejo.as_bytes(), nuevo.as_bytes());
    let mut antes = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !viejo.is_char_boundary(antes) || !nuevo.is_char_boundary(antes) {
        antes -= 1;
    }
    let max = a.len().min(b.len()) - antes;
    let mut despues = (a.iter().rev().zip(b.iter().rev()))
        .take(max)
        .take_while(|(x, y)| x == y)
        .count();
    while !viejo.is_char_boundary(a.len() - despues) || !nuevo.is_char_boundary(b.len() - despues) {
        despues -= 1;
    }
    Some((antes..a.len() - despues, &nuevo[antes..b.len() - despues]))
}

/// De lo que hay en el disco a lo que hay en el editor.
pub fn diferencias(disco: &str, mio: &str) -> Vec<Linea> {
    let d = similar::TextDiff::configure()
        .timeout(Duration::from_secs(3))
        .diff_lines(disco, mio);
    let mut r = Vec::new();
    let mut ultima = 0;
    for grupo in d.grouped_ops(3) {
        let desde = grupo.first().map_or(0, |o| o.new_range().start);
        if desde > ultima {
            r.push(Linea {
                numero: None,
                signo: Signo::Salto,
                texto: format!(
                    "⋯ {}",
                    plural(desde - ultima, "línea igual", "líneas iguales")
                ),
            });
        }
        for c in grupo.iter().flat_map(|o| d.iter_changes(o)) {
            let signo = match c.tag() {
                similar::ChangeTag::Equal => Signo::Igual,
                similar::ChangeTag::Delete => Signo::Menos,
                similar::ChangeTag::Insert => Signo::Mas,
            };
            r.push(Linea {
                numero: c.new_index().or(c.old_index()).map(|n| n as u64 + 1),
                signo,
                texto: limpiar(c.value().trim_end_matches('\n')),
            });
        }
        ultima = grupo.last().map_or(0, |o| o.new_range().end);
    }
    r
}

// ----------------------------------------------------------------- colores

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lenguaje {
    Texto,
    Markdown,
    Json,
    Yaml,
    Toml,
    Env,
}

impl Lenguaje {
    /// Con el nombre que el motor asocia a su forma de comentar.
    pub fn clave(self) -> &'static str {
        match self {
            Lenguaje::Texto => "text",
            Lenguaje::Markdown => "markdown",
            Lenguaje::Json => "json",
            Lenguaje::Yaml => "yaml",
            Lenguaje::Toml => "toml",
            Lenguaje::Env => "bash",
        }
    }

    pub fn nombre(self) -> &'static str {
        match self {
            Lenguaje::Texto => "Texto",
            Lenguaje::Markdown => "Markdown",
            Lenguaje::Json => "JSON",
            Lenguaje::Yaml => "YAML",
            Lenguaje::Toml => "TOML",
            Lenguaje::Env => "Variables de entorno",
        }
    }

    fn de(clave: &str) -> Option<Lenguaje> {
        [
            Lenguaje::Markdown,
            Lenguaje::Json,
            Lenguaje::Yaml,
            Lenguaje::Toml,
            Lenguaje::Env,
        ]
        .into_iter()
        .find(|l| l.clave() == clave)
    }
}

const CLAVE: &str = "clave";
const CADENA: &str = "cadena";
const VALOR: &str = "valor";
const COMENTARIO: &str = "comentario";
const TITULO: &str = "titulo";
const CODIGO: &str = "codigo";

struct Colores(Tema);

impl HighlightStyleResolver for Colores {
    fn style(&self, nombre: &str) -> Option<HighlightStyle> {
        let t = &self.0;
        let color = match nombre {
            CLAVE | TITULO => t.acento,
            CADENA => t.terminado,
            VALOR => t.ejecutando,
            CODIGO => t.pensando,
            COMENTARIO => t.texto_2,
            _ => return None,
        };
        Some(HighlightStyle {
            color: Some(color.into()),
            font_weight: (nombre == TITULO).then_some(FontWeight::SEMIBOLD),
            font_style: (nombre == COMENTARIO).then_some(FontStyle::Italic),
            ..Default::default()
        })
    }
}

pub fn estilo(t: &Tema) -> InputEditorStyle {
    InputEditorStyle {
        foreground: t.texto.into(),
        muted_foreground: t.texto_3.into(),
        background: t.superficie.into(),
        border: t.borde.into(),
        // Se pinta por debajo del texto.
        selection: t.acento_suave.into(),
        caret: t.acento.into(),
        diagnostics: DiagnosticColors {
            error: t.error.into(),
            warning: t.espera.into(),
            info: t.acento.into(),
            hint: t.texto_2.into(),
        },
        highlight_styles: Arc::new(Colores(*t)),
        editor_invisible: Some(t.texto_3.into()),
        editor_active_line: Some(t.hover.into()),
        editor_gutter_background: None,
        fold_icon_renderer: None,
    }
}

/// Más larga no se colorea: se recorre entera aunque se vea un trozo.
const LINEA_MAX: usize = 20_000;
/// Hasta aquí se buscan pliegues y bloques de código en cada cambio.
const RECORRER_MAX: usize = 1024 * 1024;

/// Colorea solo las líneas que se ven. Lo único que depende de las anteriores
/// son los bloques de código de Markdown.
pub struct Resaltador {
    lenguaje: Lenguaje,
    texto: Rope,
    vallas: Vec<usize>,
}

impl Resaltador {
    pub fn para(clave: &str) -> Option<Box<dyn InputHighlighter>> {
        Some(Box::new(Resaltador {
            lenguaje: Lenguaje::de(clave)?,
            texto: Rope::new(),
            vallas: Vec::new(),
        }))
    }

    fn poner(&mut self, texto: &Rope) {
        self.texto = texto.clone();
        self.vallas.clear();
        if self.lenguaje == Lenguaje::Markdown && texto.len() <= RECORRER_MAX {
            let todo = texto.to_string();
            self.vallas = (todo.split('\n').enumerate())
                .filter(|(_, l)| es_valla(l))
                .map(|(i, _)| i)
                .collect();
        }
    }

    fn colorear(&self, fila: usize, l: &str) -> Vec<(Range<usize>, &'static str)> {
        match self.lenguaje {
            Lenguaje::Json => json(l),
            Lenguaje::Markdown => {
                let antes = self.vallas.partition_point(|v| *v < fila);
                if antes % 2 == 1 || self.vallas.get(antes) == Some(&fila) {
                    return vec![(0..l.len(), CODIGO)];
                }
                markdown(l)
            }
            Lenguaje::Yaml => claves(l, ':'),
            Lenguaje::Toml | Lenguaje::Env => claves(l, '='),
            Lenguaje::Texto => Vec::new(),
        }
    }
}

impl InputHighlighter for Resaltador {
    fn language(&self) -> SharedString {
        self.lenguaje.clave().into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        texto: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.poner(texto);
    }

    fn update_batch(
        &mut self,
        cambios: &[(InputEdit, Rope)],
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        if let Some((_, texto)) = cambios.last() {
            self.poner(texto);
        }
    }

    fn styles(
        &self,
        rango: &Range<usize>,
        estilos: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut r = Vec::new();
        let mut hecho = rango.start;
        let fin = rango.end.min(self.texto.len());
        let mut fila = self.texto.offset_to_point(rango.start.min(fin)).row;
        while hecho < fin && fila < self.texto.lines_len() {
            let desde = self.texto.line_start_offset(fila);
            if desde >= fin {
                break;
            }
            if self.texto.line_len(fila) <= LINEA_MAX {
                let l = self.texto.slice_line(fila).to_string();
                for (x, nombre) in self.colorear(fila, &l) {
                    let x = (x.start + desde).max(hecho)..(x.end + desde).min(fin);
                    if x.start >= x.end {
                        continue;
                    }
                    if x.start > hecho {
                        r.push((hecho..x.start, HighlightStyle::default()));
                    }
                    hecho = x.end;
                    r.push((x, estilos.style(nombre).unwrap_or_default()));
                }
            }
            fila += 1;
        }
        if hecho < rango.end {
            r.push((hecho..rango.end, HighlightStyle::default()));
        }
        r
    }

    fn fold_ranges(&self, texto: &Rope) -> Vec<FoldRange> {
        if self.lenguaje != Lenguaje::Json || texto.len() > RECORRER_MAX {
            return Vec::new();
        }
        pliegues(&texto.to_string())
    }
}

/// Un pliegue por línea: el de fuera, si empiezan varios en la misma.
fn pliegues(s: &str) -> Vec<FoldRange> {
    let mut abiertos = Vec::new();
    let mut r: Vec<FoldRange> = Vec::new();
    let (mut fila, mut hasta) = (0, 0);
    for (x, p) in piezas(s) {
        fila += s[hasta..x.start].matches('\n').count();
        hasta = x.start;
        match p {
            Pieza::Signo(b'{' | b'[') => abiertos.push(fila),
            Pieza::Signo(b'}' | b']') => {
                if let Some(ini) = abiertos.pop()
                    && fila > ini + 1
                {
                    r.push(FoldRange::new(ini, fila));
                }
            }
            _ => {}
        }
    }
    r.sort_by_key(|f| (f.start_line, std::cmp::Reverse(f.end_line)));
    r.dedup_by_key(|f| f.start_line);
    r
}

type Trozos = Vec<(Range<usize>, &'static str)>;

fn json(l: &str) -> Trozos {
    let ps = piezas(l);
    (ps.iter().enumerate())
        .filter_map(|(i, (r, p))| {
            let clase = match p {
                Pieza::Cadena => match ps.get(i + 1) {
                    Some((_, Pieza::Signo(b':'))) => CLAVE,
                    _ => CADENA,
                },
                Pieza::Valor => VALOR,
                Pieza::Comentario | Pieza::Bloque => COMENTARIO,
                Pieza::Signo(_) => return None,
            };
            Some((r.clone(), clase))
        })
        .collect()
}

/// `clave: valor` o `clave = valor`, con comentarios `#`.
fn claves(l: &str, signo: char) -> Trozos {
    let mut r = Vec::new();
    let sangria = l.len() - l.trim_start().len();
    let mut resto = sangria;
    if l[sangria..].starts_with('[') && signo == '=' {
        let fin = l.rfind(']').map_or(l.len(), |i| i + 1);
        return vec![(sangria..fin, TITULO)];
    }
    while l[resto..].starts_with("- ") {
        resto += 2;
    }
    if !l[resto..].starts_with('#')
        && let Some(n) = l[resto..].find(signo)
        && (signo == '=' || l[resto + n + 1..].is_empty() || l[resto + n + 1..].starts_with(' '))
        && !l[resto..resto + n].contains(['#', '{', '['])
    {
        r.push((resto..resto + n, CLAVE));
        resto += n + 1;
    }
    let b = l.as_bytes();
    let mut i = resto;
    while i < b.len() {
        match b[i] {
            b'#' if i == 0 || b[i - 1].is_ascii_whitespace() => {
                r.push((i..l.len(), COMENTARIO));
                break;
            }
            c @ (b'"' | b'\'') if i == 0 || !b[i - 1].is_ascii_alphanumeric() => {
                let fin = l[i + 1..]
                    .find(c as char)
                    .map_or(l.len(), |n| i + 1 + n + 1);
                r.push((i..fin, CADENA));
                i = fin;
            }
            c if c.is_ascii_alphanumeric() || c == b'-' || c >= 0x80 => {
                let fin = l[i..]
                    .find(|c: char| c.is_whitespace() || ",]}".contains(c))
                    .map_or(l.len(), |n| i + n);
                let x = &l[i..fin];
                if x.parse::<f64>().is_ok() || ["true", "false", "null", "yes", "no"].contains(&x) {
                    r.push((i..fin, VALOR));
                }
                i = fin.max(i + 1);
            }
            _ => i += 1,
        }
    }
    r
}

fn markdown(l: &str) -> Trozos {
    let corta = l.trim_start();
    let sangria = l.len() - corta.len();
    let nivel = corta.bytes().take_while(|c| *c == b'#').count();
    if (1..=6).contains(&nivel) && corta[nivel..].starts_with([' ', '\t']) {
        return vec![(0..l.len(), TITULO)];
    }
    if corta.starts_with('>') {
        return vec![(0..l.len(), COMENTARIO)];
    }
    let mut r = Vec::new();
    let marca = corta
        .find(' ')
        .filter(|n| {
            let m = &corta[..*n];
            ["-", "*", "+"].contains(&m)
                || (m.ends_with(['.', ')'])
                    && m.len() > 1
                    && m[..m.len() - 1].bytes().all(|c| c.is_ascii_digit()))
        })
        .map_or(0, |n| sangria + n);
    if marca > 0 {
        r.push((sangria..marca, CLAVE));
    }
    let mut i = marca.max(sangria);
    while let Some(n) = l[i..].find(['`', '[']) {
        let ini = i + n;
        let fin = if l[ini..].starts_with('`') {
            l[ini + 1..].find('`').map(|n| (ini + 1 + n + 1, CODIGO))
        } else {
            l[ini..]
                .find("](")
                .and_then(|m| l[ini + m..].find(')').map(|k| (ini + m + k + 1, CLAVE)))
        };
        i = match fin {
            Some((fin, clase)) => {
                r.push((ini..fin, clase));
                fin
            }
            None => ini + 1,
        };
    }
    r
}

pub fn fabrica() -> gpui_base::input::InputHighlighterFactory {
    Rc::new(Resaltador::para)
}

/// El motor toma algunos colores de su propio tema.
pub fn vestir(t: &Tema, cx: &mut gpui::App) {
    let g = gpui_base::Theme::global_mut(cx);
    g.scrollbar = crate::barra::tema(t);
    let c = &mut g.tokens.colors;
    c.background = t.superficie.into();
    c.surface = t.superficie.into();
    c.foreground = t.texto.into();
    c.surface_foreground = t.texto.into();
    c.muted = t.hundido.into();
    c.muted_foreground = t.texto_2.into();
    c.accent = t.hover.into();
    c.accent_foreground = t.texto.into();
    c.primary = t.acento.into();
    c.primary_foreground = t.sobre_color.into();
    c.destructive = t.error.into();
    c.border = t.borde.into();
    c.input = t.borde_fuerte.into();
    c.ring = t.acento.into();
    c.selection = t.acento_suave.into();
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn codificar_deja_los_bytes_como_estaban() {
        let utf16 = |s: &str, de: fn(u16) -> [u8; 2]| s.encode_utf16().flat_map(de).collect();
        let con = |marca: &[u8], r: Vec<u8>| [marca, &r].concat();
        for s in ["ñandú 🦤\r\notra\r\n", "a\nb", ""] {
            for b in [
                s.as_bytes().to_vec(),
                con(&[0xef, 0xbb, 0xbf], s.into()),
                con(&[0xff, 0xfe], utf16(s, u16::to_le_bytes)),
                con(&[0xfe, 0xff], utf16(s, u16::to_be_bytes)),
            ] {
                let (t, f) = decodificar(&b).unwrap();
                assert_eq!(t, s.replace('\r', ""));
                assert_eq!(f.codificar(&t), b);
            }
        }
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
    fn guardar_es_todo_o_nada() {
        let d = std::env::temp_dir().join(format!("deck-guardar-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let r = d.join("a.txt");
        let s = guardar(&r, b"uno", None).unwrap();
        assert_eq!(s, sello(&r));
        guardar(&r, b"dos dos", s).unwrap();
        // Con el sello de la primera vez ya no vale.
        assert_eq!(guardar(&r, b"tres", s), Err(FalloAlGuardar::Cambiado));
        assert_eq!(std::fs::read(&r).unwrap(), b"dos dos");
        let mut p = std::fs::metadata(&r).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&r, p.clone()).unwrap();
        assert!(matches!(
            guardar(&r, b"x", sello(&r)),
            Err(FalloAlGuardar::Error(_))
        ));
        assert_eq!(std::fs::read(&r).unwrap(), b"dos dos");
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        std::fs::set_permissions(&r, p).unwrap();
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(&d).unwrap();

        let v1 = Path::new(&std::env::var("APPDATA").unwrap()).join(r"Claude-Deck\no-existe.json");
        assert!(protegido(&v1));
        assert!(guardar(&v1, b"x", None).is_err() && !v1.exists());
    }

    #[test]
    fn json() {
        let s = "// a\n{\"z\":[],\"a\":{ },/* b */\"n\":1.50e3, // c\n\"l\":[true,{\"x\":\"á}\\\"\"},],}";
        assert!(validar_json(s, false).is_err());
        let f = formatear_json(s, true).unwrap();
        assert_eq!(
            f,
            "// a\n{\n  \"z\": [],\n  \"a\": {}, /* b */\n  \"n\": 1.50e3, // c\n  \"l\": [\n    true,\n    {\n      \"x\": \"á}\\\"\"\n    },\n  ],\n}\n"
        );
        assert_eq!(formatear_json(&f, true).unwrap(), f);
        for (s, en) in [
            ("{\"á\" 1}", 6),
            ("[1,\n2,,3]", 6),
            ("{\"a\":1", 5),
            ("[1] 2", 4),
        ] {
            assert_eq!(validar_json(s, false).unwrap_err().en, en, "{s}");
            assert!(formatear_json(s, false).is_err());
        }
        assert!(validar_json(" \n", false).is_ok());
        assert!(validar_json("[,]", true).is_err());
        assert!(con_comentarios(Path::new(r"C:\p\.vscode\settings.json")));
        assert!(!con_comentarios(Path::new(r"C:\p\package.json")));
    }

    #[test]
    fn limpiar_y_cambiar_lo_justo() {
        assert_eq!(limpiar_finales("a  \n\tb\t\n\n\n", false), "a\n\tb\n");
        assert_eq!(
            limpiar_finales("a   \nb \n  \n```\nx  \n```  \n", true),
            "a  \nb\n\n```\nx  \n```\n"
        );
        assert_eq!(limpiar_finales("", true), "");
        for (a, b) in [
            ("año", "aÑo"),
            ("aaa", "aa"),
            ("", "x"),
            ("x", ""),
            ("é", "è"),
            ("uno dos", "uno y dos"),
        ] {
            let (r, con) = cambio(a, b).unwrap();
            let mut s = a.to_owned();
            s.replace_range(r, con);
            assert_eq!(s, b);
        }
        assert_eq!(cambio("a", "a"), None);
    }
}
