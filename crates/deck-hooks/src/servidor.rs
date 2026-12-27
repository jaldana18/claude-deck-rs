//! Servidor HTTP mínimo, solo en 127.0.0.1.

use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use async_channel::Sender;
use async_io::Timer;
use async_net::{TcpListener, TcpStream};
use futures_lite::io::BufReader;
use futures_lite::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, FutureExt};
use serde_json::Value;

use crate::{EventoHook, interpretar};

const MAX_CUERPO: u64 = 8 * 1024 * 1024;
const MAX_CABECERAS: u64 = 16 * 1024;

pub struct ServidorHooks {
    direccion: SocketAddr,
    /// Al soltarlo, el futuro del servidor termina y libera el puerto.
    _vivo: Sender<()>,
}

impl ServidorHooks {
    /// Reserva el puerto preferido (`crate::PUERTO` en la app) o, si está
    /// ocupado, uno libre: el real es `puerto()` y hay que pasarlo a cada
    /// terminal con `OpcionesTerminal::con_hooks`. El futuro devuelto atiende
    /// las peticiones: hay que lanzarlo en un executor.
    pub fn iniciar(
        puerto: u16,
        eventos: Sender<EventoHook>,
    ) -> io::Result<(ServidorHooks, impl Future<Output = ()> + Send + 'static)> {
        let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, puerto))
            .or_else(|_| std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))?;
        let direccion = l.local_addr()?;
        l.set_nonblocking(true)?;
        let escucha = TcpListener::try_from(l)?;
        let (vivo, fin) = async_channel::bounded::<()>(1);
        let servir = async move {
            while let Ok((s, _)) = escucha.accept().await {
                // Una a una y con límite: así los eventos salen en orden y un
                // cliente que no termina de enviar no bloquea a los demás.
                let limite = async {
                    Timer::after(Duration::from_secs(3)).await;
                    Err(io::ErrorKind::TimedOut.into())
                };
                if let Ok(Some(e)) = atender(s).or(limite).await {
                    let _ = eventos.try_send(e);
                }
            }
        };
        let futuro = servir.or(async move {
            let _ = fin.recv().await;
        });
        Ok((
            ServidorHooks {
                direccion,
                _vivo: vivo,
            },
            futuro,
        ))
    }

    pub fn puerto(&self) -> u16 {
        self.direccion.port()
    }

    pub fn direccion(&self) -> SocketAddr {
        self.direccion
    }
}

async fn atender(flujo: TcpStream) -> io::Result<Option<EventoHook>> {
    let mut lector = BufReader::new(flujo.clone());
    let mut salida = flujo;
    let mut cabeceras = (&mut lector).take(MAX_CABECERAS);
    let mut linea = String::new();
    cabeceras.read_line(&mut linea).await?;
    let mut partes = linea.split_whitespace();
    let (metodo, destino) = (
        partes.next().unwrap_or("").to_owned(),
        partes.next().unwrap_or("").to_owned(),
    );
    let (mut largo, mut propio, mut local, mut espera) = (0, false, false, false);
    loop {
        linea.clear();
        if cabeceras.read_line(&mut linea).await? == 0 {
            return Ok(None);
        }
        let Some((nombre, valor)) = linea.trim_end().split_once(':') else {
            break;
        };
        let valor = valor.trim();
        match nombre.to_ascii_lowercase().as_str() {
            "content-length" => largo = valor.parse().unwrap_or(0),
            "x-claude-deck" => propio = valor == "rs",
            "host" => local = valor.starts_with("127.0.0.1:"),
            "expect" => espera = valor.eq_ignore_ascii_case("100-continue"),
            _ => {}
        }
    }
    // Una web abierta en el navegador también puede hablar con 127.0.0.1, pero
    // no mandar esta cabecera sin un permiso CORS que aquí no se da; mirar
    // `Host` cierra la puerta al DNS rebinding.
    if metodo != "POST" || !propio || !local || largo > MAX_CUERPO {
        responder(&mut salida, "403 Forbidden").await?;
        // Cerrar con datos sin leer hace que Windows corte la conexión y el
        // cliente pierda la respuesta.
        let mut resto = lector.take(largo.min(MAX_CUERPO));
        futures_lite::io::copy(&mut resto, futures_lite::io::sink()).await?;
        return Ok(None);
    }
    if espera {
        salida.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await?;
    }
    let mut cuerpo = Vec::new();
    lector.take(largo).read_to_end(&mut cuerpo).await?;
    responder(&mut salida, "200 OK").await?;
    let pestana = destino.split_once("?pestana=").map(|(_, p)| p).filter(|p| {
        p.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    });
    Ok(serde_json::from_slice::<Value>(&cuerpo)
        .ok()
        .and_then(|v| interpretar(pestana, &v)))
}

async fn responder(s: &mut TcpStream, estado: &str) -> io::Result<()> {
    let r = format!(
        "HTTP/1.1 {estado}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
    );
    s.write_all(r.as_bytes()).await?;
    s.flush().await
}
