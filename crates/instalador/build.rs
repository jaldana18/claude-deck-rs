//! Mete `target/release/deck-app.exe` dentro del instalador. Sin él compila
//! igual, vacío, para que el resto del workspace no dependa de una release;
//! `tools/empaquetar.ps1` se asegura de que esté.

use std::path::Path;

fn main() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let exe = raiz.join("target/release/deck-app.exe");
    let manifiesto = raiz.join("crates/deck-app/Cargo.toml");
    let icono = raiz.join("crates/deck-app/assets/claude-deck.ico");
    for r in [&exe, &manifiesto, &icono] {
        println!("cargo::rerun-if-changed={}", r.display());
    }

    // La versión es la de la app: no hay otra que mantener al día.
    let texto = std::fs::read_to_string(&manifiesto).unwrap();
    let version = texto
        .lines()
        .find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"'))
        .expect("deck-app declara su versión");
    println!("cargo::rustc-env=VERSION_APP={version}");

    let salida = std::env::var("OUT_DIR").unwrap();
    let dentro = Path::new(&salida).join("app.exe");
    let release = std::env::var("PROFILE").is_ok_and(|p| p == "release");
    if release && exe.is_file() {
        std::fs::copy(&exe, &dentro).unwrap();
    } else {
        std::fs::write(&dentro, b"").unwrap();
    }

    let rc = Path::new(&salida).join("instalador.rc");
    let ruta = icono.display().to_string().replace('\\', "/");
    std::fs::write(&rc, format!("1 ICON \"{ruta}\"\n")).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
