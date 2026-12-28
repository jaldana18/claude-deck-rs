//! Lectura de la rejilla del emulador: lo que pinta la UI y el volcado que
//! permite repintar la terminal después de reiniciar.

use std::fmt::Write;

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as ColorAnsi, NamedColor};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Color {
    /// El del tema: texto o fondo, según dónde aparezca.
    #[default]
    Defecto,
    /// Paleta de 256; 0–7 normales y 8–15 brillantes.
    Paleta(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Estilo {
    pub texto: Color,
    pub fondo: Color,
    pub negrita: bool,
    pub tenue: bool,
    pub cursiva: bool,
    pub subrayado: bool,
    pub tachado: bool,
    /// Texto y fondo intercambiados.
    pub invertido: bool,
}

/// Celdas seguidas con el mismo estilo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tramo {
    pub columna: usize,
    /// Columnas que ocupa: un carácter ancho cuenta por dos.
    pub ancho: usize,
    pub texto: String,
    pub estilo: Estilo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub columna: usize,
    pub fila: usize,
}

/// Lo visible en este momento.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pantalla {
    pub columnas: usize,
    pub filas: Vec<Vec<Tramo>>,
    /// `None` si está oculto o fuera de lo visible.
    pub cursor: Option<Cursor>,
    /// Líneas que se ha subido por el historial; 0 es el final.
    pub desplazamiento: usize,
    pub historial: usize,
    /// Las flechas se envían como `ESC O A` en vez de `ESC [ A`.
    pub flechas_de_aplicacion: bool,
    /// El programa quiere recibir los eventos del ratón.
    pub captura_raton: bool,
}

pub(crate) fn leer<T>(term: &Term<T>) -> Pantalla {
    let grid = term.grid();
    let modo = *term.mode();
    let desplazamiento = grid.display_offset();
    let filas = (0..grid.screen_lines())
        .map(|f| tramos(grid, Line(f as i32 - desplazamiento as i32)))
        .collect();
    let Point { line, column } = grid.cursor.point;
    let fila = line.0 as usize + desplazamiento;
    let cursor =
        (modo.contains(TermMode::SHOW_CURSOR) && fila < grid.screen_lines()).then_some(Cursor {
            columna: column.0,
            fila,
        });
    Pantalla {
        columnas: grid.columns(),
        filas,
        cursor,
        desplazamiento,
        historial: grid.history_size(),
        flechas_de_aplicacion: modo.contains(TermMode::APP_CURSOR),
        captura_raton: modo.intersects(TermMode::MOUSE_MODE),
    }
}

fn tramos(grid: &Grid<Cell>, linea: Line) -> Vec<Tramo> {
    let mut r: Vec<Tramo> = Vec::new();
    for c in 0..grid.columns() {
        let celda = &grid[linea][Column(c)];
        if celda
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            if let Some(t) = r.last_mut() {
                t.ancho += 1;
            }
            continue;
        }
        let estilo = estilo_de(celda);
        let caracter = if celda.c == '\t' || celda.flags.contains(Flags::HIDDEN) {
            ' '
        } else {
            celda.c
        };
        let tramo = match r.last_mut() {
            Some(t) if t.estilo == estilo => t,
            _ => {
                r.push(Tramo {
                    columna: c,
                    ancho: 0,
                    texto: String::new(),
                    estilo,
                });
                r.last_mut().unwrap()
            }
        };
        tramo.ancho += 1;
        tramo.texto.push(caracter);
        tramo.texto.extend(celda.zerowidth().into_iter().flatten());
    }
    // Los espacios sin estilo del final no aportan nada.
    if let Some(t) = r.last_mut()
        && t.estilo == Estilo::default()
    {
        let largo = t.texto.trim_end_matches(' ').len();
        t.ancho -= t.texto.len() - largo;
        t.texto.truncate(largo);
        if largo == 0 {
            r.pop();
        }
    }
    r
}

fn estilo_de(c: &Cell) -> Estilo {
    let f = c.flags;
    Estilo {
        texto: color(c.fg),
        fondo: color(c.bg),
        negrita: f.contains(Flags::BOLD),
        tenue: f.contains(Flags::DIM),
        cursiva: f.contains(Flags::ITALIC),
        subrayado: f.intersects(Flags::ALL_UNDERLINES),
        tachado: f.contains(Flags::STRIKEOUT),
        invertido: f.contains(Flags::INVERSE),
    }
}

fn color(c: ColorAnsi) -> Color {
    match c {
        ColorAnsi::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        ColorAnsi::Indexed(i) => Color::Paleta(i),
        ColorAnsi::Named(n) if (n as usize) < 16 => Color::Paleta(n as u8),
        ColorAnsi::Named(n) => match n {
            NamedColor::DimBlack => Color::Paleta(0),
            NamedColor::DimRed => Color::Paleta(1),
            NamedColor::DimGreen => Color::Paleta(2),
            NamedColor::DimYellow => Color::Paleta(3),
            NamedColor::DimBlue => Color::Paleta(4),
            NamedColor::DimMagenta => Color::Paleta(5),
            NamedColor::DimCyan => Color::Paleta(6),
            NamedColor::DimWhite => Color::Paleta(7),
            _ => Color::Defecto,
        },
    }
}

/// Historial y pantalla como texto con secuencias ANSI de color, sin
/// movimientos de cursor: se puede repintar con cualquier ancho.
pub(crate) fn volcar<T>(term: &Term<T>) -> String {
    let grid = term.grid();
    let ultima_columna = Column(grid.columns() - 1);
    let mut s = String::new();
    let mut largo_util = 0;
    let mut actual = Estilo::default();
    for l in grid.topmost_line().0..=grid.bottommost_line().0 {
        for t in tramos(grid, Line(l)) {
            if t.estilo != actual {
                escribir_estilo(&mut s, &t.estilo);
                actual = t.estilo;
            }
            s.push_str(&t.texto);
            largo_util = s.len();
        }
        // Una línea partida solo por el ancho se guarda entera.
        if !grid[Line(l)][ultima_columna]
            .flags
            .contains(Flags::WRAPLINE)
        {
            if actual != Estilo::default() {
                s.push_str("\x1b[0m");
                actual = Estilo::default();
                largo_util = s.len();
            }
            s.push_str("\r\n");
        }
    }
    s.truncate(largo_util);
    s
}

fn escribir_estilo(s: &mut String, e: &Estilo) {
    s.push_str("\x1b[0");
    for (activo, codigo) in [
        (e.negrita, 1),
        (e.tenue, 2),
        (e.cursiva, 3),
        (e.subrayado, 4),
        (e.invertido, 7),
        (e.tachado, 9),
    ] {
        if activo {
            let _ = write!(s, ";{codigo}");
        }
    }
    for (c, base) in [(e.texto, 38), (e.fondo, 48)] {
        let _ = match c {
            Color::Defecto => Ok(()),
            Color::Paleta(i) => write!(s, ";{base};5;{i}"),
            Color::Rgb(r, g, b) => write!(s, ";{base};2;{r};{g};{b}"),
        };
    }
    s.push('m');
}
