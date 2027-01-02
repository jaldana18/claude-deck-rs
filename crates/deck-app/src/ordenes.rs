//! Todo lo que se puede pedir con una tecla. La paleta, la hoja de atajos y las
//! combinaciones salen de la misma tabla.

use std::rc::Rc;

use gpui::*;
use gpui_base::input;

use crate::app::{Capa, Deck, Panel, Vista};
use crate::barra;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Orden {
    Paleta,
    Sesiones,
    Atajos,
    NuevaPestana,
    CerrarPestana,
    ReabrirPestana,
    RenombrarPestana,
    PestanaSiguiente,
    PestanaAnterior,
    UltimaPestana,
    MoverIzquierda,
    MoverDerecha,
    UmbralAgentes,
    Asociaciones,
    AbrirDocumento,
    /// Posición en la barra, desde 0; la 8 es siempre la última.
    Pestana(usize),
    SoloChat,
    SoloChatNuevas,
    CambiarVista,
    VistaFlujo,
    VistaGlobal,
    VistaDetalle,
    VistaAmplia,
    Centro,
    SiguientePermiso,
    BuscarEnChat,
    IrAlFinal,
    IrAlPrincipio,
    PaginaArriba,
    PaginaAbajo,
    CopiarRespuesta,
    EnfocarMensaje,
    Detener,
    Compactar,
    Autocompactado,
    ModoBandeja,
    ImportarV1,
    Actualizar,
    Terminal,
    NuevaTerminal,
    Ramas,
    Sprint,
    Config,
    Snippets,
    CambiarModo,
    Salud,
    Tema,
    Cerrar,
    /// Solo con un documento a la vista.
    Editor(Edicion),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edicion {
    Guardar,
    Formatear,
    Editar,
    Dividir,
    Reemplazar,
    Siguiente,
    Anterior,
    IrALinea,
    Plegar,
    Desplegar,
    Deshacer,
    Rehacer,
    Cortar,
    Copiar,
    Pegar,
    Todo,
    CursorArriba,
    CursorAbajo,
    SiguienteAparicion,
    TodasLasApariciones,
    SubirLinea,
    BajarLinea,
    DuplicarArriba,
    DuplicarAbajo,
    BorrarLinea,
    Comentar,
    Indentar,
    Desindentar,
}

impl Edicion {
    /// Las que hace el motor del editor.
    pub fn accion(self) -> Option<Box<dyn Action>> {
        Some(match self {
            Edicion::Deshacer => Box::new(input::Undo),
            Edicion::Rehacer => Box::new(input::Redo),
            Edicion::Cortar => Box::new(input::Cut),
            Edicion::Copiar => Box::new(input::Copy),
            Edicion::Pegar => Box::new(input::Paste),
            Edicion::Todo => Box::new(input::SelectAll),
            Edicion::CursorArriba => Box::new(input::AddCursorAbove),
            Edicion::CursorAbajo => Box::new(input::AddCursorBelow),
            Edicion::SiguienteAparicion => Box::new(input::SelectNextOccurrence),
            Edicion::TodasLasApariciones => Box::new(input::SelectAllOccurrences),
            Edicion::SubirLinea => Box::new(input::MoveLineUp),
            Edicion::BajarLinea => Box::new(input::MoveLineDown),
            Edicion::DuplicarArriba => Box::new(input::CopyLineUp),
            Edicion::DuplicarAbajo => Box::new(input::CopyLineDown),
            Edicion::BorrarLinea => Box::new(input::DeleteLine),
            Edicion::Comentar => Box::new(input::ToggleComments),
            Edicion::Indentar => Box::new(input::Indent),
            Edicion::Desindentar => Box::new(input::Outdent),
            Edicion::Guardar
            | Edicion::Formatear
            | Edicion::Editar
            | Edicion::Dividir
            | Edicion::Reemplazar
            | Edicion::Siguiente
            | Edicion::Anterior
            | Edicion::IrALinea
            | Edicion::Plegar
            | Edicion::Desplegar => return None,
        })
    }
}

/// Lleva la orden en la propia acción para no declarar un tipo por atajo.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = deck, no_json)]
pub struct Ejecutar(pub Orden);

pub struct Entrada {
    pub orden: Orden,
    pub grupo: &'static str,
    pub titulo: &'static str,
    /// Combinaciones de GPUI; la primera es la que se enseña.
    pub teclas: &'static [&'static str],
}

