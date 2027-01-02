//! Actualización desde las Releases públicas de `jaldana18/claude-deck`, las
//! mismas que consulta la v1. El instalador que descarga hace el reemplazo.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use gpui::{prelude::*, *};
use serde_json::Value;
use sha2::{Digest, Sha256};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

use crate::app::{Deck, Pestana};
use crate::componentes::*;
use crate::presentacion::{fecha_completa, plural};
use crate::registro::EnFondo;
use crate::tema::{Tema, fuente};
use crate::ventana::franja_aviso;

const CONSULTA: &str = "https://api.github.com/repos/jaldana18/claude-deck/releases/latest";
const DESCARGAS: &str = "https://github.com/jaldana18/claude-deck/releases/download/";
const PRIMERA: Duration = Duration::from_secs(15);
const CADA: Duration = Duration::from_secs(4 * 60 * 60);
const SIN_VENTANA: u32 = 0x0800_0000;

#[derive(Clone, Debug, PartialEq)]
pub struct Novedad {
    pub version: String,
    url: String,
    tamano: u64,
    /// En hexadecimal, si GitHub lo publica.
    sha256: Option<String>,
}

#[derive(Default)]
pub enum Actualizacion {
    #[default]
    Nada,
    Disponible(Novedad),
    Descargando(Novedad),
}

fn version_de(texto: &str) -> Option<[u32; 3]> {
    let mut partes = texto.trim().trim_start_matches('v').split('.');
    let mut n = || {
        let p = partes.next()?;
        p.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| p.parse().ok())?
    };
    let v = [n()?, n()?, n()?];
    partes.next().is_none().then_some(v)
}

fn actual() -> String {
    // Para ver el aviso sin publicar nada.
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("DECK_VERSION") {
        return v;
    }
    env!("CARGO_PKG_VERSION").into()
}

/// La Release, si es más nueva que `actual` y trae instalador.
fn novedad(release: &Value, actual: &str) -> Option<Novedad> {
    let version = version_de(release["tag_name"].as_str()?)?;
    if version <= version_de(actual)? {
        return None;
    }
    let version = version.map(|n| n.to_string()).join(".");
    let nombre = format!("ClaudeDeck-Setup-{version}.exe");
    let a = release["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"].as_str() == Some(&nombre))?;
    let url = a["browser_download_url"].as_str()?;
    url.starts_with(DESCARGAS).then(|| Novedad {
        url: url.to_owned(),
        tamano: a["size"].as_u64().unwrap_or(0),
        sha256: a["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .map(str::to_lowercase),
        version,
    })
}

/// El `curl` de Windows: trae TLS y los certificados del sistema.
fn curl(args: &[&str]) -> io::Result<Vec<u8>> {
    let sistema = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let r = Command::new(Path::new(&sistema).join(r"System32\curl.exe"))
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--user-agent",
            "claude-deck-updater",
        ])
        .args(args)
        .creation_flags(SIN_VENTANA)
        .output()?;
    if r.status.success() {
        return Ok(r.stdout);
    }
    let detalle = String::from_utf8_lossy(&r.stderr).trim().to_owned();
    Err(io::Error::other(detalle))
}

fn consultar() -> io::Result<Option<Novedad>> {
    let r = curl(&[
        "--max-time",
        "20",
        "--header",
        "Accept: application/vnd.github+json",
        CONSULTA,
    ])?;
    let v = serde_json::from_slice(&r).map_err(io::Error::other)?;
    Ok(novedad(&v, &actual()))
}

fn descargar(n: &Novedad) -> io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("ClaudeDeck-actualizacion");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let ruta = dir.join(format!("ClaudeDeck-Setup-{}.exe", n.version));
    let destino = ruta.to_string_lossy();
    curl(&["--max-time", "900", "--output", &destino, &n.url])?;
    comprobar(&std::fs::read(&ruta)?, n)?;
    Ok(ruta)
}

fn comprobar(datos: &[u8], n: &Novedad) -> io::Result<()> {
    let entero = datos.starts_with(b"MZ") && (n.tamano == 0 || datos.len() as u64 == n.tamano);
    let resumen: String = Sha256::digest(datos)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !entero || n.sha256.as_ref().is_some_and(|s| *s != resumen) {
        return Err(io::Error::other("la descarga llegó dañada"));
    }
    Ok(())
}

/// La hora en que se enlazó este ejecutable, que va en su cabecera PE: una
/// constante de compilación se quedaría vieja en las compilaciones parciales.
fn compilada_ms() -> u64 {
    // SAFETY: Windows deja mapeada la cabecera del ejecutable mientras corre, y
    // en 0x3c está el desplazamiento de la firma PE.
    let segundos = unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        let pe = base.add(0x3c).cast::<u32>().read_unaligned() as usize;
        base.add(pe + 8).cast::<u32>().read_unaligned()
    };
    segundos as u64 * 1000
}

