//! Tokens visuales de Claude Deck 2. Mismos nombres que la tabla de color del diseño
//! (`diseno/claude-deck-2/codigo/tema.rs`).

#![allow(dead_code)]

use gpui::{Global, Pixels, Rgba, px, rgb};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Estado {
    Ejecutando,
    Pensando,
    EsperaPermiso,
    Terminado,
    Error,
    EnCola,
}

impl Estado {
    /// El estado siempre se muestra con símbolo y texto, nunca solo con color.
    pub fn nombre(self) -> &'static str {
        match self {
            Self::Ejecutando => "Ejecutando",
            Self::Pensando => "Pensando",
            Self::EsperaPermiso => "Espera permiso",
            Self::Terminado => "Terminado",
            Self::Error => "Error",
            Self::EnCola => "En cola",
        }
    }

    pub fn icono(self) -> &'static str {
        match self {
            Self::Ejecutando => "estados/ejecutando.svg",
            Self::Pensando => "estados/pensando.svg",
            Self::EsperaPermiso => "estados/espera.svg",
            Self::Terminado => "estados/terminado.svg",
            Self::Error => "estados/error.svg",
            Self::EnCola => "estados/en_cola.svg",
        }
    }

    /// Orden para resumir una pestaña: gana el más urgente (menor número).
    pub fn urgencia(self) -> u8 {
        match self {
            Self::EsperaPermiso => 0,
            Self::Error => 1,
            Self::Ejecutando => 2,
            Self::Pensando => 3,
            Self::Terminado => 4,
            Self::EnCola => 5,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Tema {
    pub es_oscuro: bool,
    /// Lienzo, chat e historial
    pub fondo: Rgba,
    /// Barra de título y de estado
    pub barra: Rgba,
    /// Widgets laterales
    pub panel: Rgba,
    /// Lo que pasa ahora: celdas y tarjetas
    pub superficie: Rgba,
    /// Tus mensajes y el fondo de los selectores
    pub hundido: Rgba,
    /// Fila bajo el puntero
    pub hover: Rgba,
    /// Separar filas del historial
    pub borde_suave: Rgba,
    /// Tarjetas, paneles, divisores
    pub borde: Rgba,
    /// Botones secundarios, barra de chat
    pub borde_fuerte: Rgba,
    /// Lectura y títulos
    pub texto: Rgba,
    /// Metadatos e historial
    pub texto_2: Rgba,
    /// Marcador de campo, desactivado
    pub texto_3: Rgba,
    /// Solo lo que tú accionas o seleccionas
    pub acento: Rgba,
    /// Selección, mención
    pub acento_suave: Rgba,
    /// Texto e icono sobre relleno de color
    pub sobre_color: Rgba,
    /// Agente pensando
    pub pensando: Rgba,
    /// Razonamiento en curso
    pub pensando_suave: Rgba,
    /// Agente ejecutando
    pub ejecutando: Rgba,
    /// Fondo de estado en curso
    pub ejecutando_suave: Rgba,
    /// Espera permiso; también es el aviso
    pub espera: Rgba,
    /// Fondo de aviso
    pub espera_suave: Rgba,
    /// Borde de aviso
    pub espera_borde: Rgba,
    /// Agente terminado; también es el éxito
    pub terminado: Rgba,
    /// Fondo de éxito
    pub terminado_suave: Rgba,
    /// Error
    pub error: Rgba,
    /// Fondo de error
    pub error_suave: Rgba,
    /// Agente en reposo o en cola
    pub reposo: Rgba,
    /// Identidad de las llamadas MCP
    pub mcp: Rgba,
    /// Cabecera de tarjeta MCP
    pub mcp_suave: Rgba,
    /// Identidad de las llamadas a una API
    pub api: Rgba,
    /// Rama e hilo de equipo 1
    pub rama_1: Rgba,
    /// Rama e hilo de equipo 2
    pub rama_2: Rgba,
    /// Rama e hilo de equipo 3
    pub rama_3: Rgba,
    /// Rama e hilo de equipo 4
    pub rama_4: Rgba,
    /// Código y terminal, siempre oscuros
    pub codigo_fondo: Rgba,
    /// Barra de la terminal
    pub codigo_barra: Rgba,
    /// Líneas dentro de la terminal
    pub codigo_borde: Rgba,
}

impl Global for Tema {}

impl Tema {
    pub fn claro() -> Self {
        Self {
            es_oscuro: false,
            fondo: rgb(0xf5f2ea),
            barra: rgb(0xe9e4d8),
            panel: rgb(0xefebe1),
            superficie: rgb(0xfcfaf6),
            hundido: rgb(0xe4decf),
            hover: rgb(0xebe5d9),
            borde_suave: rgb(0xe0dacb),
            borde: rgb(0xcfc7b5),
            borde_fuerte: rgb(0x8f8570),
            texto: rgb(0x26231e),
            texto_2: rgb(0x5c564b),
            texto_3: rgb(0x645d50),
            acento: rgb(0x9c4212),
            acento_suave: rgb(0xf3e3d4),
            sobre_color: rgb(0xfffefc),
            pensando: rgb(0x6b4fa3),
            pensando_suave: rgb(0xe9e3f1),
            ejecutando: rgb(0x285bac),
            ejecutando_suave: rgb(0xdfe8f4),
            espera: rgb(0x7f5300),
            espera_suave: rgb(0xfaebc8),
            espera_borde: rgb(0xd9a13b),
            terminado: rgb(0x286846),
            terminado_suave: rgb(0xdeebdf),
            error: rgb(0xb0321f),
            error_suave: rgb(0xf6dfd8),
            reposo: rgb(0x5f584b),
            mcp: rgb(0x1d6463),
            mcp_suave: rgb(0xdce9e5),
            api: rgb(0x86407f),
            rama_1: rgb(0x9a3f5e),
            rama_2: rgb(0x1f6a74),
            rama_3: rgb(0x5f661e),
            rama_4: rgb(0x4c5a8a),
            codigo_fondo: rgb(0x1f1d19),
            codigo_barra: rgb(0x2b2823),
            codigo_borde: rgb(0x3b3730),
        }
    }

    pub fn oscuro() -> Self {
        Self {
            es_oscuro: true,
            fondo: rgb(0x1c1a17),
            barra: rgb(0x141310),
            panel: rgb(0x211f1b),
            superficie: rgb(0x2a2722),
            hundido: rgb(0x151310),
            hover: rgb(0x35312a),
            borde_suave: rgb(0x34302a),
            borde: rgb(0x453f36),
            borde_fuerte: rgb(0x7a7263),
            texto: rgb(0xebe7dd),
            texto_2: rgb(0xb5ae9f),
            texto_3: rgb(0xa39b8d),
            acento: rgb(0xe8a06c),
            acento_suave: rgb(0x402e20),
            sobre_color: rgb(0x1b1916),
            pensando: rgb(0xbba5ec),
            pensando_suave: rgb(0x322b42),
            ejecutando: rgb(0x8db3f0),
            ejecutando_suave: rgb(0x223048),
            espera: rgb(0xe9bc5e),
            espera_suave: rgb(0x3d3118),
            espera_borde: rgb(0x9a7628),
            terminado: rgb(0x8cc79c),
            terminado_suave: rgb(0x22352b),
            error: rgb(0xf0958b),
            error_suave: rgb(0x45261f),
            reposo: rgb(0xa29a8b),
            mcp: rgb(0x86c8c2),
            mcp_suave: rgb(0x1f3533),
            api: rgb(0xdda3d6),
            rama_1: rgb(0xe59ab4),
            rama_2: rgb(0x7fc4ce),
            rama_3: rgb(0xb9c46a),
            rama_4: rgb(0xa3b0de),
            codigo_fondo: rgb(0x110f0d),
            codigo_barra: rgb(0x1b1916),
            codigo_borde: rgb(0x34302b),
        }
    }

    pub fn estado(&self, e: Estado) -> Rgba {
        match e {
            Estado::Ejecutando => self.ejecutando,
            Estado::Pensando => self.pensando,
            Estado::EsperaPermiso => self.espera,
            Estado::Terminado => self.terminado,
            Estado::Error => self.error,
            Estado::EnCola => self.reposo,
        }
    }

    /// Solo permiso y error tiñen la celda.
    pub fn fondo_celda(&self, e: Estado) -> Rgba {
        match e {
            Estado::EsperaPermiso => self.espera_suave,
            Estado::Error => self.error_suave,
            _ => self.superficie,
        }
    }

    pub fn borde_celda(&self, e: Estado) -> Rgba {
        match e {
            Estado::EsperaPermiso => self.espera,
            Estado::Error => self.error,
            _ => self.borde,
        }
    }

    pub fn rama(&self, equipo: usize) -> Rgba {
        [self.rama_1, self.rama_2, self.rama_3, self.rama_4][equipo % 4]
    }
}

/// Colores dentro de código, diffs y terminal. No cambian con el tema.
pub mod codigo {
    pub const TEXTO: u32 = 0xdad5c8;
    pub const TEXTO_2: u32 = 0x9c9585;
    pub const VERDE: u32 = 0x8cc79b;
    pub const ROJO: u32 = 0xee9a8c;
    pub const AZUL: u32 = 0x93b4ea;
    pub const AMBAR: u32 = 0xe3bc6a;
    pub const ACENTO: u32 = 0xe79c68;
    pub const FILA_AGREGADA: u32 = 0x263a2c;
    pub const FILA_QUITADA: u32 = 0x452a25;
}

pub mod fuente {
    pub const INTERFAZ: &str = "Geist";
    pub const CODIGO: &str = "JetBrains Mono";
}

/// (tamaño, alto de línea, peso)
pub mod texto {
    pub const CIFRA: (f32, f32, f32) = (26., 30., 600.);
    pub const TITULO_1: (f32, f32, f32) = (20., 28., 600.);
    pub const TITULO_2: (f32, f32, f32) = (16., 22., 600.);
    pub const TITULO_3: (f32, f32, f32) = (14., 20., 600.);
    pub const LECTURA: (f32, f32, f32) = (14., 22., 400.);
    pub const INTERFAZ: (f32, f32, f32) = (13., 18., 500.);
    pub const META: (f32, f32, f32) = (12., 16., 400.);
    pub const CODIGO: (f32, f32, f32) = (12., 19., 400.);
    pub const ATAJO: (f32, f32, f32) = (11., 16., 400.);
}

pub mod espacio {
    use super::*;
    pub const E1: Pixels = px(4.);
    pub const E2: Pixels = px(6.);
    pub const E3: Pixels = px(8.);
    pub const E4: Pixels = px(10.);
    pub const E5: Pixels = px(12.);
    pub const E6: Pixels = px(16.);
    pub const E7: Pixels = px(20.);
    pub const E8: Pixels = px(24.);
}

pub mod radio {
    use super::*;
    pub const CONTROL: Pixels = px(5.);
    pub const BOTON: Pixels = px(6.);
    pub const CELDA: Pixels = px(7.);
    pub const TARJETA: Pixels = px(8.);
    pub const BLOQUE: Pixels = px(10.);
}
