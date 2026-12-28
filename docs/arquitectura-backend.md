# Claude Deck RS — arquitectura del backend

Reescritura de Claude Deck (Electron) en Rust. Este documento cubre el backend; la
interfaz GPUI se diseña aparte y consume el backend solo a través de la API de
`deck-core` (comandos de entrada, eventos de salida).

## Principios

1. **La UI no conoce el protocolo de `claude`.** Habla con `deck-core` mediante dos
   tipos serializables: `Comando` (entrada) y `Evento` (salida). Por eso el acceso
   remoto se puede añadir después sin tocar las sesiones: un gateway que escuche los
   mismos eventos y acepte un subconjunto permitido de comandos (lista blanca
   declarada a mano, como hoy en `remote/api.ts`).
2. **Tolerancia al protocolo.** El protocolo stream-json no está documentado y cambia
   con cada versión del CLI. Todo mensaje o subtipo desconocido se conserva como
   `serde_json::Value` y se ignora sin romper la sesión.
3. **Sin tokio.** El ecosistema `smol` (`async-process`, `async-channel`,
   `futures-lite`) es el mismo que usa GPUI, así que el backend corre en el executor
   de GPUI o en uno propio de `smol` en los tests, sin un segundo runtime.
4. **Convivencia con la app Electron.** Directorio de datos propio
   (`%APPDATA%\ClaudeDeckRS`), puerto de hooks **43118** o uno libre (la app actual usa 43117) y
   marcador de hooks distinto. La desactivación reversible de config usa el mismo
   esquema que la app actual (`*.deck-disabled`, `.claude/deck-disabled.json`) para
   que las dos vean el mismo estado.

## Crates

```
crates/
  claude-protocol/   Protocolo stream-json con el CLI: tipos, proceso, control.
  deck-core/         Sesiones, árbol de agentes, tarjetas, salud; API Comando/Evento.
  deck-store/        Persistencia del estado y resurrección de pestañas.
  deck-config/       Escáner y activar/desactivar de agentes, skills, hooks y MCP.
  deck-git/          Grafo de ramas y commits (vía `git` CLI, sin libgit2).
  deck-pty/          ConPTY + emulación para la terminal integrada.
  deck-hooks/        Servidor HTTP de hooks para pestañas terminal.
  deck-sprint/       Sprint de Azure DevOps vía el MCP del usuario.
  deck-app/          (fase UI) binario GPUI.
```

### `claude-protocol`

Aislado y sin dependencias de la app; reimplementa lo que el Agent SDK hace en
`sdk.mjs`:

- **Lanzamiento.** Localiza `claude.exe` (npm global en
  `%APPDATA%\npm\node_modules\@anthropic-ai\claude-code\bin`, o `~\.local\bin`) y lo
  arranca con `--output-format stream-json --verbose --input-format stream-json
  --permission-prompt-tool stdio`, más las opciones de sesión: `--model`,
  `--permission-mode`, `--resume=<id>`, `--setting-sources=user,project,local` (o sin
  `user` si el proyecto no usa la configuración global), `--effort`,
  `--fallback-model`, `--max-turns`, `--add-dir`, `--thinking-display summarized`,
  `--include-partial-messages`.
- **Entrada (stdin).** Mensajes de usuario
  `{"type":"user","message":{"role":"user","content":[...]},"parent_tool_use_id":null,"session_id":""}`
  y peticiones de control `{"type":"control_request","request_id":…,"request":{"subtype":…}}`.
- **Salida (stdout).** Un `enum Mensaje` etiquetado por `type`: `system` (con
  subtipos `init`, `status`, `task_started`, `task_progress`, `task_updated`,
  `task_notification`, `compact_boundary`, `api_retry`…), `assistant`, `user`,
  `stream_event`, `result`, `rate_limit_event`, `control_request`,
  `control_response`, y `Desconocido(Value)` para lo demás.
- **Control.** Cada petición nuestra lleva un `request_id`; un mapa de pendientes con
  `oneshot` resuelve la respuesta (`success` / `error`). Las peticiones del CLI hacia
  nosotros (`can_use_tool`, `hook_callback`, `mcp_message`) se entregan como eventos;
  `can_use_tool` se responde con
  `{"behavior":"allow","updatedInput":…,"updatedPermissions"?:…,"toolUseID":…}` o
  `{"behavior":"deny","message":…,"toolUseID":…}`. Un subtipo que no manejamos se
  contesta con `error`, igual que el SDK, para que el CLI no se quede esperando.
- **Operaciones mínimas:** `initialize`, enviar mensaje, `interrupt`,
  `set_permission_mode`, `set_model`, `get_context_usage`, responder permiso, cerrar.