const fn e(
    orden: Orden,
    grupo: &'static str,
    titulo: &'static str,
    teclas: &'static [&'static str],
) -> Entrada {
    Entrada {
        orden,
        grupo,
        titulo,
        teclas,
    }
}

const GENERAL: &str = "General";
const PESTANAS: &str = "Pestañas";
const VISTAS: &str = "Vistas";
const CHAT: &str = "Conversación";

pub const TABLA: &[Entrada] = &[
    e(
        Orden::Paleta,
        GENERAL,
        "Buscar o ejecutar",
        &["ctrl-k", "ctrl-shift-p"],
    ),
    e(
        Orden::Sesiones,
        GENERAL,
        "Todas las sesiones (historial)",
        &["ctrl-shift-h", "ctrl-shift-f"],
    ),
    e(Orden::Atajos, GENERAL, "Hoja de atajos", &["ctrl-/", "f1"]),
    e(
        Orden::Tema,
        GENERAL,
        "Cambiar tema claro u oscuro",
        &["ctrl-shift-l"],
    ),
    e(
        Orden::Config,
        GENERAL,
        "Configuración del proyecto",
        &["ctrl-shift-g"],
    ),
    e(
        Orden::Snippets,
        GENERAL,
        "Editar los snippets",
        &["ctrl-shift-i"],
    ),
    e(
        Orden::ModoBandeja,
        GENERAL,
        "Al cerrar la ventana, seguir en la bandeja",
        &[],
    ),
    e(
        Orden::ImportarV1,
        GENERAL,
        "Importar de Claude Deck v1",
        &[],
    ),
    e(Orden::Actualizar, GENERAL, "Buscar actualizaciones", &[]),
    e(
        Orden::Cerrar,
        GENERAL,
        "Cerrar lo que esté abierto encima",
        &["escape"],
    ),
    e(
        Orden::NuevaPestana,
        PESTANAS,
        "Abrir un proyecto",
        &["ctrl-t", "ctrl-n"],
    ),
    e(
        Orden::CerrarPestana,
        PESTANAS,
        "Cerrar la pestaña",
        &["ctrl-w"],
    ),
    e(
        Orden::NuevaTerminal,
        PESTANAS,
        "Claude en una pestaña de terminal",
        &["ctrl-shift-n"],
    ),
    e(
        Orden::CambiarModo,
        PESTANAS,
        "Pasar la sesión del chat a la terminal, o al revés",
        &[],
    ),
    e(
        Orden::ReabrirPestana,
        PESTANAS,
        "Reabrir la última pestaña cerrada",
        &["ctrl-shift-t"],
    ),
    e(
        Orden::RenombrarPestana,
        PESTANAS,
        "Renombrar la pestaña",
        &["f2"],
    ),
    e(
        Orden::PestanaSiguiente,
        PESTANAS,
        "Pestaña siguiente",
        &["ctrl-tab"],
    ),
    e(
        Orden::PestanaAnterior,
        PESTANAS,
        "Pestaña anterior",
        &["ctrl-shift-tab"],
    ),
    e(
        Orden::UltimaPestana,
        PESTANAS,
        "Volver a la última pestaña usada",
        &["ctrl-q"],
    ),
    e(
        Orden::MoverIzquierda,
        PESTANAS,
        "Mover la pestaña a la izquierda",
        &["ctrl-shift-pageup"],
    ),
    e(
        Orden::MoverDerecha,
        PESTANAS,
        "Mover la pestaña a la derecha",
        &["ctrl-shift-pagedown"],
    ),
    e(
        Orden::Pestana(0),
        PESTANAS,
        "Ir a la pestaña 1",
        &["ctrl-1"],
    ),
    e(
        Orden::Pestana(1),
        PESTANAS,
        "Ir a la pestaña 2",
        &["ctrl-2"],
    ),
    e(
        Orden::Pestana(2),
        PESTANAS,
        "Ir a la pestaña 3",
        &["ctrl-3"],
    ),
    e(
        Orden::Pestana(3),
        PESTANAS,
        "Ir a la pestaña 4",
        &["ctrl-4"],
    ),
    e(
        Orden::Pestana(4),
        PESTANAS,
        "Ir a la pestaña 5",
        &["ctrl-5"],
    ),
    e(
        Orden::Pestana(5),
        PESTANAS,
        "Ir a la pestaña 6",
        &["ctrl-6"],
    ),
    e(
        Orden::Pestana(6),
        PESTANAS,
        "Ir a la pestaña 7",
        &["ctrl-7"],
    ),
    e(
        Orden::Pestana(7),
        PESTANAS,
        "Ir a la pestaña 8",
        &["ctrl-8"],
    ),
    e(
        Orden::Pestana(8),
        PESTANAS,
        "Ir a la última pestaña",
        &["ctrl-9"],
    ),
    e(
        Orden::SoloChat,
        VISTAS,
        "Solo chat, o volver a los agentes",
        &["ctrl-shift-m"],
    ),
    e(
        Orden::SoloChatNuevas,
        VISTAS,
        "Abrir las pestañas nuevas en Solo chat",
        &[],
    ),
    e(
        Orden::Asociaciones,
        VISTAS,
        "Con qué se abre cada tipo de archivo",
        &[],
    ),
    e(Orden::AbrirDocumento, VISTAS, "Abrir documento…", &[]),
    e(
        Orden::UmbralAgentes,
        VISTAS,
        "Desde cuándo ocultar los agentes terminados",
        &[],
    ),
    e(Orden::CambiarVista, VISTAS, "Cambiar de vista", &["ctrl-e"]),
    e(Orden::VistaFlujo, VISTAS, "Ver Flujo", &["alt-1"]),
    e(Orden::VistaGlobal, VISTAS, "Ver Global", &["alt-2"]),
    e(Orden::VistaDetalle, VISTAS, "Ver Detalle", &["alt-3"]),
    e(Orden::VistaAmplia, VISTAS, "Chat amplio", &["alt-4"]),
    e(
        Orden::Terminal,
        VISTAS,
        "Consola del proyecto",
        &["ctrl-ñ", "ctrl-`"],
    ),
    e(Orden::Ramas, VISTAS, "Ramas y commits", &["ctrl-shift-r"]),
    e(
        Orden::Sprint,
        VISTAS,
        "Sprint de Azure DevOps",
        &["ctrl-shift-d"],
    ),
    e(Orden::Centro, VISTAS, "Centro de mando", &["ctrl-0"]),
    e(
        Orden::Salud,
        VISTAS,
        "Resumen de la sesión (Salud)",
        &["ctrl-shift-s"],
    ),
    e(
        Orden::SiguientePermiso,
        CHAT,
        "Ir al siguiente permiso pendiente",
        &["ctrl-j"],
    ),
    e(
        Orden::BuscarEnChat,
        CHAT,
        "Buscar en la conversación",
        &["ctrl-f"],
    ),
    e(
        Orden::IrAlPrincipio,
        CHAT,
        "Ir al principio",
        &["ctrl-home"],
    ),
    e(Orden::IrAlFinal, CHAT, "Ir al final", &["ctrl-end"]),
    e(Orden::PaginaArriba, CHAT, "Subir una página", &["pageup"]),
    e(Orden::PaginaAbajo, CHAT, "Bajar una página", &["pagedown"]),
    e(
        Orden::CopiarRespuesta,
        CHAT,
        "Copiar la última respuesta",
        &["ctrl-shift-c"],
    ),
    e(
        Orden::EnfocarMensaje,
        CHAT,
        "Escribir un mensaje",
        &["ctrl-l"],
    ),
    e(Orden::Detener, CHAT, "Detener el turno", &["ctrl-."]),
    e(
        Orden::Compactar,
        CHAT,
        "Compactar el contexto",
        &["ctrl-shift-k"],
    ),
    e(
        Orden::Autocompactado,
        CHAT,
        "Configurar el autocompactado",
        &["ctrl-,"],
    ),
];

