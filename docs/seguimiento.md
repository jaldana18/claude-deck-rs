# Seguimiento de Claude Deck RS

Todo lo pedido (en `claude-deck/docs/prompt-claude-deck-rs.md` y después en la
conversación) con su estado. Reglas:

- Estados: `Terminado`, `En curso`, `Encolado`.
- `En curso` lleva `Quién:` (backend, subagente frontend).
- `Encolado` lleva `Motivo:` concreto y `Desbloquea:`. «Hay otras cosas antes» no
  es motivo. El monitor marca como alerta cualquier `Encolado` sin `Motivo:`.

## Backend (rama `backend`, worktree `claude-deck-rs`)

| Pieza | Estado | Detalle |
|---|---|---|
| Protocolo stream-json en Rust (`claude-protocol`) | Terminado | Validado contra el CLI real; tests con capturas. |
| Usar el `claude` instalado y la suscripción | Terminado | `localizar_claude()`: npm global y `~/.local/bin`. |
| Respetar `~/.claude` y `.claude/`, con opción por proyecto de no usar la global | Terminado | `--setting-sources` según `PrefsProyecto.usa_config_global`. |
| Árbol de agentes, tarjetas de herramienta y MCP, permisos, salud, plan (`deck-core`) | Terminado | Reductor probado con cinco capturas reales. |
| Presente, no historial: tope de llamadas por agente | Terminado | `LIMITE_LLAMADAS = 8`. |
| Autocompactar | Terminado | `OpcionesDeck.autocompactar`. |
| Pestañas que sobreviven al reinicio (`deck-store`, `Gestor`) | Terminado | Probado con el ejemplo `resurreccion`. |
| Subagentes de turnos anteriores al retomar | Terminado | Ver «Datos al retomar». |
| Modo de permisos real | Terminado | `Salud::modo_permisos` y `Cambio::Modo`, también cuando lo cambia el CLI (al aprobar `ExitPlanMode`). El `Gestor` lo guarda para retomar, salvo `bypassPermissions`. |
| Detener un subagente | Terminado | `Comando::DetenerAgente` (`stop_task`). `Interrumpir` ya no mata a los que siguen en segundo plano. |
| Enviar un mensaje a un subagente | Encolado | Motivo: `claude` 2.1.358 lo rechaza por stdio («Unsupported control request subtype: send_task_message», captura `mensaje_subagente.jsonl`); un mensaje de usuario con `parent_tool_use_id` lo recibe el principal. Desbloquea: que el CLI acepte `send_task_message`. |
| Adjuntos en el mensaje | Terminado | `Comando::EnviarConAdjuntos`: imágenes y PDF incrustados, el resto como `@"ruta"`. |
| Cambiar el autocompactado en vivo | Terminado | `Comando::CambiarAutocompactado`; umbral vigente en `Salud::autocompactar`. |
| Responder a `AskUserQuestion` | Terminado | `Decision::Responder`: viaja en `updatedInput.answers`; el CLI entrega las respuestas al modelo. |
| Datos al retomar: costo, turnos, contexto y subagentes | Terminado | Subagentes desde `<sesión>/subagents/agent-*.jsonl`; costo de `cost-state`; ventana con `get_context_usage`. Transcripts de más de 32 MB: se repinta el final. |
| Contexto, costo y herramientas por agente | Terminado | El costo por agente es un reparto por tokens: el CLI solo lo da por modelo. |
| Turno interrumpido distinto de error, sin contar la espera | Terminado | `ResumenTurno::desenlace`, `espera_ms`, `costo_turno_usd`. |
| Números de línea en el diff de un subagente | Terminado | El CLI no manda `tool_use_result` de los subagentes; el backend reconstruye el diff leyendo el archivo. Si el texto nuevo aparece varias veces o la edición solo borra, no hay diff. |
| Modelo distinto del pedido | Terminado | No es del backend: ver «Modelo distinto del pedido» en `arquitectura-backend.md`. `Salud::modelo_sesion` permite mostrarlo. |
| Panel de configuración por proyecto: escáner y activar/desactivar reversible (`deck-config`) | Terminado | Port de `configScanner.ts` + `configToggle.ts`, mismo formato en disco que la app Electron; 7 tests. |
| Panel global de sesiones: `listar_sesiones()`, sesión ya abierta y renombrar | Terminado | Lee cabecera, cola y muestras; 47 sesiones reales (2 GB) en 0,33 s en debug. `Gestor::listar_sesiones`, `pestana_de_sesion`, `renombrar`, `titulo_automatico`; `titulo_manual` evita que un título automático pise el del usuario. |
| Grafo de Git (`deck-git`) | Terminado | Port de `gitPanel.ts` (rama, cambios, log con carriles); 6 tests. |
| Servidor de hooks para pestañas terminal (`deck-hooks`) | Terminado | Prefiere el puerto 43118; si está ocupado (es el del acceso remoto de la app Electron) toma uno libre y cada terminal lo lleva en su entorno. Probado con `claude -p` real en una terminal de `deck-pty`; `Notification` solo con el comando real, no con el CLI. |
| Sprint de Azure DevOps vía MCP `azure-devops` (`deck-sprint`) | Terminado | Backend 7ca9fb5; panel frontend 1c03da7. Sin probar con Azure real: responde 401, el usuario debe renovar la credencial. |
| Terminal PowerShell integrada (ConPTY) | Terminado | Backend `deck-pty`/`deck-hooks`; frontend b937b1b (consola por proyecto y pestaña con la TUI de Claude). Sin probar: copiar/pegar, historial restaurado y avisos de atención por hooks. |
| Búsqueda global de chats | Terminado | Frontend 4913e96 (paleta y panel de sesiones). |
| Importar de Claude Deck v1 (pestañas, snippets, preferencias) y sesiones dormidas hasta abrirlas | En curso | Quién: subagente frontend. Las conversaciones ya se ven: son los transcripts de `~/.claude/projects` (comprobadas las 9 pestañas de v1). |
| Versión 1.0.0: instalador propio (`ClaudeDeck-Setup-1.0.0.exe`, acepta `/S`) publicado en `jaldana18/claude-deck` para que v1 se actualice sola a la RS; actualizador de la RS con la misma fuente | En curso | Quién: subagente frontend (instalador y actualizador), luego yo (merge, push, prerelease y, tras la prueba del usuario, latest). |
| Acceso remoto desde el móvil | Encolado | Motivo: fuera de la primera versión por decisión del usuario. Desbloquea: decisión del usuario. La API Comando/Evento ya es serializable para añadirlo. |
| Agente ODD para Claude Code | Terminado | Skill `odd` (`.claude/skills/odd/`) + subagente `odd-verificador`; `claude` los reconoce. Instalados a nivel de este proyecto; para usarlos en todos, copiarlos a `~/.claude/`. |

