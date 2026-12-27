//! Regenera `crates/deck-app/assets/claude-deck.ico` desde sus SVG:
//!
//!   cargo run --manifest-path tools/iconos/Cargo.toml --target-dir target/iconos
//!
//! Con una carpeta como argumento deja además un PNG de cada tamaño.

use std::error::Error;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use ico::{IconDir, IconDirEntry, IconImage, ResourceType};
use resvg::{tiny_skia, usvg};

const TAMANOS: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];
/// Hasta aquí se usa el dibujo simplificado, ajustado a la rejilla de 16.
const PEQUENO: u32 = 24;

fn main() -> Result<(), Box<dyn Error>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/deck-app/assets");
    let muestras = std::env::args_os().nth(1).map(PathBuf::from);
    let leer = |n: &str| -> Result<usvg::Tree, Box<dyn Error>> {
        let datos = fs::read(dir.join(n))?;
        Ok(usvg::Tree::from_data(&datos, &usvg::Options::default())?)
    };
    let (grande, chico) = (leer("claude-deck.svg")?, leer("claude-deck-16.svg")?);

    let mut icono = IconDir::new(ResourceType::Icon);
    for lado in TAMANOS {
        let arbol = if lado <= PEQUENO { &chico } else { &grande };
        let mut lienzo = tiny_skia::Pixmap::new(lado, lado).ok_or("tamaño nulo")?;
        let escala = lado as f32 / arbol.size().width();
        resvg::render(
            arbol,
            tiny_skia::Transform::from_scale(escala, escala),
            &mut lienzo.as_mut(),
        );
        if let Some(d) = &muestras {
            fs::create_dir_all(d)?;
            lienzo.save_png(d.join(format!("icono-{lado}.png")))?;
        }
        let rgba = lienzo
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        let imagen = IconImage::from_rgba_data(lado, lado, rgba);
        // Windows solo espera PNG en el de 256.
        icono.add_entry(if lado == 256 {
            IconDirEntry::encode_as_png(&imagen)?
        } else {
            IconDirEntry::encode_as_bmp(&imagen)?
        });
    }
    icono.write(File::create(dir.join("claude-deck.ico"))?)?;
    Ok(())
}