const EDITOR: &str = "Editor de documentos";

const fn x(orden: Edicion, titulo: &'static str, teclas: &'static [&'static str]) -> Entrada {
    e(Orden::Editor(orden), EDITOR, titulo, teclas)
}

/// Con el foco en el documento mandan sobre las de la ventana, así que pueden
/// repetirlas.
pub const DEL_EDITOR: &[Entrada] = &[
    x(Edicion::Guardar, "Guardar el documento", &["ctrl-s"]),
    x(
        Edicion::Editar,
        "Editar el Markdown, o volver a leerlo",
        &["ctrl-shift-v"],
    ),
    x(Edicion::Dividir, "Editar con la vista previa al lado", &[]),
    x(
        Edicion::Formatear,
        "Formatear el documento",
        &["shift-alt-f"],
    ),
    x(Edicion::Deshacer, "Deshacer", &["ctrl-z"]),
    x(Edicion::Rehacer, "Rehacer", &["ctrl-y", "ctrl-shift-z"]),
    x(Edicion::Reemplazar, "Buscar y reemplazar", &["ctrl-h"]),
    x(Edicion::Siguiente, "Siguiente aparición", &["f3"]),
    x(Edicion::Anterior, "Aparición anterior", &["shift-f3"]),
    x(Edicion::IrALinea, "Ir a una línea", &["ctrl-g"]),
    x(
        Edicion::CursorArriba,
        "Añadir un cursor arriba",
        &["ctrl-alt-up"],
    ),
    x(
        Edicion::CursorAbajo,
        "Añadir un cursor abajo",
        &["ctrl-alt-down"],
    ),
    x(
        Edicion::SiguienteAparicion,
        "Añadir la siguiente aparición de la selección",
        &["ctrl-d"],
    ),
    x(
        Edicion::TodasLasApariciones,
        "Seleccionar todas las apariciones",
        &["ctrl-shift-l"],
    ),
    x(Edicion::SubirLinea, "Subir la línea", &["alt-up"]),
    x(Edicion::BajarLinea, "Bajar la línea", &["alt-down"]),
    x(
        Edicion::DuplicarArriba,
        "Duplicar la línea arriba",
        &["shift-alt-up"],
    ),
    x(
        Edicion::DuplicarAbajo,
        "Duplicar la línea abajo",
        &["shift-alt-down"],
    ),
    x(Edicion::BorrarLinea, "Borrar la línea", &["ctrl-shift-k"]),
    x(Edicion::Comentar, "Comentar o descomentar", &["ctrl-/"]),
    x(Edicion::Indentar, "Aumentar la sangría", &["ctrl-]"]),
    x(Edicion::Desindentar, "Reducir la sangría", &["ctrl-["]),
    x(Edicion::Plegar, "Plegar todos los bloques", &[]),
    x(Edicion::Desplegar, "Desplegar todos los bloques", &[]),
];

/// Del editor, lo que no es una orden; solo se enseña en la hoja.
pub const GESTOS_DEL_EDITOR: &[(&str, &str)] = &[
    ("Buscar en el documento", "Ctrl F"),
    ("Cerrar el documento", "Ctrl W"),
    ("Añadir un cursor", "Alt clic"),
    ("Seleccionar en columna", "Mayús Alt arrastrar"),
    ("Volver a un solo cursor", "Esc"),
    ("Sangría de la selección", "Tab"),
];

pub fn todas() -> impl Iterator<Item = &'static Entrada> {
    TABLA.iter().chain(DEL_EDITOR)
}

