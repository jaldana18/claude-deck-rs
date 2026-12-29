//! Terminales de Claude Deck sobre ConPTY.
//!
//! `alacritty_terminal` pone el ConPTY, el hilo de lectura y el emulador; esta
//! crate lo reduce a lo que necesita una pestaña: escribir, redimensionar,
//! leer lo visible y volcar el historial para revivirla tras un reinicio.

mod pantalla;

use std::borrow::Cow;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty::{self, Options, Shell};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use async_channel::Sender;

pub use pantalla::{Color, Cursor, Estilo, Pantalla, Tramo};

/// Variable de entorno con el id de la pestaña: la heredan los programas que
/// corren en la terminal y así los hooks de Claude Code saben de cuál vienen.
pub const VAR_PESTANA: &str = "CLAUDE_DECK_RS_PESTANA";
/// Puerto del servidor de `deck-hooks` al que avisan los hooks.
pub const VAR_PUERTO: &str = "CLAUDE_DECK_RS_PUERTO";

#[derive(Debug, Clone)]
pub struct OpcionesTerminal {
    pub cwd: PathBuf,
    pub programa: String,
    pub args: Vec<String>,
    pub entorno: HashMap<String, String>,
    pub columnas: u16,
    pub filas: u16,
    /// Líneas de historial que se conservan.
    pub historial: usize,
    /// Volcado de `Terminal::volcado` de una ejecución anterior.
    pub previo: Option<String>,
}

impl OpcionesTerminal {
    pub fn powershell(cwd: impl Into<PathBuf>) -> Self {
        OpcionesTerminal {
            cwd: cwd.into(),
            programa: "powershell.exe".into(),
            args: vec!["-NoLogo".into()],
            entorno: HashMap::new(),
            columnas: 120,
            filas: 30,
            historial: 5_000,
            previo: None,
        }
    }

    /// PowerShell con `claude` ya lanzado, retomando `sesion` si se indica. Al
    /// salir de `claude` queda la consola abierta.
    pub fn claude(cwd: impl Into<PathBuf>, sesion: Option<&str>) -> Self {
        let mut o = OpcionesTerminal::powershell(cwd);
        // El id acaba en una línea de comandos: solo se admite lo que puede
        // aparecer en un UUID.
        let sesion = sesion.filter(|s| {
            !s.is_empty()
                && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
                && !s.starts_with('-')
        });
        let comando = match sesion {
            Some(id) => format!("claude --resume {id}"),
            None => "claude".into(),
        };
        o.args
            .extend(["-NoExit".into(), "-Command".into(), comando]);
        o
    }

    pub fn de_pestana(mut self, id: impl Into<String>) -> Self {
        self.entorno.insert(VAR_PESTANA.into(), id.into());
        self
    }

    /// `ServidorHooks::puerto()`: sin esto los hooks de la terminal no avisan.
    pub fn con_hooks(mut self, puerto: u16) -> Self {
        self.entorno.insert(VAR_PUERTO.into(), puerto.to_string());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventoTerminal {
    /// Hay algo nuevo que pintar. No se repite hasta que se llama a
    /// `Terminal::pantalla`.
    Cambio,
    Titulo(String),
    Campana,
    /// El programa pidió copiar un texto (OSC 52).
    Copiar(String),
    Terminada {
        codigo: Option<i32>,
    },
}

struct Compartido {
    eventos: Sender<EventoTerminal>,
    avisado: AtomicBool,
    codigo: Mutex<Option<i32>>,
    /// Existe solo cuando el hilo del PTY está listo.
    pty: OnceLock<EventLoopSender>,
}

#[derive(Clone)]
struct Oyente(Arc<Compartido>);

impl EventListener for Oyente {
    fn send_event(&self, evento: Event) {
        let c = &self.0;
        let e = match evento {
            Event::Wakeup => {
                if c.avisado.swap(true, Ordering::SeqCst) {
                    return;
                }
                EventoTerminal::Cambio
            }
            // Respuestas del emulador a consultas del programa (posición del
            // cursor, atributos…): sin ellas ConPTY y las TUI se quedan
            // esperando.
            Event::PtyWrite(t) => {
                if let Some(pty) = c.pty.get() {
                    let _ = pty.send(Msg::Input(Cow::Owned(t.into_bytes())));
                }
                return;
            }
            Event::Title(t) => EventoTerminal::Titulo(t),
            Event::ResetTitle => EventoTerminal::Titulo(String::new()),
            Event::Bell => EventoTerminal::Campana,
            Event::ClipboardStore(_, t) => EventoTerminal::Copiar(t),
            Event::ChildExit(s) => {
                *c.codigo
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = s.code();
                return;
            }
            Event::Exit => EventoTerminal::Terminada {
                codigo: *c
                    .codigo
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            },
            _ => return,
        };
        let _ = c.eventos.try_send(e);
    }
}

struct Tamano {
    columnas: usize,
    filas: usize,
}

impl Dimensions for Tamano {
    fn total_lines(&self) -> usize {
        self.filas
    }
    fn screen_lines(&self) -> usize {
        self.filas
    }
    fn columns(&self) -> usize {
        self.columnas
    }
}

/// Una terminal en marcha. Al soltarla se cierra el ConPTY y, con él, los
/// programas que corren dentro.
pub struct Terminal {
    term: Arc<FairMutex<Term<Oyente>>>,
    pty: EventLoopSender,
    compartido: Arc<Compartido>,
    pid: Option<u32>,
    /// Último volcado de la pantalla principal: mientras una TUI ocupa la
    /// alternativa, el historial no es accesible.
    volcado: Mutex<String>,
}

impl Terminal {
    pub fn abrir(o: &OpcionesTerminal, eventos: Sender<EventoTerminal>) -> io::Result<Terminal> {
        if !o.cwd.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no existe la carpeta {}", o.cwd.display()),
            ));
        }
        let (columnas, filas) = (o.columnas.max(2), o.filas.max(1));
        let compartido = Arc::new(Compartido {
            eventos,
            avisado: AtomicBool::new(false),
            codigo: Mutex::new(None),
            pty: OnceLock::new(),
        });
        let oyente = Oyente(compartido.clone());
        let mut term = Term::new(
            Config {
                scrolling_history: o.historial,
                ..Config::default()
            },
            &Tamano {
                columnas: columnas.into(),
                filas: filas.into(),
            },
            oyente.clone(),
        );
        if let Some(previo) = &o.previo {
            // Borrar la pantalla empuja lo pintado al historial, a salvo del
            // borrado inicial que hace ConPTY.
            let mut p: Processor<StdSyncHandler> = Processor::new();
            p.advance(&mut term, previo.as_bytes());
            p.advance(&mut term, b"\x1b[0m\r\n\x1b[2J\x1b[H");
        }
        let term = Arc::new(FairMutex::new(term));