## Frontend (rama `frontend`, worktree `claude-deck-rs-frontend`)

| Pieza | Estado | Detalle |
|---|---|---|
| Ventana GPUI con la estructura del diseño | Terminado | Rama `frontend` (5009a5c, cbc82c7). Probado con sesiones reales; capturas en `docs/capturas`. |
| Chat con compositor, modelo, modo de permisos y detener | Terminado | Rama `frontend` (5009a5c, cbc82c7). Probado con sesiones reales; capturas en `docs/capturas`. |
| Permisos pegados al campo de texto | Terminado | Rama `frontend` (5009a5c, cbc82c7). Probado con sesiones reales; capturas en `docs/capturas`. |
| Vista Flujo con tarjetas de herramientas y MCP, diff | Terminado | Rama `frontend` (5009a5c, cbc82c7). Probado con sesiones reales; capturas en `docs/capturas`. |
| Vistas Detalle y Global | Terminado | Rama `frontend` (5009a5c, cbc82c7). Probado con sesiones reales; capturas en `docs/capturas`. |
| Panel Salud | Terminado | Rama `frontend` (5009a5c, cbc82c7). Probado con sesiones reales; capturas en `docs/capturas`. |
| Pestañas reales con restauración, tema claro/oscuro | Terminado | Rama `frontend` (5009a5c, cbc82c7). Probado con sesiones reales; capturas en `docs/capturas`. |
| Pulido visual (chat con más jerarquía, superficies, selector de llamadas visibles) | Terminado | Rama `frontend` (6d1cd83…6b91cef). Capturas `chat`, `solo-chat`. |
| Renombrar sesiones, ancho fijo de pestañas, panel global de sesiones | Terminado | Backend 75a2940; frontend 6b91cef. El título manual vive en la pestaña (decisión: si se cierra, se pierde). |
| Pantalla de autocompactado, copiar código y comandos, markdown completo, paridad de UI con la app Electron | Terminado | Frontend 6b91cef. Sin probar en ejecución: «Copiado» y adjuntos (no se pisó el portapapeles del usuario). Snippets, resumen de archivos por turno y reintentar con otro modelo siguen en la cola del frontend. |
| Atajos de la app Electron mejorados (Ctrl+Tab, Ctrl+1..9, hoja de atajos) y modo «Solo chat» | Terminado | Frontend 6b91cef. Hoja de atajos con Ctrl+/; Ctrl+Tab por uso reciente con vista previa. |
| Centro de mando y chat amplio | Terminado | Frontend ccd8fd2. |
| Paleta de comandos, notificaciones de estado, modo bandeja | Terminado | Frontend 6b91cef (paleta) y 628c0f6 (avisos, bandeja, instancia única). |
| Ajustes de backend pedidos por el frontend | Terminado | Backend listo (ver su tabla); falta consumirlos en la interfaz. |

## Decisiones
- Se mantiene la estructura fija del diseño de Claude Deck 2 (chat + vista + barra lateral). Los paneles en mosaico del pedido original quedan descartados por decisión del usuario.

- Paneles Ramas y Configuración (b925a6b), snippets, archivos por turno y «Reintentar con…» (c2990c6): terminados. Decisiones del frontend (atajos, bandeja apagada por defecto, un panel lateral a la vez, instancia única) en el resumen de la entrega final.