/// La pista de la versión se puede tocar: lleva el botón de buscar.
struct PistaVersion(WeakEntity<Deck>);

impl Render for PistaVersion {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Tema>();
        let pendiente = self
            .0
            .upgrade()
            .and_then(|d| d.read(cx).version_pendiente());
        let deck = self.0.clone();
        div()
            .w(px(230.))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded(px(8.))
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .shadow_md()
            .text_color(t.texto_2)
            .font_family(fuente::INTERFAZ)
            .text_size(px(12.))
            .line_height(px(16.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.texto)
                    .child(format!("Claude Deck {}", actual())),
            )
            .child(format!("Compilada el {}", fecha_completa(compilada_ms())))
            .children(pendiente.as_ref().map(|v| {
                div()
                    .text_color(t.acento)
                    .child(format!("Hay una versión nueva: {v}"))
            }))
            .child(
                boton_secundario(
                    "buscar-version",
                    if pendiente.is_some() {
                        "Ver la actualización"
                    } else {
                        "Buscar actualizaciones"
                    },
                    26.,
                    &t,
                )
                .mt(px(4.))
                .on_click(move |_, _, cx| {
                    deck.update(cx, |d, cx| d.buscar_actualizacion(true, cx))
                        .ok();
                }),
            )
    }
}

impl Deck {
    /// Sigue pendiente aunque se haya cerrado su franja.
    fn version_pendiente(&self) -> Option<String> {
        match &self.actualizacion {
            Actualizacion::Disponible(n) | Actualizacion::Descargando(n) => Some(n.version.clone()),
            Actualizacion::Nada => self.version_descartada.clone(),
        }
    }

