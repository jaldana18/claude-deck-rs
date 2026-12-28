//! Terminales reales sobre ConPTY.
#![cfg(windows)]

use std::process::Command;
use std::time::{Duration, Instant};

use async_channel::Receiver;
use deck_pty::*;

fn abrir(o: OpcionesTerminal) -> (Terminal, Receiver<EventoTerminal>) {
    let (tx, rx) = async_channel::unbounded();
    (Terminal::abrir(&o, tx).unwrap(), rx)
}

fn opciones() -> OpcionesTerminal {
    let mut o = OpcionesTerminal::powershell(std::env::temp_dir());
    o.args.push("-NoProfile".into());
    o.columnas = 100;
    o.filas = 20;
    o
}

fn texto(p: &Pantalla) -> String {
    p.filas
        .iter()
        .map(|f| f.iter().map(|t| t.texto.as_str()).collect::<String>() + "\n")
        .collect()
}

fn hasta(que: &str, mut listo: impl FnMut() -> bool) {
    let t = Instant::now();
    while !listo() {
        assert!(t.elapsed() < Duration::from_secs(30), "no llegó: {que}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn escribe_lee_colores_redimensiona_y_termina() {
    let (t, rx) = abrir(opciones().de_pestana("p-7"));
    t.escribir(
        "Write-Host -ForegroundColor Red (\"ro\" + \"jo ñ 漢\"); $env:CLAUDE_DECK_RS_PESTANA\r",
    );
    hasta("la salida", || {
        let s = texto(&t.pantalla());
        s.contains("rojo ñ 漢") && s.contains("\np-7")
    });
    let p = t.pantalla();
    let rojo = p
        .filas
        .iter()
        .flatten()
        .find(|x| x.texto.starts_with("rojo"))
        .unwrap();
    assert_eq!(rojo.estilo.texto, Color::Paleta(9));
    assert_eq!(rojo.ancho, 9, "el carácter ancho ocupa dos columnas");

    t.redimensionar(60, 10);
    t.escribir("$Host.UI.RawUI.WindowSize.ToString() -replace ',','x'\r");
    hasta("el tamaño nuevo", || {
        texto(&t.pantalla()).contains("60x10")
    });
    assert_eq!(t.pantalla().filas.len(), 10);

    t.escribir("exit 3\r");
    hasta("el final", || {
        std::iter::from_fn(|| rx.try_recv().ok())
            .any(|e| e == EventoTerminal::Terminada { codigo: Some(3) })
    });
}

#[test]
fn el_historial_revive_en_otra_terminal() {
    let (t, _rx) = abrir(opciones());
    t.escribir("1..60 | % { \"linea-$_\" }; Write-Host -ForegroundColor Green ('x' * 130)\r");
    hasta("todas las líneas", || {
        t.volcado().contains(&"x".repeat(130))
    });
    let guardado = t.volcado();
    assert!(guardado.contains("linea-1\r\n"));
    drop(t);

    let mut o = opciones();
    o.columnas = 80;
    o.previo = Some(guardado);
    let (t, _rx) = abrir(o);
    t.escribir("'nue' + 'va'\r");
    hasta("la terminal nueva", || {
        texto(&t.pantalla()).contains("nueva")
    });
    let v = t.volcado();
    assert!(v.contains("linea-1\r\n") && v.contains("linea-60"));
    assert!(v.contains(&format!("\x1b[0;38;5;10m{}", "x".repeat(130))));
    assert!(v.find("linea-60").unwrap() < v.rfind("nueva").unwrap());

    t.desplazar_lineas(30);
    assert_eq!(t.pantalla().desplazamiento, 30);
    t.ir_al_final();
    assert_eq!(t.pantalla().desplazamiento, 0);
}

#[test]
fn al_soltarla_mueren_sus_procesos() {
    let (t, _rx) = abrir(opciones());
    t.escribir("'li' + 'sta'\r");
    hasta("la consola", || texto(&t.pantalla()).contains("lista"));
    let pid = t.pid().unwrap();
    let vivo = || {
        let s = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&s.stdout).contains(&pid.to_string())
    };
    assert!(vivo());
    t.cerrar();
    hasta("que muera el proceso", || !vivo());
}

#[test]
fn claude_solo_admite_ids_de_sesion() {
    let con = |s| OpcionesTerminal::claude("C:/", Some(s)).args.pop().unwrap();
    assert_eq!(
        con("7fe4d858-813c-44d0-a29f-db05379c8a98"),
        "claude --resume 7fe4d858-813c-44d0-a29f-db05379c8a98"
    );
    assert_eq!(con("x; calc"), "claude");
    assert_eq!(con("--help"), "claude");
}

#[test]
fn una_carpeta_inexistente_es_un_error() {
    let (tx, _rx) = async_channel::unbounded();
    assert!(Terminal::abrir(&OpcionesTerminal::powershell("C:/no/existe"), tx).is_err());
}
