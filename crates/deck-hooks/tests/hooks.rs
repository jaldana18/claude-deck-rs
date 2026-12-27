use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use async_channel::Receiver;
use deck_hooks::*;
use serde_json::{Value, json};

fn servidor(puerto: u16) -> (ServidorHooks, Receiver<EventoHook>) {
    let (tx, rx) = async_channel::unbounded();
    let (s, futuro) = ServidorHooks::iniciar(puerto, tx).unwrap();
    smol::spawn(futuro).detach();
    (s, rx)
}

fn peticion(a: SocketAddr, cabeceras: &str, cuerpo: &str) -> String {
    let mut s = TcpStream::connect(a).unwrap();
    write!(
        s,
        "POST /evento?pestana=t-1 HTTP/1.1\r\n{cabeceras}Content-Length: {}\r\n\r\n{cuerpo}",
        cuerpo.len()
    )
    .unwrap();
    let mut r = String::new();
    s.read_to_string(&mut r).unwrap();
    r
}

const PARADA: &str = r#"{"hook_event_name":"Stop","session_id":"s1","cwd":"C:\\p"}"#;

#[test]
fn recibe_eventos_y_rechaza_a_los_ajenos() {
    let (s, rx) = servidor(0);
    let a = s.direccion();
    let host = format!("Host: {a}\r\n");
    let r = peticion(a, &format!("{host}X-Claude-Deck: rs\r\n"), PARADA);
    assert!(r.starts_with("HTTP/1.1 200"));
    let e = rx.recv_blocking().unwrap();
    assert_eq!(e.pestana.as_deref(), Some("t-1"));
    assert_eq!(
        (e.session_id.as_str(), e.estado),
        ("s1", EstadoTerminal::Terminada)
    );

    // Sin la cabecera propia (lo que podría mandar una web) o con otro Host.
    assert!(peticion(a, &host, PARADA).starts_with("HTTP/1.1 403"));
    let otro = "Host: malo.example:80\r\nX-Claude-Deck: rs\r\n";
    assert!(peticion(a, otro, PARADA).starts_with("HTTP/1.1 403"));
    // Basura: se responde y se sigue atendiendo.
    peticion(a, &format!("{host}X-Claude-Deck: rs\r\n"), "no es json");
    assert!(rx.is_empty());

    // Ocupado: toma otro. Al soltar el servidor, el puerto queda libre.
    let (otro, _) = servidor(a.port());
    assert_ne!(otro.puerto(), a.port());
    drop(s);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(servidor(a.port()).0.puerto(), a.port());
}

fn temporal(n: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("deck-hooks-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join(".claude")).unwrap();
    d
}

#[test]
fn instalar_y_quitar_respetan_lo_ajeno() {
    let d = temporal("instalar");
    let f = d.join(".claude/settings.local.json");
    // Un hook del usuario y uno de la app Electron en el mismo evento.
    let original = json!({
        "permissions": {"allow": ["Bash(ls)"]},
        "hooks": {
            "Stop": [
                {"hooks": [{"type": "command", "command": "echo mio"}]},
                {"hooks": [{"type": "command", "command": "powershell x #claude-deck-notify"}]}
            ],
            "PreToolUse": []
        }
    });
    std::fs::write(&f, original.to_string()).unwrap();
    let leer = || serde_json::from_str::<Value>(&std::fs::read_to_string(&f).unwrap()).unwrap();

    assert!(!instalados(&d));
    instalar(&d).unwrap();
    instalar(&d).unwrap();
    assert!(instalados(&d));
    let v = leer();
    assert_eq!(
        v["hooks"]["Stop"].as_array().unwrap().len(),
        3,
        "sin duplicar"
    );
    assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
    quitar(&d).unwrap();
    assert_eq!(leer(), original);

    std::fs::write(&f, "{ roto").unwrap();
    assert!(instalar(&d).is_err(), "no se pisa un archivo ilegible");
    std::fs::remove_dir_all(&d).unwrap();
}

/// El comando tal como lo lanza Claude Code: con el shell de por medio y el
/// JSON por stdin.
#[test]
#[cfg(windows)]
fn el_comando_instalado_llega_al_servidor() {
    let (s, rx) = servidor(0);
    let d = temporal("comando");
    let guion = d.join("hook.ps1");
    std::fs::write(&guion, comando_hook()).unwrap();
    let mut h = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&guion)
        .env(VAR_PESTANA, "t-9")
        .env(VAR_PUERTO, s.puerto().to_string())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let cuerpo = json!({"hook_event_name":"Notification","session_id":"s","message":"¿Permiso? ñ"});
    h.stdin
        .take()
        .unwrap()
        .write_all(cuerpo.to_string().as_bytes())
        .unwrap();
    assert!(h.wait().unwrap().success());
    let e = rx.try_recv().expect("el hook llegó");
    assert_eq!(e.pestana.as_deref(), Some("t-9"));
    assert_eq!(e.detalle.as_deref(), Some("¿Permiso? ñ"));
    std::fs::remove_dir_all(&d).unwrap();
}