**Validado el 2026-12-27 con `claude` 2.1.358** (capturas en
`crates/claude-protocol/tests/fixtures`, generadas con `tools/sonda/sonda.mjs`):

| Escenario | Resultado |
|---|---|
| `initialize` | Responde modelos, comandos y cuenta (anonimizada en el fixture). |
| Mensaje + streaming | `stream_event` con deltas, después `assistant` y `result/success`. |
| Permiso aprobado | `control_request/can_use_tool` → respuesta `allow` → el archivo se escribe. |
| Permiso denegado | Respuesta `deny` → el modelo recibe el rechazo y termina. |
| `set_permission_mode` | `control_response` con éxito. |
| `interrupt` en mitad del streaming | El turno termina con `result/error_during_execution`. |
| `Edit` | `tool_use_result.structuredPatch` trae el diff ya calculado por bloques (` `/`-`/`+`). |
| MCP | Herramienta normal `mcp__<servidor>__<herramienta>`; el permiso trae `mcp_server` y `display_name`; el error llega como `tool_result` con `is_error`. Antes de usarla, el modelo la carga con `ToolSearch`. |
| Subagente | `tool_use` `Agent` con id X; los mensajes del subagente traen `parent_tool_use_id = X`; `task_started` / `task_progress` / `task_updated` / `task_notification` aportan tipo, tokens, duración y estado. |

**Comprobado después** (mismas herramientas, capturas del mismo nombre):

| Qué | Resultado |
|---|---|
| `stop_task` con `task_id` | Funciona. Responde éxito aunque la tarea no exista: la confirmación es `task_updated`/`killed`. |
| Mensaje a un subagente | No soportado: `send_message`, `send_task_message`, `message_task` y `task_message` devuelven «Unsupported control request subtype». `send_task_message` existe en el binario, marcado como interno. |
| Mensaje de usuario con `parent_tool_use_id` | Lo recibe el agente principal, no el subagente. |
| `AskUserQuestion` | `allow` con `updatedInput.answers = {pregunta: respuesta}`; opción múltiple separada por «, »; admite texto libre. |
| Imagen y documento en el mensaje | Funciona; una imagen de 20 MB la reduce el propio CLI. `@"ruta"` en el texto incluye el archivo. |
| `apply_flag_settings {autoCompactEnabled}` | Cambia en vivo el autocompactado propio del CLI. `autoCompactWindow` no cambió el umbral de Haiku. |
| `initialize {perTaskStopAffordance}` | `interrupt` deja vivos los subagentes en segundo plano. |
| Turno interrumpido | `terminal_reason` empieza por `aborted_`; el `subtype` es el mismo que el de un error. |
| Resultado de herramienta de un subagente | Para `Edit` y `Write` llega sin `tool_use_result`, ni por stdout ni en su transcript. |

**Modelo distinto del pedido.** Con `--model haiku` pueden responder otros modelos por
dos causas ajenas al backend:

- El CLI cambia Haiku por Sonnet en modo plan (captura `modo.jsonl`, sin configuración
  del usuario).
- Los plugins del usuario, declarados en `CLAUDE_CODE_PLUGIN_DIRS` de su `settings.json`:
  `portero` elige el modelo de cada prompt según su complejidad y `subagentes-por-rol`
  manda a Opus los subagentes cuya descripción habla de revisar. En la sesión donde se
  vio, `portero` consta en `subagents/model-calls` y el subagente en Opus se llamaba
  «Revisar proyecto».

Sin plugins y fuera del modo plan, el principal y los subagentes sin `model` usaron
Haiku.

### `deck-core`

El corazón de la app y lo que consume la UI.

- **`GestorSesiones`.** Una `Sesion` por pestaña de modo agentes; arranca, reanuda,
  envía y detiene. Cada sesión tiene una tarea que lee los mensajes del protocolo y
  los pasa por el reductor.
- **Reductor de actividad (puro y testeable con los fixtures).** Convierte mensajes
  en un modelo de vista:
  - `ArbolAgentes`: nodo raíz (agente principal) e hijos por cada `tool_use` de
    `Agent`/`Task`; cada nodo con tipo de subagente, modelo, estado, tokens, costo y
    tiempo (de `task_*` y `result`).
  - `Tarjeta` por cada `tool_use`: herramienta, servidor MCP (si el nombre es
    `mcp__<servidor>__<herramienta>`), entrada, resultado, error, inicio/fin y
    duración, agente al que pertenece. Las de `Edit`/`Write`/`MultiEdit` traen el
    diff ya calculado.
  - `Permiso` pendiente enlazado a su tarjeta por `tool_use_id`.
  - Texto del asistente (con deltas para el streaming) y plan de tareas (`TodoWrite`).
- **Salud.** Contexto ocupado (`get_context_usage`), tokens, turnos, costo y modelo;
  umbral de aviso para compactar y opción de autocompactar (envía `/compact` al
  terminar el turno en curso).
