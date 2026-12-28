# Claude Deck RS

Claude Deck reescrito en Rust + [GPUI](https://www.gpui.rs/): sesiones de Claude Code
por pestañas que sobreviven al reinicio, con la actividad de los agentes a la vista
(árbol de subagentes, tarjetas por herramienta y por llamada MCP), permisos como
tarjetas, terminal integrada, paneles de Git, configuración y Sprint de Azure DevOps.

Solo Windows. Sustituye a la versión Electron
([jaldana18/claude-deck](https://github.com/jaldana18/claude-deck)) a partir de la 1.0.0.

## Instalar

Requisito: Claude Code instalado (`claude` en `%APPDATA%\npm` o en `~\.local\bin`) y con
sesión iniciada (`claude auth login`).

- **Si tienes Claude Deck v1:** no hay que hacer nada. Cuando la Release esté marcada como
  la última, v1 la ofrece como actualización y se instala sola.
- **Instalación nueva:** descarga `ClaudeDeck-Setup-X.Y.Z.exe` de las
  [Releases de claude-deck](https://github.com/jaldana18/claude-deck/releases) y ejecútalo.
  Windows SmartScreen puede avisar porque el exe no está firmado: «Más información» →
  «Ejecutar de todas formas».

Qué hace el instalador:

- Copia la app a `%LOCALAPPDATA%\Programs\Claude Deck RS\`.
- Pone los accesos «Claude Deck» del escritorio y del menú Inicio apuntando a la app nueva.
  Si tenías v1 anclada en la barra de tareas, ese anclaje hay que cambiarlo a mano.
- Registra la desinstalación en «Aplicaciones instaladas» de Windows.
- **No desinstala v1 ni toca sus datos** (`%APPDATA%\claude-deck`). Al desinstalar la
  versión nueva, los accesos vuelven a v1.

Opciones: `/S` instala en silencio y `--force-run` abre la app al terminar.

### Primer arranque: importar de v1

En el primer arranque se importan de v1, sin modificarla:

- las pestañas con su sesión, modelo, modelo de respaldo y modo de permisos;
- los snippets;
- las preferencias por proyecto.

Las conversaciones no se copian: las dos apps leen los mismos transcripts de
`~\.claude\projects`. Para repetir la importación, abre la paleta (`Ctrl K`) y elige
«Importar de Claude Deck v1». No duplica nada.

Las pestañas abren **en pausa**: muestran su historial pero no arrancan Claude hasta que
escribes o pulsas «Reanudar». Si una sesión parece abierta en otra app, avisa antes.

## Uso

- `Ctrl /` o `F1` abre la hoja de atajos.
- `Ctrl K` abre la paleta de comandos, donde está todo lo demás.

Datos de la app en `%APPDATA%\ClaudeDeckRS\` (`deck-state.json` e historiales de terminal).

## Actualizaciones

La app consulta las Releases de `jaldana18/claude-deck` a los 15 s de arrancar y cada 4 h.
También puedes buscar a mano con «Buscar actualizaciones», en la paleta o al pasar el ratón
por la versión de la barra de estado. Si hay una versión nueva, avisa; al aceptar, descarga
el instalador y lo ejecuta en silencio.

## Desarrollo

Requisitos:

- Rust estable con la toolchain MSVC (`rustup default stable-x86_64-pc-windows-msvc`).
- Visual Studio Build Tools con la carga «Desarrollo para el escritorio con C++».

```powershell
cargo run -p deck-app                 # la app, en debug
cargo run -p deck-app -- C:\ruta      # abriendo una carpeta
cargo test --workspace
cargo clippy --workspace
```

`.cargo/config.toml` limita la compilación a 4 jobs: el PC es compartido.

Variables de entorno útiles para probar sin tocar la instalación real:

| Variable | Efecto |
|---|---|
| `DECK_DATOS` | Carpeta de datos alternativa. La instancia es independiente de la instalada. |
| `DECK_SIN_FOCO=1` | La ventana abre sin robar el foco ni ponerse delante. |

Estructura:

| Crate | Qué hace |
|---|---|
| `claude-protocol` | Protocolo stream-json del CLI `claude`: proceso, mensajes y control (permisos, interrupción, modo). |
| `deck-core` | Modelo de actividad de agentes, sesión (comandos y eventos), gestor de pestañas y transcripts. |
| `deck-store` | Estado persistente, escritura atómica e importador de v1. |
| `deck-git` | Grafo de commits con carriles. |
| `deck-config` | Agentes, skills, hooks y MCP del proyecto y del usuario, con activación reversible. |
| `deck-pty` | Terminales sobre ConPTY. |
| `deck-hooks` | Servidor de hooks (puerto 43118, u otro libre) para el estado de las pestañas de terminal. |
| `deck-sprint` | Sprint de Azure DevOps mediante un cliente MCP propio. |
| `deck-app` | La interfaz GPUI. |
| `instalador` | Instalador propio, que lleva dentro `deck-app.exe`. |

Más detalle en `docs/arquitectura-backend.md`. El estado de cada pieza está en
`docs/seguimiento.md` y el diseño de referencia en `diseno/claude-deck-2/`.

## Publicar una versión

1. **Subir la versión** en `crates/deck-app/Cargo.toml` (`version = "X.Y.Z"`). Es la única
   fuente: el instalador y la barra de estado la toman de ahí.
2. **Probar:**

   ```powershell
   cargo test --workspace
   cargo clippy --workspace
   ```

3. **Empaquetar:**

   ```powershell
   powershell -File tools\empaquetar.ps1
   ```

   Genera `target\dist\ClaudeDeck-Setup-X.Y.Z.exe`, compilado en release y sin depender del
   Visual C++ Redistributable, e imprime su SHA256.
4. **Commit, tag y push** en este repo:

   ```powershell
   git commit -am "vX.Y.Z — resumen"
   git tag vX.Y.Z
   git push
   git push origin vX.Y.Z
   ```

5. **Release en el repo de v1**, donde buscan los dos actualizadores. Pruébala primero como
   prerelease, que los actualizadores ignoran:

   ```powershell
   gh release create vX.Y.Z target\dist\ClaudeDeck-Setup-X.Y.Z.exe `
     -R jaldana18/claude-deck --prerelease --title "vX.Y.Z — resumen" --notes "..."
   ```

   Cuando esté probada, márcala como la última y llegará a todos:

   ```powershell
   gh release edit vX.Y.Z -R jaldana18/claude-deck --prerelease=false --latest
   ```

Respeta estas reglas, porque los actualizadores dependen de ellas:

- El tag debe ser `vX.Y.Z`.
- El asset debe llamarse exactamente `ClaudeDeck-Setup-X.Y.Z.exe`.
- La versión tiene que ser mayor que la última publicada. Las de v1 van por la 0.36.x.
