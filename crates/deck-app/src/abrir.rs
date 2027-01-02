//! Abrir un archivo con la aplicación que le toca. Nunca pasa por un shell, y
//! nunca ejecuta nada: lo ejecutable se edita o se enseña en el Explorador.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use gpui::{prelude::*, *};
use serde_json::{Value, json};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::UI::Shell::{
    ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE, AssocIsDangerous, AssocQueryStringW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::app::{Deck, Menu};
use crate::barra::Desplazable as _;
use crate::capas::{marco, titulo_capa};
use crate::componentes::*;
use crate::documento;
use crate::registro::EnFondo;
use crate::rutas::Referencia;
use crate::tema::{Tema, espacio, radio, texto};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accion {
    /// En el visor de esta app; solo los documentos.
    Aqui,
    VsCode,
    Navegador,
    /// La aplicación asociada en Windows.
    Sistema,
    Explorador,
}

impl Accion {
    fn clave(self) -> &'static str {
        match self {
            Accion::Aqui => "deck",
            Accion::VsCode => "vscode",
            Accion::Navegador => "navegador",
            Accion::Sistema => "windows",
            Accion::Explorador => "explorador",
        }
    }

    fn de(clave: &str) -> Option<Accion> {
        ELEGIBLES
            .iter()
            .map(|(a, _)| *a)
            .find(|a| a.clave() == clave)
    }

    fn con(self) -> &'static str {
        match self {
            Accion::Aqui => "en Claude Deck",
            Accion::VsCode => "con VS Code",
            Accion::Navegador => "en el navegador",
            Accion::Sistema => "con su aplicación",
            Accion::Explorador => "en el Explorador",
        }
    }
}

const ELEGIBLES: [(Accion, &str); 5] = [
    (Accion::Aqui, "Claude Deck"),
    (Accion::VsCode, "VS Code"),
    (Accion::Navegador, "Navegador"),
    (Accion::Sistema, "Windows"),
    (Accion::Explorador, "Explorador"),
];

const DE_SERIE: [(&str, Accion, &[&str]); 8] = [
    (
        "Documentos",
        Accion::Aqui,
        &[
            "md", "markdown", "txt", "json", "jsonc", "yaml", "yml", "toml", "env",
        ],
    ),
    (
        "Código",
        Accion::VsCode,
        &[
            "rs",
            "ts",
            "tsx",
            "js",
            "jsx",
            "mjs",
            "cjs",
            "vue",
            "svelte",
            "py",
            "ipynb",
            "go",
            "java",
            "kt",
            "c",
            "h",
            "cpp",
            "hpp",
            "cs",
            "rb",
            "php",
            "swift",
            "dart",
            "lua",
            "sql",
            "css",
            "scss",
            "less",
            "html",
            "htm",
            "sh",
            "ps1",
            "psm1",
            "bat",
            "cmd",
            "vbs",
            "graphql",
            "proto",
            "prisma",
            "tf",
            "dockerfile",
        ],
    ),
    (
        "Texto y configuración",
        Accion::VsCode,
        &[
            "mdx",
            "log",
            "jsonl",
            "ini",
            "cfg",
            "conf",
            "xml",
            "lock",
            "diff",
            "patch",
            "gitignore",
            "editorconfig",
            "properties",
            "reg",
        ],
    ),
    ("PDF", Accion::Navegador, &["pdf"]),
    (
        "Imágenes",
        Accion::Sistema,
        &[
            "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "tiff", "avif",
        ],
    ),
    (
        "Office",
        Accion::Sistema,
        &[
            "docx", "doc", "xlsx", "xls", "pptx", "ppt", "csv", "odt", "ods",
        ],
    ),
    (
        "Audio y vídeo",
        Accion::Sistema,
        &[
            "mp3", "wav", "ogg", "flac", "m4a", "mp4", "mkv", "mov", "webm", "avi",
        ],
    ),
    (
        "Comprimidos",
        Accion::Sistema,
        &["zip", "7z", "rar", "gz", "tar"],
    ),
];

