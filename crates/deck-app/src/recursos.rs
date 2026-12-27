//! Iconos y fuentes del diseño, incrustados en el binario.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

macro_rules! diseno {
    ($r:literal) => {
        include_bytes!(concat!("../../../diseno/claude-deck-2/", $r))
    };
}

macro_rules! ui {
    ($r:literal) => {
        include_bytes!(concat!("../assets/ui/", $r))
    };
}

pub struct Recursos;

fn buscar(ruta: &str) -> Option<&'static [u8]> {
    Some(match ruta {
        "estados/ejecutando.svg" => diseno!("iconos/estados/ejecutando.svg"),
        "estados/pensando.svg" => diseno!("iconos/estados/pensando.svg"),
        "estados/espera.svg" => diseno!("iconos/estados/espera.svg"),
        "estados/terminado.svg" => diseno!("iconos/estados/terminado.svg"),
        "estados/error.svg" => diseno!("iconos/estados/error.svg"),
        "estados/en_cola.svg" => diseno!("iconos/estados/en_cola.svg"),
        "herramientas/api.svg" => diseno!("iconos/herramientas/api.svg"),
        "herramientas/archivo.svg" => diseno!("iconos/herramientas/archivo.svg"),
        "herramientas/bash.svg" => diseno!("iconos/herramientas/bash.svg"),
        "herramientas/mcp.svg" => diseno!("iconos/herramientas/mcp.svg"),
        "paneles/ramas.svg" => diseno!("iconos/paneles/ramas.svg"),
        "paneles/sprint.svg" => diseno!("iconos/paneles/sprint.svg"),
        "paneles/terminal.svg" => diseno!("iconos/paneles/terminal.svg"),
        "paneles/tema_claro.svg" => diseno!("iconos/paneles/tema_claro.svg"),
        "paneles/tema_oscuro.svg" => diseno!("iconos/paneles/tema_oscuro.svg"),
        "ui/derecha.svg" => ui!("derecha.svg"),
        "ui/izquierda.svg" => ui!("izquierda.svg"),
        "ui/abajo.svg" => ui!("abajo.svg"),
        "ui/cerrar.svg" => ui!("cerrar.svg"),
        "ui/minimizar.svg" => ui!("minimizar.svg"),
        "ui/maximizar.svg" => ui!("maximizar.svg"),
        "ui/restaurar.svg" => ui!("restaurar.svg"),
        "ui/mas.svg" => ui!("mas.svg"),
        "ui/herramienta.svg" => ui!("herramienta.svg"),
        "ui/agente.svg" => ui!("agente.svg"),
        "ui/arriba.svg" => ui!("arriba.svg"),
        "ui/ampliar.svg" => ui!("ampliar.svg"),
        "ui/buscar.svg" => ui!("buscar.svg"),
        "ui/clip.svg" => ui!("clip.svg"),
        "ui/editar.svg" => ui!("editar.svg"),
        "ui/sesiones.svg" => ui!("sesiones.svg"),
        "ui/solo.svg" => ui!("solo.svg"),
        "ui/copiar.svg" => ui!("copiar.svg"),
        "ui/punto.svg" => ui!("punto.svg"),
        "ui/logo.svg" => ui!("logo.svg"),
        _ => return None,
    })
}

impl AssetSource for Recursos {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(buscar(path).map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn cargar_fuentes(cx: &App) -> Result<()> {
    let fuentes: [&'static [u8]; 7] = [
        diseno!("fuentes/Geist-Regular.ttf"),
        diseno!("fuentes/Geist-Medium.ttf"),
        diseno!("fuentes/Geist-SemiBold.ttf"),
        diseno!("fuentes/Geist-Bold.ttf"),
        diseno!("fuentes/JetBrainsMono-Regular.ttf"),
        diseno!("fuentes/JetBrainsMono-Medium.ttf"),
        diseno!("fuentes/JetBrainsMono-SemiBold.ttf"),
    ];
    cx.text_system()
        .add_fonts(fuentes.into_iter().map(Cow::Borrowed).collect())
}
