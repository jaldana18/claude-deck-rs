//! Icono y datos de versión del ejecutable: sin ellos los accesos directos y
//! el Administrador de tareas lo muestran sin nombre.

use std::path::Path;

fn main() {
    // La interfaz se maqueta con recursión en el hilo principal, que en Windows
    // solo tiene 1 MB de pila.
    println!("cargo::rustc-link-arg-bins=/STACK:8388608");
    let icono = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/claude-deck.ico");
    println!("cargo::rerun-if-changed={}", icono.display());
    let v = env!("CARGO_PKG_VERSION");
    let numeros = v.replace('.', ",");
    let icono = icono.display().to_string().replace('\\', "/");
    let rc = Path::new(&std::env::var("OUT_DIR").unwrap()).join("app.rc");
    std::fs::write(
        &rc,
        format!(
            r#"1 ICON "{icono}"
1 VERSIONINFO
FILEVERSION {numeros},0
PRODUCTVERSION {numeros},0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "Claude Deck"
      VALUE "ProductName", "Claude Deck"
      VALUE "FileVersion", "{v}"
      VALUE "ProductVersion", "{v}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
        ),
    )
    .unwrap();
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