    pub fn ficha_version(&self, t: &Tema, cx: &mut Context<Self>) -> Stateful<Div> {
        let pendiente = self.version_pendiente();
        let (acento, texto) = (t.acento, t.texto);
        let deck = cx.weak_entity();
        div()
            .id("version")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.))
            .cursor_pointer()
            .hover(move |s| s.text_color(texto))
            .child(format!("v{}", actual()))
            .children(pendiente.map(|v| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_color(acento)
                    .font_weight(FontWeight::MEDIUM)
                    .child(div().size(px(6.)).rounded_full().bg(acento))
                    .child(format!("{v} disponible"))
            }))
            .hoverable_tooltip(move |_, cx| cx.new(|_| PistaVersion(deck.clone())).into())
            .on_click(cx.listener(|d, _, _, cx| d.buscar_actualizacion(true, cx)))
    }

    pub fn vigilar_versiones(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut espera = PRIMERA;
            loop {
                cx.background_executor().timer(espera).await;
                espera = CADA;
                if this
                    .update(cx, |d, cx| d.buscar_actualizacion(false, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Sin `pedida`, solo dice algo si hay versión nueva: no tener red no es
    /// asunto del usuario.
    pub fn buscar_actualizacion(&mut self, pedida: bool, cx: &mut Context<Self>) {
        if matches!(self.actualizacion, Actualizacion::Descargando(_)) {
            return;
        }
        let tarea = cx.background_executor().en_fondo(async { consultar() });
        cx.spawn(async move |this, cx| {
            let r = tarea.await;
            this.update(cx, |d, cx| {
                match r {
                    Ok(Some(n)) => {
                        let descartada = d.version_descartada.as_ref() == Some(&n.version);
                        if !matches!(d.actualizacion, Actualizacion::Descargando(_))
                            && (pedida || !descartada)
                        {
                            d.actualizacion = Actualizacion::Disponible(n);
                        }
                    }
                    Ok(None) if pedida => {
                        d.aviso = Some(format!("Ya tienes la última versión ({})", actual()))
                    }
                    Err(e) if pedida => {
                        d.aviso = Some(format!("No se pudo buscar actualizaciones: {e}"))
                    }
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn actualizar(&mut self, cx: &mut Context<Self>) {
        let Actualizacion::Disponible(n) = &self.actualizacion else {
            return;
        };
        let n = n.clone();
        if self.falta_guardar(cx) {
            return;
        }
        self.actualizacion = Actualizacion::Descargando(n.clone());
        cx.notify();
        let de_vuelta = n.clone();
        let tarea = cx
            .background_executor()
            .en_fondo(async move { descargar(&n) });
        cx.spawn(async move |this, cx| {
            let r = tarea.await;
            this.update(cx, |d, cx| {
                // El instalador espera a que esta app se cierre, así que no se
                // lanza hasta que pueda cerrarse.
                if r.is_ok() && d.falta_guardar(cx) {
                    d.actualizacion = Actualizacion::Disponible(de_vuelta);
                    return;
                }
                let lanzado = r.and_then(|ruta| {
                    let mut c = Command::new(ruta);
                    c.args(["/S", "--force-run"]).spawn().map(drop)
                });
                match lanzado {
                    Ok(()) => {
                        d.despedir(cx);
                        cx.quit()
                    }
                    Err(e) => {
                        d.aviso = Some(format!("No se pudo actualizar: {e}"));
                        d.actualizacion = Actualizacion::Disponible(de_vuelta);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn falta_guardar(&mut self, cx: &mut Context<Self>) -> bool {
        let falta = !self.sin_guardar(cx).is_empty();
        if falta {
            self.aviso =
                Some("Guarda los documentos con cambios y vuelve a pulsar Actualizar".into());
            cx.notify();
        }
        falta
    }

    pub fn franja_actualizacion(&self, t: &Tema, cx: &mut Context<Self>) -> Option<Div> {
        let n = match &self.actualizacion {
            Actualizacion::Nada => return None,
            Actualizacion::Descargando(n) => {
                return Some(franja_aviso(
                    t,
                    format!(
                        "Descargando la versión {}… La app se reiniciará sola.",
                        n.version
                    ),
                ));
            }
            Actualizacion::Disponible(n) => n,
        };
        let ocupadas = self.pestanas.iter().filter(|p| Pestana::ocupada(p)).count();
        let mut texto = format!("Nueva versión {}", n.version);
        if ocupadas > 0 {
            texto += &format!(
                ". Al actualizar se interrumpe el turno de {}",
                plural(ocupadas, "sesión", "sesiones")
            );
        }
        let version = n.version.clone();
        Some(
            franja_aviso(t, texto)
                .child(
                    boton_primario("actualizar", "Actualizar", 26., t)
                        .on_click(cx.listener(|d, _, _, cx| d.actualizar(cx))),
                )
                .child(
                    boton_icono("descartar-version", "ui/cerrar.svg", 10., "Ahora no", t).on_click(
                        cx.listener(move |d, _, _, cx| {
                            d.version_descartada = Some(version.clone());
                            d.actualizacion = Actualizacion::Nada;
                            cx.notify();
                        }),
                    ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use serde_json::json;

    fn release(tag: &str, archivo: &str) -> Value {
        json!({ "tag_name": tag, "assets": [
            { "name": "latest.yml", "browser_download_url": format!("{DESCARGAS}x/latest.yml") },
            { "name": archivo, "size": 3, "digest": "sha256:AB",
              "browser_download_url": format!("{DESCARGAS}{tag}/{archivo}") },
        ]})
    }

    #[test]
    fn el_ejecutable_sabe_cuando_se_compilo() {
        // 1 de enero de 2026.
        let ms = compilada_ms();
        assert!(ms > 1_767_225_600_000, "{ms}");
        assert!(ms <= crate::app::ahora_ms() + 60_000, "{ms}");
    }

    #[test]
    fn solo_propone_versiones_mayores_con_instalador() {
        let r = release("v1.10.0", "ClaudeDeck-Setup-1.10.0.exe");
        let n = novedad(&r, "1.9.3").unwrap();
        assert_eq!((n.version.as_str(), n.tamano), ("1.10.0", 3));
        assert_eq!(n.sha256.as_deref(), Some("ab"));
        assert_eq!(novedad(&r, "1.10.0"), None);
        assert_eq!(novedad(&r, "2.0.0"), None);
        // Las de la v1 siguen publicadas y son anteriores.
        let v1 = release("v0.36.1", "ClaudeDeck-Setup-0.36.1.exe");
        assert_eq!(novedad(&v1, "1.0.0"), None);
        assert_eq!(novedad(&release("v1.1.0", "otra.exe"), "1.0.0"), None);
        assert_eq!(novedad(&json!({ "message": "Not Found" }), "1.0.0"), None);

        let mut ajena = release("v1.1.0", "ClaudeDeck-Setup-1.1.0.exe");
        ajena["assets"][1]["browser_download_url"] = json!("https://example.com/x.exe");
        assert_eq!(novedad(&ajena, "1.0.0"), None);
    }

    #[test]
    fn versiones_que_no_se_entienden() {
        assert_eq!(version_de("v1.2.3"), Some([1, 2, 3]));
        for t in ["1.2", "1.2.3.4", "1.2.3-beta", "1.+2.3", "1..3", ""] {
            assert_eq!(version_de(t), None, "{t}");
        }
    }

    #[test]
    fn una_descarga_danada_no_se_ejecuta() {
        let datos = b"MZ y lo demas";
        let bueno: String = Sha256::digest(datos)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let n = |tamano, sha: &str| Novedad {
            version: "1.0.1".into(),
            url: String::new(),
            tamano,
            sha256: Some(sha.into()),
        };
        assert!(comprobar(datos, &n(13, &bueno)).is_ok());
        assert!(comprobar(datos, &n(14, &bueno)).is_err());
        assert!(comprobar(datos, &n(13, "00")).is_err());
        assert!(comprobar(b"<html>", &n(6, &bueno)).is_err());
    }
}
