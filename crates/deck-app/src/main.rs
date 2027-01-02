#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Interfaz de Claude Deck.
//!
//!   deck-app [carpeta]
//!
//! Con una carpeta, abre además una pestaña en ese proyecto. `DECK_DATOS`
//! cambia el directorio donde se guarda el estado, para probar sin tocar el
//! del usuario.

mod abrir;
mod actualizar;
mod antiguos;
mod app;
mod avisos;
mod bandeja;
mod barra;
mod campo;
mod capas;
mod centro;
mod chat;
mod componentes;
mod configuracion;
mod consolas;
mod conversacion;
mod detalle;
mod documento;
mod edicion;
mod entrada;
mod flujo;
mod global;
mod importar;
mod markdown;
mod orden_pestanas;
mod ordenes;
mod pestanas;
mod preferencias;
mod presentacion;
mod ramas;
mod rastreo;
mod recursos;
mod registro;
mod resaltado;
mod rutas;
mod salud;
mod snippets;
mod sprint;
mod sucesos;
mod tema;
mod terminal;
mod texto_sel;
mod ventana;

use std::path::PathBuf;

use deck_store::Store;
use gpui::{prelude::*, *};

use app::Deck;

fn main() {
    let carpeta = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .and_then(|p| std::path::absolute(p).ok());

    let datos = std::env::var_os("DECK_DATOS")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("ClaudeDeckRS")));
    if let Some(d) = &datos {
        registro::iniciar(d);
    }
    let store = match std::env::var_os("DECK_DATOS") {
        Some(d) => Store::en(d),
        None => Store::por_defecto(),
    };
    let store = match store {
        Ok(s) => s,
        Err(e) => {
            log::error!("no se pudo abrir el estado guardado: {e}");
            return;
        }
    };
    let primera_vez = !store.existe();
    // Dos copias sobre los mismos datos se pisarían el estado.
    let Some(ordenes_bandeja) = bandeja::iniciar(store.dir()) else {
        log::info!("ya había una copia abierta: se trae al frente");
        return;
    };
    let informe = registro::empezar();
    log::info!(
        "arranque de Claude Deck {}, argumentos {:?}",
        env!("CARGO_PKG_VERSION"),
        std::env::args_os().skip(1).collect::<Vec<_>>()
    );
    if let Some(i) = &informe {
        log::warn!("{}: {}", i.aviso, i.detalle.display());
    }

    gpui_platform::application()
        .with_assets(recursos::Recursos)
        .run(move |cx: &mut App| {
            if let Err(e) = iniciar(store, primera_vez, ordenes_bandeja, carpeta, informe, cx) {
                log::error!("no se pudo iniciar Claude Deck: {e}");
                cx.quit();
            }
        });
    registro::cierre_normal();
}

fn iniciar(
    store: Store,
    primera_vez: bool,
    ordenes_bandeja: async_channel::Receiver<bandeja::DeBandeja>,
    carpeta: Option<PathBuf>,
    informe: Option<registro::Informe>,
    cx: &mut App,
) -> Result<()> {
    // Al apagar Windows, GPUI termina el proceso sin volver a `main`.
    cx.on_app_quit(|_| {
        registro::cierre_normal();
        async {}
    })
    .detach();
    recursos::cargar_fuentes(cx)?;
    cx.set_reduce_motion(!animaciones_de_windows());
    // Con las mismas teclas y el mismo foco gana lo último: primero el motor
    // del editor, luego la ventana y al final lo que el editor le quita.
    gpui_base::init(cx);
    cx.bind_keys(campo::atajos());
    cx.bind_keys(ordenes::atajos());
    let del_visor = documento::atajos(cx);
    cx.bind_keys(del_visor);

    let almacen = std::sync::Arc::new(Store::en(store.dir())?);
    let (gestor, apartado, eventos) = Deck::crear_gestor(store, cx)?;
    let tema = app::tema_de(&gestor.estado().ajustes);
    edicion::vestir(&tema, cx);
    cx.set_global(tema);
    cx.set_global(texto_sel::Textos::default());

    // Para pruebas: la ventana se queda detrás de todo y no toma el foco.
    let al_fondo = std::env::var_os("DECK_SIN_FOCO").is_some();
    let opciones = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1600.), px(1000.)),
            cx,
        ))),
        window_min_size: Some(size(px(1000.), px(600.))),
        titlebar: Some(TitlebarOptions {
            title: Some("Claude Deck".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        focus: !al_fondo,
        show: !al_fondo,
        ..Default::default()
    };
    let ventana = cx.open_window(opciones, move |window, cx| {
        let deck = cx.new(|cx| {
            Deck::nuevo(
                gestor,
                app::Arranque {
                    almacen,
                    primera_vez,
                    apartado,
                    eventos,
                    ordenes_bandeja,
                    informe,
                },
                carpeta,
                window,
                cx,
            )
        });
        let d = deck.clone();
        window.on_window_should_close(cx, move |window, cx| {
            d.update(cx, |d, cx| d.cerrar_ventana(window, cx))
        });
        deck
    });
    cx.spawn(async move |cx| match ventana.await {
        Ok(v) if al_fondo => {
            v.update(cx, |d, _, _| bandeja::dejar_al_fondo(d.hwnd)).ok();
        }
        Ok(_) => {}
        Err(e) => {
            log::error!("no se pudo abrir la ventana: {e}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
    cx.on_window_closed(|cx, _| cx.quit()).detach();
    if !al_fondo {
        cx.activate(true);
    }
    Ok(())
}

/// Configuración › Accesibilidad › Efectos visuales › Efectos de animación.
#[cfg(windows)]
fn animaciones_de_windows() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(
            accion: u32,
            param: u32,
            dato: *mut std::ffi::c_void,
            ini: u32,
        ) -> i32;
    }
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    let mut activas: i32 = 1;
    // SAFETY: esta acción escribe un BOOL (i32) en `dato`, que vive durante
    // toda la llamada.
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut activas).cast(), 0)
    };
    ok == 0 || activas != 0
}

#[cfg(not(windows))]
fn animaciones_de_windows() -> bool {
    true
}