/// Lo que maneja el campo de texto; solo se enseña en la hoja.
pub const DEL_CAMPO: &[(&str, &str)] = &[
    ("Enviar", "Enter"),
    ("Salto de línea", "Mayús Enter"),
    ("Mensajes anteriores, con el cursor al principio", "Arriba"),
    ("Comandos de Claude Code", "/"),
    ("Mencionar un archivo del proyecto", "@"),
    ("Elegir la sugerencia", "Tab"),
    ("Deshacer", "Ctrl Z"),
];

/// Dentro de una terminal, las combinaciones que usan los programas de consola
/// (Ctrl K, Ctrl E, Esc…) son suyas.
fn sirve_en_terminal(teclas: &str) -> bool {
    let digito = teclas.ends_with(|c: char| c.is_ascii_digit()) && !teclas.starts_with('f');
    let nuestra = ["ctrl-shift-", "ctrl-tab", "ctrl-ñ", "ctrl-`"]
        .iter()
        .any(|p| teclas.starts_with(p));
    (nuestra || digito) && teclas != "ctrl-shift-c"
}

pub fn atajos() -> Vec<KeyBinding> {
    TABLA
        .iter()
        .flat_map(|x| x.teclas.iter().map(|k| (k, x.orden)))
        .map(|(k, o)| {
            let fuera = format!("!{}", crate::terminal::CONTEXTO);
            let donde = (!sirve_en_terminal(k)).then_some(fuera.as_str());
            KeyBinding::new(k, Ejecutar(o), donde)
        })
        .collect()
}