        let mut env = o.entorno.clone();
        env.entry("COLORTERM".into())
            .or_insert_with(|| "truecolor".into());
        let pty = tty::new(
            &Options {
                shell: Some(Shell::new(o.programa.clone(), o.args.clone())),
                working_directory: Some(o.cwd.clone()),
                drain_on_exit: true,
                env,
                escape_args: true,
            },
            tamano(columnas, filas),
            0,
        )?;
        let pid = pty.child_watcher().pid().map(|p| p.get());
        let bucle = EventLoop::new(term.clone(), oyente, pty, true, false)?;
        let canal = bucle.channel();
        let _ = compartido.pty.set(canal.clone());
        bucle.spawn();
        Ok(Terminal {
            term,
            pty: canal,
            compartido,
            pid,
            volcado: Mutex::new(o.previo.clone().unwrap_or_default()),
        })
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Teclas ya traducidas a bytes. Vuelve al final si se estaba mirando el
    /// historial.
    pub fn escribir(&self, datos: impl Into<Vec<u8>>) {
        let datos = datos.into();
        // El hilo del PTY se cuelga con una escritura vacía.
        if datos.is_empty() {
            return;
        }
        self.desplazar(Scroll::Bottom);
        let _ = self.pty.send(Msg::Input(Cow::Owned(datos)));
    }

    /// Pega texto. Si el programa lo admite se marca como pegado, para que un
    /// salto de línea no lo ejecute.
    pub fn pegar(&self, texto: &str) {
        let con_marcas = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let texto = texto.replace("\r\n", "\r").replace('\n', "\r");
        self.escribir(if con_marcas {
            // Un ESC dentro del texto podría cerrar el pegado antes de tiempo.
            format!("\x1b[200~{}\x1b[201~", texto.replace('\x1b', ""))
        } else {
            texto
        });
    }

    pub fn redimensionar(&self, columnas: u16, filas: u16) {
        let (columnas, filas) = (columnas.max(2), filas.max(1));
        let nuevo = Tamano {
            columnas: columnas.into(),
            filas: filas.into(),
        };
        {
            let mut t = self.term.lock();
            if t.columns() == nuevo.columnas && t.screen_lines() == nuevo.filas {
                return;
            }
            t.resize(nuevo);
        }
        let _ = self.pty.send(Msg::Resize(tamano(columnas, filas)));
    }

    /// Sube (positivo) o baja (negativo) por el historial.
    pub fn desplazar_lineas(&self, lineas: i32) {
        self.desplazar(Scroll::Delta(lineas));
    }

    pub fn ir_al_final(&self) {
        self.desplazar(Scroll::Bottom);
    }

    fn desplazar(&self, s: Scroll) {
        self.term.lock().scroll_display(s);
    }

    pub fn pantalla(&self) -> Pantalla {
        // Antes de leer: lo que llegue durante la lectura vuelve a avisar.
        self.compartido.avisado.store(false, Ordering::SeqCst);
        pantalla::leer(&*self.term.lock())
    }

    /// Historial y pantalla en texto con colores ANSI, para guardarlo y
    /// pasarlo como `OpcionesTerminal::previo` al revivir la pestaña. Conviene
    /// llamarlo cada cierto tiempo: con una TUI a pantalla completa devuelve
    /// el último volcado anterior a ella.
    pub fn volcado(&self) -> String {
        let mut ultimo = self
            .volcado
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let t = self.term.lock();
        if !t.mode().contains(TermMode::ALT_SCREEN) {
            *ultimo = pantalla::volcar(&*t);
        }
        ultimo.clone()
    }

    /// Cierra la terminal. Lo mismo ocurre al soltarla.
    pub fn cerrar(self) {}
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.pty.send(Msg::Shutdown);
    }
}

fn tamano(columnas: u16, filas: u16) -> WindowSize {
    WindowSize {
        num_lines: filas,
        num_cols: columnas,
        cell_width: 1,
        cell_height: 1,
    }
}