/// Lo que Windows ejecuta, instala o monta al abrirlo.
const EJECUTABLES: &[&str] = &[
    "exe",
    "com",
    "scr",
    "pif",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "psd1",
    "ps1xml",
    "psc1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "mjs",
    "cjs",
    "ws",
    "wsf",
    "wsh",
    "wsc",
    "sct",
    "hta",
    "msi",
    "msp",
    "mst",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "appinstaller",
    "appref-ms",
    "application",
    "gadget",
    "cpl",
    "msc",
    "dll",
    "ocx",
    "sys",
    "drv",
    "inf",
    "reg",
    "lnk",
    "url",
    "website",
    "scf",
    "library-ms",
    "search-ms",
    "searchconnector-ms",
    "settingcontent-ms",
    "theme",
    "themepack",
    "diagcab",
    "chm",
    "hlp",
    "jar",
    "jnlp",
    "py",
    "pyw",
    "pyc",
    "pyz",
    "pyzw",
    "rb",
    "pl",
    "php",
    "sh",
    "bash",
    "ahk",
    "au3",
    "iso",
    "img",
    "vhd",
    "vhdx",
    "ade",
    "adp",
    "mde",
    "accde",
    "xll",
    "xlam",
    "wll",
    "ppam",
    "rdp",
    "desklink",
    "mapimail",
    "vsix",
    "wsb",
    "xbap",
    "crx",
    "xpi",
];

/// Lo que el usuario cambió respecto a `DE_SERIE`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Asociaciones(BTreeMap<String, Accion>);

impl Asociaciones {
    pub const AJUSTE: &str = "asociaciones";

    pub fn leer(ajustes: &Value) -> Self {
        Asociaciones(
            ajustes
                .get(Self::AJUSTE)
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), Accion::de(v.as_str()?)?)))
                .collect(),
        )
    }

    fn a_json(&self) -> Value {
        json!(
            self.0
                .iter()
                .map(|(k, a)| (k.as_str(), a.clave()))
                .collect::<BTreeMap<_, _>>()
        )
    }

    fn poner(&mut self, tipo: &str, a: Accion) {
        if de_serie(tipo) == Some(a) {
            self.0.remove(tipo);
        } else {
            self.0.insert(tipo.to_owned(), a);
        }
    }

    fn elegida(&self, tipo: &str) -> Option<Accion> {
        self.0.get(tipo).copied().or_else(|| de_serie(tipo))
    }
}

fn de_serie(tipo: &str) -> Option<Accion> {
    DE_SERIE
        .iter()
        .find(|(_, _, e)| e.contains(&tipo))
        .map(|(_, a, _)| *a)
}

/// La extensión, o el nombre de los archivos que se conocen por él. Vacío: no
/// tiene.
pub fn tipo_de(ruta: &Path) -> String {
    let nombre = ruta
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if nombre == ".env" || nombre.starts_with(".env.") {
        return "env".into();
    }
    if nombre == "dockerfile" || nombre.starts_with("dockerfile.") {
        return "dockerfile".into();
    }
    match nombre.rsplit_once('.') {
        Some(("", solo)) => solo.to_owned(),
        Some((_, ext)) => ext.to_owned(),
        None => String::new(),
    }
}

fn ejecutable(ruta: &Path) -> bool {
    // Por el nombre real, no por `tipo_de`: `.env.exe` es un programa.
    let nombre = ruta
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let Some((_, ext)) = nombre.rsplit_once('.') else {
        return false;
    };
    let ext = ext.trim_end();
    let con_punto = a_wide(format!(".{ext}").as_ref());
    EJECUTABLES.contains(&ext)
        || std::env::var("PATHEXT").is_ok_and(|p| {
            p.split(';')
                .any(|x| x.trim_start_matches('.').eq_ignore_ascii_case(ext))
        })
        // SAFETY: cadena terminada en cero que vive durante la llamada.
        || unsafe { AssocIsDangerous(con_punto.as_ptr()) } != 0
}