pub fn atajos_del_editor(cx: &App) -> Vec<KeyBinding> {
    let contexto = |c: &str| KeyBindingContextPredicate::parse(c).ok().map(Rc::new);
    let (dentro, todo) = (contexto(crate::documento::EN_EDITOR), contexto("Documento"));
    DEL_EDITOR
        .iter()
        .flat_map(|x| x.teclas.iter().map(move |k| (*k, x.orden)))
        .filter_map(|(k, o)| {
            let Orden::Editor(x) = o else { return None };
            let (accion, donde) = match x.accion() {
                Some(a) => (a, dentro.clone()),
                None => (Box::new(Ejecutar(o)) as Box<dyn Action>, todo.clone()),
            };
            KeyBinding::load(k, accion, donde, false, None, cx).ok()
        })
        .collect()
}

/// Reparto de la hoja de atajos en dos columnas parecidas de largo.
pub fn segunda_columna(grupo: &str) -> bool {
    grupo == VISTAS || grupo == CHAT || grupo == EDITOR
}

/// `ctrl-shift-m` como se lee en el teclado: `Ctrl Mayús M`.
pub fn tecla_visible(t: &str) -> String {
    t.split('-')
        .map(|p| match p {
            "ctrl" => "Ctrl".to_owned(),
            "shift" => "Mayús".to_owned(),
            "alt" => "Alt".to_owned(),
            "escape" => "Esc".to_owned(),
            "tab" => "Tab".to_owned(),
            "end" => "Fin".to_owned(),
            "up" => "Arriba".to_owned(),
            "down" => "Abajo".to_owned(),
            "pageup" => "RePág".to_owned(),
            "pagedown" => "AvPág".to_owned(),
            p => p.to_uppercase(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Orden {
    fn es_de_la_conversacion(self) -> bool {
        matches!(
            self,
            Orden::RenombrarPestana
                | Orden::AbrirDocumento
                | Orden::SoloChat
                | Orden::CambiarVista
                | Orden::VistaFlujo
                | Orden::VistaGlobal
                | Orden::VistaAmplia
                | Orden::VistaDetalle
                | Orden::Salud
                | Orden::Terminal
                | Orden::Ramas
                | Orden::Sprint
                | Orden::Config
                | Orden::CambiarModo
                | Orden::BuscarEnChat
                | Orden::IrAlFinal
                | Orden::IrAlPrincipio
                | Orden::PaginaArriba
                | Orden::PaginaAbajo
                | Orden::CopiarRespuesta
                | Orden::EnfocarMensaje
                | Orden::Compactar
                | Orden::Editor(_)
        )
    }
}

pub fn tecla_de(o: Orden) -> Option<String> {
    todas()
        .find(|x| x.orden == o)
        .and_then(|x| x.teclas.first())
        .map(|t| tecla_visible(t))
}

impl Deck {
    pub fn ejecutar(&mut self, o: Orden, window: &mut Window, cx: &mut Context<Self>) {
        // Lo que actúa sobre la conversación la trae antes a la vista.
        if self.centro && o.es_de_la_conversacion() {
            self.centro = false;
            self.enfocar(window, cx);
        }
        match o {
            Orden::Paleta => self.alternar_capa(Capa::Paleta, window, cx),
            Orden::Sesiones => self.alternar_capa(Capa::Sesiones, window, cx),
            Orden::Atajos => self.alternar_capa(Capa::Atajos, window, cx),
            Orden::Terminal => self.alternar_panel(Panel::Terminal, window, cx),
            Orden::Ramas => self.alternar_panel(Panel::Ramas, window, cx),
            Orden::Sprint => self.alternar_panel(Panel::Sprint, window, cx),
            Orden::Snippets => self.abrir_snippets(window, cx),
            Orden::Config => self.abrir_config(window, cx),
            Orden::NuevaTerminal => self.nueva_terminal(window, cx),
            Orden::CambiarModo => self.cambiar_de_modo(window, cx),
            Orden::ModoBandeja => self.alternar_bandeja(cx),
            Orden::ImportarV1 => self.importar_v1(cx),
            Orden::Actualizar => self.buscar_actualizacion(true, cx),
            Orden::Autocompactado => self.alternar_capa(Capa::Autocompactado, window, cx),
            Orden::NuevaPestana => self.pedir_carpeta(window, cx),
            Orden::CerrarPestana => match self.documento_enfocado(window, cx) {
                Some(_) => {
                    let i = self.actual().and_then(|p| p.documento).unwrap_or(0);
                    self.cerrar_documento(i, window, cx)
                }
                None => self.cerrar_pestana(self.activa, window, cx),
            },
            Orden::ReabrirPestana => self.reabrir_pestana(window, cx),
            Orden::RenombrarPestana => self.empezar_a_renombrar(self.activa, window, cx),
            Orden::PestanaSiguiente => self.avanzar_pestana(1, window, cx),
            Orden::PestanaAnterior => self.avanzar_pestana(-1, window, cx),
            Orden::UltimaPestana => self.ultima_pestana(window, cx),
            Orden::MoverIzquierda => self.mover_activa(-1, cx),
            Orden::MoverDerecha => self.mover_activa(1, cx),
            Orden::AbrirDocumento => self.pedir_documento(window, cx),
            Orden::Asociaciones => self.alternar_capa(Capa::Asociaciones, window, cx),
            Orden::UmbralAgentes => {
                let v = window.viewport_size();
                self.menu = Some(crate::app::Menu::Umbral(point(
                    v.width / 2. - px(125.),
                    v.height / 4.,
                )));
                cx.notify();
            }
            Orden::Pestana(n) => {
                let ultima = self.pestanas.len().saturating_sub(1);
                self.elegir_pestana(if n == 8 { ultima } else { n }, window, cx)
            }
            Orden::SoloChat => self.alternar_solo_chat(cx),
            Orden::SoloChatNuevas => self.alternar_solo_chat_nuevas(cx),
            Orden::CambiarVista => self.siguiente_vista(cx),
            Orden::VistaFlujo => self.elegir_vista(Vista::Flujo, cx),
            Orden::VistaGlobal => self.elegir_vista(Vista::Global, cx),
            Orden::VistaAmplia => self.alternar_amplio(cx),
            Orden::Centro => self.alternar_centro(window, cx),
            Orden::VistaDetalle => self.elegir_vista(Vista::Detalle, cx),
            Orden::Salud => self.alternar_panel(Panel::Salud, window, cx),
            Orden::SiguientePermiso => self.siguiente_permiso(window, cx),
            Orden::BuscarEnChat => match self.documento_enfocado(window, cx) {
                Some(d) => d.update(cx, |d, cx| d.abrir_busqueda(false, window, cx)),
                None => self.abrir_busqueda(window, cx),
            },
            Orden::IrAlFinal => self.ir_al_final(cx),
            Orden::IrAlPrincipio => self.ir_al_principio(cx),
            Orden::PaginaArriba | Orden::PaginaAbajo => {
                let hacia = if o == Orden::PaginaArriba { -1. } else { 1. };
                if let Some(p) = self.actual() {
                    barra::pagina(&p.lista, hacia, window);
                }
            }
            Orden::CopiarRespuesta => self.copiar_respuesta(cx),
            Orden::EnfocarMensaje => self.enfocar(window, cx),
            Orden::Detener => {
                if !self.centro && self.actual().is_some_and(|p| p.ocupada()) {
                    self.detener(cx)
                }
            }
            Orden::Compactar => {
                if self
                    .actual()
                    .is_some_and(|p| p.puede_escribir() && !p.ocupada())
                {
                    self.compactar()
                }
            }
            Orden::Editor(x) => {
                if let Some(d) = self
                    .actual()
                    .and_then(crate::app::Pestana::documento_activo)
                {
                    d.update(cx, |d, cx| d.orden(x, window, cx))
                }
            }
            Orden::Tema => self.alternar_tema(cx),
            Orden::Cerrar => self.escapar(window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::collections::HashSet;

    #[test]
    fn ninguna_combinacion_se_repite_ni_choca_con_el_campo() {
        let nuestras: Vec<_> = TABLA.iter().flat_map(|x| x.teclas).collect();
        let unicas: HashSet<_> = nuestras.iter().collect();
        assert_eq!(unicas.len(), nuestras.len());
        for t in &nuestras {
            assert!(!crate::campo::TECLAS.contains(*t), "{t} es del campo");
        }
    }

    #[test]
    fn las_del_editor_no_se_repiten_y_se_entienden() {
        let teclas: Vec<_> = DEL_EDITOR.iter().flat_map(|x| x.teclas).collect();
        let unicas: HashSet<_> = teclas.iter().collect();
        assert_eq!(unicas.len(), teclas.len());
        let cx = TestAppContext::single();
        cx.read(|cx| assert_eq!(atajos_del_editor(cx).len(), teclas.len()));
    }

    #[test]
    fn las_teclas_se_leen_en_espanol() {
        assert_eq!(tecla_visible("ctrl-shift-m"), "Ctrl Mayús M");
        assert_eq!(tecla_de(Orden::Paleta).unwrap(), "Ctrl K");
    }
}