- **API.** `enum Comando` (crear pestaña, enviar, interrumpir, responder permiso,
  cambiar modo o modelo, cerrar…) y `enum Evento` (cambio de árbol, tarjeta nueva o
  actualizada, permiso pedido o resuelto, salud, estado de pestaña…), ambos `serde`.
  La UI recibe eventos por `async_channel` y aplica los cambios a su estado.

### `deck-store`

- `%APPDATA%\ClaudeDeckRS\deck-state.json` versionado (pestañas, workspaces por
  proyecto, preferencias por proyecto, layout de paneles), con escritura atómica
  (archivo temporal + renombrado) y debounce.
- **Resurrección:** al arrancar, cada pestaña guardada con `claude_session_id` se
  relanza con `--resume=<id>`. El historial se repinta leyendo el transcript local
  `~\.claude\projects\<proyecto>\<id>.jsonl` (el mismo reductor de `deck-core`
  sirve para reconstruir el árbol y las tarjetas).

### `deck-config`, `deck-git`, `deck-hooks`

Ports directos de `configScanner.ts` + `configToggle.ts`, `gitPanel.ts` y
`hookServer.ts`. El servidor de hooks solo hace falta para pestañas en modo terminal
clásico: las de modo agentes reciben todo por el protocolo.

### Sprint de Azure DevOps

La app actual llama al MCP `azure-devops` por su cuenta (`mcpBoard.ts`). Se porta
como cliente MCP mínimo por stdio en un crate propio cuando se aborde el widget.

## Riesgos

1. **Protocolo sin documentar.** Mitigación: parseo tolerante, fixtures reales,
   comprobación de `claude_code_version` en `init` y volver a pasar la sonda cuando
   se actualice el CLI.
2. **GPUI en Windows.** Necesita MSVC y el Windows SDK (hoy Visual Studio no tiene
   las herramientas de C++). El backend compila con la toolchain GNU mientras tanto.
3. **Recursos del equipo.** `.cargo/config.toml` limita `build.jobs = 4`; no se
   compila en paralelo con otras tareas pesadas.
4. **Transcripts sin documentar** para repintar el historial: misma mitigación que el
   protocolo.

## Fases del backend

1. **`claude-protocol`** ✅ — tipos, proceso, control y tests contra los fixtures, más
   el ejemplo `sonda` (`cargo run -p claude-protocol --example sonda`), probado contra
   el CLI real.
2. **`deck-core`** ✅ — reductor de actividad (árbol, tarjetas, permisos, salud, plan)
   probado con los cinco fixtures; `Sesion` con la API Comando/Evento y
   autocompactado; `Gestor` de pestañas. Al cerrar stdin tras un turno interrumpido,
   el CLI sale con código 1: no es un fallo.
3. **`deck-store`** ✅ — persistencia atómica (un archivo dañado se aparta y no impide
   arrancar), resurrección con `--resume` y repintado desde el transcript. Probado de
   punta a punta con `cargo run -p deck-core --example resurreccion`. El
   repintado incluye los subagentes, que el CLI guarda en archivos aparte.
4. **`deck-config`, `deck-git`, `deck-hooks`.**
5. **PTY, búsqueda global, notificaciones, sprint.**

La UI GPUI entra cuando esté su diseño, sobre la API de `deck-core`.

## Terminal, hooks y sprint

**`deck-pty`.** `Terminal` une ConPTY y emulador (`alacritty_terminal`). La UI
pinta `pantalla()` cuando llega `EventoTerminal::Cambio`, que no se repite hasta
que la lee. `volcado()` se guarda con `Store::guardar_historial` y vuelve en
`OpcionesTerminal::previo`. Soltar la `Terminal` mata sus procesos.

**`deck-hooks`.** `ServidorHooks::iniciar(PUERTO, tx)` prefiere el 43118, que es
también el puerto por defecto del acceso remoto de la app Electron; si está
ocupado toma uno libre. Por eso el puerto no va escrito en los hooks: cada
terminal lo recibe con `OpcionesTerminal::con_hooks(servidor.puerto())`, y un
`claude` lanzado fuera de la app no avisa a nadie. `instalar(cwd)` escribe en
`.claude/settings.local.json` y solo toca las entradas con la marca
`#claude-deck-rs`. El servidor exige una cabecera propia y `Host` local para que
una web no pueda falsear estados.

**`deck-sprint`.** Una `Azure` por app comparte un proceso MCP propio (nunca el
de Claude Code), en un job de Windows para que no queden huérfanos. Solo lee. Un
servidor que venga del `.mcp.json` del proyecto no se lanza si el usuario no lo
aprobó en Claude Code: sería ejecutar código del repositorio.
