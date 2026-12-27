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
| Subagentes de turnos anteriores al retomar | En curso | Quién: subagente backend (pedido del usuario: terminar lo faltante). |
| Panel de configuración por proyecto: escáner y activar/desactivar reversible (`deck-config`) | Terminado | Port de `configScanner.ts` + `configToggle.ts`, mismo formato en disco que la app Electron; 7 tests. |
| Panel global de sesiones: `listar_sesiones()`, sesión ya abierta y renombrar | Terminado | Lee cabecera, cola y muestras; 47 sesiones reales (2 GB) en 0,33 s en debug. `Gestor::listar_sesiones`, `pestana_de_sesion`, `renombrar`, `titulo_automatico`; `titulo_manual` evita que un título automático pise el del usuario. |
| Grafo de Git (`deck-git`) | Terminado | Port de `gitPanel.ts` (rama, cambios, log con carriles); 6 tests. |
| Servidor de hooks para pestañas terminal (`deck-hooks`, puerto 43118) | En curso | Quién: subagente backend (pedido del usuario: terminar lo faltante). |
| Sprint de Azure DevOps vía MCP `azure-devops` | En curso | Quién: backend (cliente MCP) y luego frontend (panel). |
| Terminal PowerShell integrada (ConPTY) | En curso | Quién: backend (`deck-pty`) y luego frontend (pestaña). |
| Búsqueda global de chats | En curso | Quién: subagente frontend, tras el pulido visual (cola enviada). |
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
| Pulido visual (chat con más jerarquía, superficies, selector de llamadas visibles) | En curso | Quién: subagente frontend. Pedido del usuario tras revisar la fase 1. |
| Renombrar sesiones, ancho fijo de pestañas, panel global de sesiones | En curso | Quién: backend (`listar_sesiones`, `titulo_manual`) y frontend (UI), con prioridad tras el pulido. |
| Pantalla de autocompactado, copiar código y comandos, markdown completo, paridad de UI con la app Electron | En curso | Quién: subagente frontend, con prioridad tras el pulido. |
| Atajos de la app Electron mejorados (Ctrl+Tab, Ctrl+1..9, hoja de atajos) y modo «Solo chat» | En curso | Quién: subagente frontend, misma prioridad que la paridad de UI. |
| Centro de mando y chat amplio | En curso | Quién: subagente frontend, tras el pulido visual (cola enviada). |
| Paleta de comandos, notificaciones de estado, modo bandeja | En curso | Quién: subagente frontend, tras el pulido visual (cola enviada). |
| Ajustes de backend pedidos por el frontend (modo de permisos real, detener subagente, respuesta a AskUserQuestion, datos al retomar, costo por agente) | En curso | Quién: subagente backend (pedido del usuario: terminar lo faltante). |

## Decisiones
- Se mantiene la estructura fija del diseño de Claude Deck 2 (chat + vista + barra lateral). Los paneles en mosaico del pedido original quedan descartados por decisión del usuario.
