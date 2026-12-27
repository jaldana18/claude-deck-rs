//! Catálogo de sesiones sobre transcripts anonimizados y uno grande generado.

use std::io::Write;
use std::path::{Path, PathBuf};

use deck_core::sesiones::{leer_sesion, listar_sesiones_en};
use deck_core::{OrigenTitulo, SesionEnDisco};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/projects")
}

fn buscar<'a>(s: &'a [SesionEnDisco], id: &str) -> &'a SesionEnDisco {
    s.iter().find(|s| s.session_id.ends_with(id)).unwrap()
}

#[test]
fn lista_con_titulo_cwd_y_rama() {
    let s = listar_sesiones_en(&fixtures()).unwrap();
    // La que no tiene conversación se omite.
    assert_eq!(s.len(), 3);
    assert!(s.is_sorted_by(|a, b| a.modificada_ms >= b.modificada_ms));

    let carrito = buscar(&s, "1111-0000-4000-8000-000000000001");
    assert_eq!(carrito.cwd, PathBuf::from(r"C:\Proyectos\tienda_ñ"));
    assert!(
        carrito
            .titulo
            .starts_with("Arregla el carrito de la compra")
    );
    assert!(carrito.titulo.ends_with('…') && carrito.titulo.chars().count() <= 80);
    assert_eq!(carrito.origen_titulo, OrigenTitulo::PrimerPrompt);
    assert_eq!(carrito.rama.as_deref(), Some("carrito"));
    assert_eq!(carrito.mensajes_aprox, 4);

    let comando = buscar(&s, "1111-0000-4000-8000-000000000002");
    assert_eq!(comando.titulo, "/revisar pagos");
    assert_eq!(comando.rama, None);

    let blog = buscar(&s, "2222-0000-4000-8000-000000000001");
    assert_eq!(blog.titulo, "Nombre del usuario");
    assert_eq!(blog.origen_titulo, OrigenTitulo::Manual);
}

#[test]
fn carpeta_inexistente_es_lista_vacia() {
    assert!(
        listar_sesiones_en(Path::new("C:/no/existe"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn archivo_grande_con_ultima_linea_enorme() {
    let ruta =
        std::env::temp_dir().join(format!("deck-sesion-grande-{}.jsonl", std::process::id()));
    let mut f = std::io::BufWriter::new(std::fs::File::create(&ruta).unwrap());
    let relleno = "x".repeat(2000);
    for i in 0..5000 {
        let tipo = if i % 2 == 0 { "user" } else { "assistant" };
        writeln!(f, r#"{{"type":"{tipo}","cwd":"C:\\p","gitBranch":"r","message":{{"content":"mensaje {i} {relleno}"}}}}"#).unwrap();
    }
    writeln!(f, r#"{{"type":"ai-title","aiTitle":"Título de la cola"}}"#).unwrap();
    writeln!(
        f,
        r#"{{"type":"attachment","contenido":"{}"}}"#,
        "y".repeat(400_000)
    )
    .unwrap();
    drop(f);
    let s = leer_sesion(&ruta).unwrap().unwrap();
    std::fs::remove_file(&ruta).unwrap();
    assert_eq!(s.titulo, "Título de la cola");
    assert!(
        (4000..6000).contains(&s.mensajes_aprox),
        "{}",
        s.mensajes_aprox
    );
}
