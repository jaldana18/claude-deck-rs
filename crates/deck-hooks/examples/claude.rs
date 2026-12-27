//! Hooks de punta a punta: `claude -p` (Haiku) en una terminal de `deck-pty`,
//! en una carpeta temporal. Muestra los eventos que llegan. No usa el modo
//! interactivo porque ahí el usuario tiene que confiar antes en la carpeta.
//!
//!   cargo run -p deck-hooks --example claude

use std::thread::sleep;
use std::time::Duration;

use deck_hooks::{PUERTO, ServidorHooks, instalar};
use deck_pty::{OpcionesTerminal, Terminal};

fn main() {
    let dir = std::env::temp_dir().join(format!("deck-hooks-claude-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    instalar(&dir).unwrap();
    let (tx, rx) = async_channel::unbounded();
    let (s, futuro) = ServidorHooks::iniciar(PUERTO, tx).unwrap();
    println!("puerto {}", s.puerto());
    smol::spawn(futuro).detach();

    let (tx_t, _rx_t) = async_channel::unbounded();
    let t = Terminal::abrir(
        &OpcionesTerminal::powershell(&dir)
            .de_pestana("prueba")
            .con_hooks(s.puerto()),
        tx_t,
    )
    .unwrap();
    let ver = |cuando: &str| {
        println!("== {cuando}");
        for f in t.pantalla().filas {
            let l: String = f.iter().map(|t| t.texto.as_str()).collect();
            if !l.trim().is_empty() {
                println!("  | {}", l.trim_end());
            }
        }
        while let Ok(e) = rx.try_recv() {
            println!("{:?} {:?} {:?}", e.pestana, e.estado, e.detalle);
        }
    };
    sleep(Duration::from_secs(3));
    t.escribir("claude -p 'Responde solo ok' --model haiku --setting-sources 'project,local'\r");
    sleep(Duration::from_secs(30));
    ver("fin");
}