/// Con qué se abre un archivo o carpeta que existe. `ruta` debe ser la real:
/// un enlace simbólico podría llamarse `.txt` y llevar a un programa.
fn decidir(
    ruta: &Path,
    es_carpeta: bool,
    aso: &Asociaciones,
    es_texto: impl Fn() -> bool,
) -> Accion {
    if es_carpeta {
        return Accion::Explorador;
    }
    let tipo = tipo_de(ruta);
    let editar_o_mostrar = || match es_texto() {
        true => Accion::VsCode,
        false => Accion::Explorador,
    };
    let elegida = match aso.elegida(&tipo) {
        Some(a) => a,
        None if tipo.is_empty() => editar_o_mostrar(),
        None => Accion::Sistema,
    };
    match elegida {
        Accion::Sistema | Accion::Navegador if ejecutable(ruta) => editar_o_mostrar(),
        Accion::Aqui if documento::tipo(ruta).is_none() => editar_o_mostrar(),
        a => a,
    }
}

fn parece_texto(ruta: &Path) -> bool {
    let mut b = Vec::new();
    std::fs::File::open(ruta)
        .and_then(|f| f.take(8192).read_to_end(&mut b))
        .is_ok()
        && !b.contains(&0)
}

/// La ruta real, sin enlaces simbólicos ni el prefijo `\\?\`, que muchas
/// aplicaciones no entienden.
pub fn real(ruta: &Path) -> std::io::Result<PathBuf> {
    let r = std::fs::canonicalize(ruta)?;
    let s = r.to_string_lossy();
    Ok(match s.strip_prefix(r"\\?\UNC\") {
        Some(x) => PathBuf::from(format!(r"\\{x}")),
        None => PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s)),
    })
}

fn a_wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn vscode() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    // En el PATH está `bin\code.cmd`, que pasaría por cmd.exe: se usa el
    // programa que hay en la carpeta de encima.
    let del_path = std::env::var_os("PATH").into_iter().flat_map(|p| {
        std::env::split_paths(&p)
            .filter(|d| d.join("code.cmd").is_file())
            .filter_map(|d| Some(d.parent()?.join("Code.exe")))
            .collect::<Vec<_>>()
    });
    del_path
        .chain(var("LOCALAPPDATA").map(|d| d.join(r"Programs\Microsoft VS Code\Code.exe")))
        .chain(
            ["ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(|v| Some(var(v)?.join(r"Microsoft VS Code\Code.exe"))),
        )
        .find(|p| p.is_file())
}

fn args_vscode(ruta: &Path, linea: Option<u32>, columna: Option<u32>) -> Vec<OsString> {
    let Some(l) = linea else {
        return vec![ruta.into()];
    };
    let mut destino = ruta.as_os_str().to_owned();
    destino.push(format!(":{l}"));
    if let Some(c) = columna {
        destino.push(format!(":{c}"));
    }
    vec!["-g".into(), destino]
}

fn navegador() -> Option<PathBuf> {
    let http = a_wide("http".as_ref());
    let mut b = [0u16; 1024];
    let mut n = b.len() as u32;
    // SAFETY: el búfer y su tamaño viven durante la llamada.
    let r = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_EXECUTABLE,
            http.as_ptr(),
            std::ptr::null(),
            b.as_mut_ptr(),
            &mut n,
        )
    };
    let fin = b.iter().position(|c| *c == 0)?;
    let p = PathBuf::from(String::from_utf16(&b[..fin]).ok()?);
    (r == 0 && p.is_file()).then_some(p)
}

fn url_de(ruta: &Path) -> String {
    let s = ruta.to_string_lossy().replace('\\', "/");
    let mut r = String::from(if s.starts_with("//") {
        "file:"
    } else {
        "file:///"
    });
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/:-_.~".contains(&b) {
            r.push(b as char);
        } else {
            r += &format!("%{b:02X}");
        }
    }
    r
}

fn explorador(argumento: &str) -> Result<(), String> {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    // El Explorador tiene su propia forma de leer las comillas. Una ruta de
    // Windows no puede contenerlas.
    Command::new(Path::new(&windows).join("explorer.exe"))
        .raw_arg(argumento)
        .spawn()
        .map(drop)
        .map_err(|e| format!("No se pudo abrir el Explorador: {e}"))
}

