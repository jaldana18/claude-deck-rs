//! Lista las sesiones reales del PC y mide cuánto tarda.
//!
//!   cargo run --release -p deck-core --example sesiones

fn main() -> std::io::Result<()> {
    let t = std::time::Instant::now();
    let sesiones = deck_core::listar_sesiones()?;
    let tardo = t.elapsed();
    for s in &sesiones {
        println!(
            "{} {:>7} {:?} {} [{}] {}",
            &s.session_id[..8],
            s.mensajes_aprox,
            s.origen_titulo,
            s.cwd.display(),
            s.rama.as_deref().unwrap_or("-"),
            s.titulo
        );
    }
    println!("{} sesiones en {tardo:?}", sesiones.len());
    Ok(())
}