fn arg_mostrar(ruta: &Path) -> String {
    format!("/select,\"{}\"", ruta.display())
}

fn con_su_aplicacion(ruta: &Path) -> Result<(), String> {
    let (open, archivo) = (a_wide("open".as_ref()), a_wide(ruta.as_os_str()));
    // SAFETY: cadenas terminadas en cero que viven durante la llamada; COM se
    // cierra solo si se llegó a abrir en este hilo.
    let r = unsafe {
        let com = CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let r = ShellExecuteW(
            std::ptr::null_mut(),
            open.as_ptr(),
            archivo.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
        if com >= 0 {
            CoUninitialize();
        }
        r as usize
    };
    match r {
        33.. => Ok(()),
        31 => Err("Windows no tiene una aplicación para este tipo de archivo".into()),
        n => Err(format!("Windows no pudo abrirlo (error {n})")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Como {
    /// Con lo que corresponde a su tipo.
    Abrir,
    /// En el visor de esta app.
    Aqui,
    VsCode,
    Navegador,
    Mostrar,
}

/// Bloquea mientras Windows busca la aplicación: fuera del hilo de la interfaz.
/// Devuelve la ruta real si toca abrirla en el visor; con `visor` en falso, la
/// pestaña no lo tiene.
fn abrir(
    r: &Referencia,
    como: Como,
    aso: &Asociaciones,
    visor: bool,
) -> Result<Option<PathBuf>, String> {
    let ruta = real(&r.ruta).map_err(|_| format!("Ya no existe {}", r.ruta.display()))?;
    let es_carpeta = ruta.is_dir();
    let accion = match como {
        Como::Abrir => decidir(&ruta, es_carpeta, aso, || parece_texto(&ruta)),
        Como::Aqui if documento::tipo(&ruta).is_some() => Accion::Aqui,
        Como::Aqui | Como::VsCode => Accion::VsCode,
        Como::Navegador if ejecutable(&ruta) => Accion::Explorador,
        Como::Navegador => Accion::Navegador,
        Como::Mostrar => return explorador(&arg_mostrar(&ruta)).map(|_| None),
    };
    let accion = match accion {
        Accion::Aqui if visor => return Ok(Some(ruta)),
        Accion::Aqui => Accion::VsCode,
        a => a,
    };
    lanzar(accion, &ruta, es_carpeta, r).map(|_| None)
}

fn lanzar(accion: Accion, ruta: &Path, es_carpeta: bool, r: &Referencia) -> Result<(), String> {
    match accion {
        Accion::Aqui | Accion::VsCode => {
            let Some(code) = vscode() else {
                explorador(&arg_mostrar(ruta))?;
                return Err("No se encontró VS Code: se muestra en el Explorador".into());
            };
            Command::new(code)
                .args(args_vscode(ruta, r.linea, r.columna))
                // Heredada de un terminal de VS Code, lo arrancaría como Node.
                .env_remove("ELECTRON_RUN_AS_NODE")
                .spawn()
                .map(drop)
                .map_err(|e| format!("No se pudo abrir VS Code: {e}"))
        }
        Accion::Navegador => match navegador() {
            Some(n) => Command::new(n)
                .arg(url_de(ruta))
                .spawn()
                .map(drop)
                .map_err(|e| format!("No se pudo abrir el navegador: {e}")),
            None => con_su_aplicacion(ruta),
        },
        Accion::Sistema => con_su_aplicacion(ruta),
        Accion::Explorador if es_carpeta => explorador(&format!("\"{}\"", ruta.display())),
        Accion::Explorador => explorador(&arg_mostrar(ruta)),
    }
}

impl Deck {
    pub fn abrir_ruta(&mut self, r: Referencia, como: Como, cx: &mut Context<Self>) {
        self.menu = None;
        let aso = self.asociaciones.clone();
        let Some((id, visor)) = self.actual().map(|p| (p.id.clone(), p.tiene_visor())) else {
            return;
        };
        let linea = r.linea;
        let tarea = cx
            .background_executor()
            .en_fondo(async move { abrir(&r, como, &aso, visor) });
        cx.spawn(async move |this, cx| {
            let r = tarea.await;
            this.update(cx, |d, cx| match r {
                Ok(Some(ruta)) => d.abrir_documento(&id, ruta, linea, cx),
                Ok(None) => {}
                Err(e) => {
                    d.aviso = Some(e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn menu_de_ruta(&mut self, r: Referencia, en: Point<Pixels>, cx: &mut Context<Self>) {
        self.ruta_menu = Some(r);
        self.menu = Some(Menu::Ruta(en));
        cx.notify();
    }

    fn asociar(&mut self, tipo: &str, a: Accion, cx: &mut Context<Self>) {
        self.asociaciones.poner(tipo, a);
        self.ajustar(Asociaciones::AJUSTE, self.asociaciones.a_json());
        cx.notify();
    }

    pub fn menu_ruta(&self, t: &Tema, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Menu::Ruta(en)) = self.menu else {
            return None;
        };
        let r = self.ruta_menu.as_ref()?;
        let hover = t.hover;
        let es_carpeta = r.ruta.is_dir();
        let tipo = tipo_de(&r.ruta);
        let peligro = ejecutable(&r.ruta);
        let fila = |id: &'static str, nombre: String| {
            div()
                .id(id)
                .h(px(28.))
                .flex()
                .items_center()
                .px(px(10.))
                .rounded(radio::CONTROL)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(nombre)
        };
        let accion = decidir(&r.ruta, es_carpeta, &self.asociaciones, || {
            parece_texto(&r.ruta)
        });
        let orden = |id, nombre: String, como: Como, cx: &mut Context<Self>| {
            let r = r.clone();
            fila(id, nombre)
                .on_click(cx.listener(move |d, _, _, cx| d.abrir_ruta(r.clone(), como, cx)))
        };
        let copia = r.ruta.display().to_string();
        let raya = || div().h(px(1.)).my(px(4.)).bg(t.borde_suave);
        let menu = div()
            .occlude()
            .w(px(300.))
            .p(px(4.))
            .rounded(radio::TARJETA)
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .shadow_lg()
            .child(
                mono(copia.clone())
                    .px(px(10.))
                    .py(px(5.))
                    .truncate()
                    .text_size(px(texto::ATAJO.0))
                    .text_color(t.texto_2),
            )
            .child(orden(
                "r-abrir",
                format!("Abrir {}", accion.con()),
                Como::Abrir,
                cx,
            ))
            .when(
                accion != Accion::Aqui && !es_carpeta && documento::tipo(&r.ruta).is_some(),
                |d| d.child(orden("r-aqui", "Abrir aquí".into(), Como::Aqui, cx)),
            )
            .when(accion != Accion::VsCode, |d| {
                d.child(orden(
                    "r-code",
                    "Abrir con VS Code".into(),
                    Como::VsCode,
                    cx,
                ))
            })
            .when(
                accion != Accion::Navegador
                    && matches!(tipo.as_str(), "html" | "htm" | "svg" | "pdf"),
                |d| {
                    d.child(orden(
                        "r-web",
                        "Ver en navegador".into(),
                        Como::Navegador,
                        cx,
                    ))
                },
            )
            .when(es_carpeta || accion != Accion::Explorador, |d| {
                d.child(orden(
                    "r-mostrar",
                    "Mostrar en el Explorador".into(),
                    Como::Mostrar,
                    cx,
                ))
            })
            .child(fila("r-copiar", "Copiar ruta".into()).on_click(cx.listener(
                move |d, _, _, cx| {
                    d.menu = None;
                    copiar("ruta", copia.clone(), cx);
                    cx.notify();
                },
            )))
            .when(!es_carpeta && !tipo.is_empty(), |d| {
                d.child(raya())
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .text_size(px(12.))
                            .text_color(t.texto_2)
                            .child(format!("Abrir siempre «{tipo}» con")),
                    )
                    .child(div().px(px(6.)).pb(px(4.)).child(self.selector(
                        tipo.clone(),
                        peligro,
                        t,
                        cx,
                    )))
            });
        Some(
            deferred(anchored().position(en).snap_to_window().child(menu))
                .with_priority(2)
                .into_any_element(),
        )
    }

    fn selector(
        &self,
        tipo: String,
        peligro: bool,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let deck = cx.weak_entity();
        let opciones: Vec<_> = ELEGIBLES
            .into_iter()
            .filter(|(a, _)| *a != Accion::Aqui || documento::TIPOS.contains(&tipo.as_str()))
            .filter(|(a, _)| !peligro || matches!(a, Accion::VsCode | Accion::Explorador))
            .collect();
        let activa = self.asociaciones.elegida(&tipo).unwrap_or(match peligro {
            true => Accion::Explorador,
            false => Accion::Sistema,
        });
        div()
            .id(SharedString::from(format!("aso-{tipo}")))
            .flex()
            .text_size(px(12.))
            .child(segmentos("aso", &opciones, activa, t, move |a, _, cx| {
                deck.update(cx, |d, cx| d.asociar(&tipo, a, cx)).ok();
            }))
    }

    pub fn panel_asociaciones(&self, t: &Tema, cx: &mut Context<Self>) -> Div {
        let peligroso = |x: &str| ejecutable(Path::new(&format!("a.{x}")));
        let conocidos = |x: &String| de_serie(x).is_some();
        let propios: Vec<String> = self
            .asociaciones
            .0
            .keys()
            .filter(|x| !conocidos(x))
            .cloned()
            .collect();
        let mut grupos: Vec<(&str, Vec<String>)> = DE_SERIE
            .iter()
            .map(|(n, _, e)| (*n, e.iter().map(|x| x.to_string()).collect()))
            .collect();
        if !propios.is_empty() {
            grupos.insert(0, ("Añadidos por ti", propios));
        }
        marco(620., t)
            .track_focus(&self.foco)
            .mt(px(80.))
            .child(titulo_capa("Con qué se abre cada archivo", t, cx))
            .child(
                div()
                    .px(espacio::E7)
                    .pb(espacio::E4)
                    .text_color(t.texto_2)
                    .child(
                        "Al hacer clic en una ruta del chat. Para añadir otro tipo, haz clic \
                         derecho en una de sus rutas. Lo que se puede ejecutar solo se edita o \
                         se muestra.",
                    ),
            )
            .child(
                div()
                    .id("asociaciones")
                    .max_h(px(480.))
                    .overflow_y_scroll()
                    .px(espacio::E7)
                    .pb(espacio::E6)
                    .children(grupos.into_iter().map(|(nombre, tipos)| {
                        div()
                            .pt(espacio::E4)
                            .child(
                                div()
                                    .pb(px(4.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(nombre),
                            )
                            .children(tipos.into_iter().map(|x| {
                                let peligro = peligroso(&x);
                                div()
                                    .h(px(36.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(mono(x.clone()).text_size(px(12.)))
                                    .child(self.selector(x, peligro, t, cx))
                            }))
                    }))
                    .con_barra(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn con(nombre: &str, aso: &Asociaciones, texto: bool) -> Accion {
        decidir(&Path::new(r"C:\p").join(nombre), false, aso, || texto)
    }

    #[test]
    fn cada_tipo_va_a_su_sitio() {
        let a = Asociaciones::default();
        for n in [
            "a.rs",
            "a.TS",
            "a.tsx",
            "a.js",
            "a.py",
            "a.jsonl",
            "a.mdx",
            "a.sql",
            "a.css",
            "a.html",
            "Dockerfile",
            "Dockerfile.dev",
            ".gitignore",
            "LICENSE",
            "a.ps1",
            "a.bat",
        ] {
            assert_eq!(con(n, &a, true), Accion::VsCode, "{n}");
        }
        for n in [
            "a.md",
            "A.MARKDOWN",
            "a.txt",
            "package.json",
            "a.yaml",
            "a.toml",
            ".env",
            ".env.local",
        ] {
            assert_eq!(con(n, &a, true), Accion::Aqui, "{n}");
        }
        assert_eq!(con("a.pdf", &a, false), Accion::Navegador);
        for n in [
            "a.png", "a.docx", "a.xlsx", "a.pptx", "a.mp3", "a.mp4", "a.raro",
        ] {
            assert_eq!(con(n, &a, false), Accion::Sistema, "{n}");
        }
        assert_eq!(con("binario", &a, false), Accion::Explorador);
        assert_eq!(
            decidir(Path::new(r"C:\p\a.rs"), true, &a, || true),
            Accion::Explorador
        );
    }

    #[test]
    fn nada_ejecutable_se_abre_aunque_se_pida() {
        let mut a = Asociaciones::default();
        let tipos = EJECUTABLES.iter().copied().chain(["env"]);
        for x in tipos.clone() {
            for forzada in [Accion::Sistema, Accion::Navegador] {
                a.0.insert(x.into(), forzada);
                for texto in [true, false] {
                    let r = con(&format!("a.{x}"), &a, texto);
                    if x != "env" {
                        assert!(
                            matches!(r, Accion::VsCode | Accion::Explorador),
                            "{x}: {r:?}"
                        );
                    }
                }
            }
        }
        // Con disfraz.
        for n in [
            "factura.pdf.exe",
            "FOTO.PNG.ScR",
            ".env.exe",
            ".env.bat",
            "dockerfile.cmd",
            "a.exe ",
        ] {
            let r = con(n, &a, false);
            assert!(
                matches!(r, Accion::VsCode | Accion::Explorador),
                "{n}: {r:?}"
            );
        }
        for n in ["a.exe", "a.msi", "a.lnk"] {
            assert_eq!(con(n, &Asociaciones::default(), false), Accion::Explorador);
        }
    }

    #[test]
    fn un_enlace_simbolico_se_juzga_por_su_destino() {
        let d = std::env::temp_dir().join(format!("deck-abrir-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("programa.exe");
        std::fs::write(&exe, [0u8, 1]).unwrap();
        let r = real(&d.join(".").join("PROGRAMA.EXE")).unwrap();
        assert!(!r.to_string_lossy().starts_with(r"\\?\"));
        assert!(r.ends_with("programa.exe"));
        // Crear enlaces exige un permiso que puede faltar.
        let foto = d.join("foto.png");
        if std::os::windows::fs::symlink_file(&exe, &foto).is_ok() {
            let r = real(&foto).unwrap();
            assert_eq!(
                decidir(&r, false, &Asociaciones::default(), || false),
                Accion::Explorador
            );
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn los_argumentos_van_separados_y_enteros() {
        let r = Path::new(r"C:\Mis cosas\a & b, c.rs");
        assert_eq!(args_vscode(r, None, None), [r.as_os_str()]);
        assert_eq!(
            args_vscode(r, Some(12), Some(3)),
            ["-g", r"C:\Mis cosas\a & b, c.rs:12:3"]
        );
        assert_eq!(
            args_vscode(r, Some(12), None)[1],
            r"C:\Mis cosas\a & b, c.rs:12"
        );
        assert_eq!(arg_mostrar(r), "/select,\"C:\\Mis cosas\\a & b, c.rs\"");
        assert_eq!(
            url_de(Path::new(r"C:\año #1\50%.html")),
            "file:///C:/a%C3%B1o%20%231/50%25.html"
        );
    }

    #[test]
    fn lo_asociado_se_guarda_y_lo_de_serie_no_ocupa() {
        let mut a = Asociaciones::default();
        a.poner("pdf", Accion::Sistema);
        a.poner("raro", Accion::VsCode);
        a.poner("md", Accion::Navegador);
        a.poner("md", Accion::Aqui);
        let v = json!({ Asociaciones::AJUSTE: a.a_json() });
        assert_eq!(
            v["asociaciones"],
            json!({"pdf": "windows", "raro": "vscode"})
        );
        assert_eq!(Asociaciones::leer(&v), a);
        assert_eq!(con("a.pdf", &a, false), Accion::Sistema);
        assert_eq!(con("a.raro", &a, false), Accion::VsCode);
        assert_eq!(Asociaciones::leer(&Value::Null), Asociaciones::default());
    }
}
