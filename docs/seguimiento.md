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
| Subagentes de turnos anteriores al retomar | Encolado | Motivo: el transcript guarda las líneas de subagentes aparte (`isSidechain` y, en versiones nuevas, archivos por subagente); hace falta capturar uno real antes de parsearlo. Desbloquea: capturar una sesión con subagente y retomarla. |
| Panel de configuración por proyecto: escáner y activar/desactivar reversible (`deck-config`) | Terminado | Port de `configScanner.ts` + `configToggle.ts`, mismo formato en disco que la app Electron; 7 tests. |
| Grafo de Git (`deck-git`) | Terminado | Port de `gitPanel.ts` (rama, cambios, log con carriles); 6 tests. |
| Servidor de hooks para pestañas terminal (`deck-hooks`, puerto 43118) | Encolado | Motivo: solo lo usan las pestañas de terminal clásico, que aún no existen. Desbloquea: empezar la terminal ConPTY. |
| Sprint de Azure DevOps vía MCP `azure-devops` | Encolado | Motivo: necesita un cliente MCP propio por stdio y el diseño aún no tiene la UI del panel (Sprint sale como «próximamente»). Desbloquea: la UI del panel Sprint en el diseño (`deck-config` ya está terminado). |
| Terminal PowerShell integrada (ConPTY) | Encolado | Motivo: la fase 1 ya está entregada y el usuario la está revisando en la app; tocar la UI ahora mezclaría cambios con su revisión. Desbloquea: fin de la revisión de la fase 1. |
| Búsqueda global de chats | Encolado | Motivo: la UI ya existe, pero el usuario está revisando la fase 1 y la búsqueda va en la barra de título que revisa. Desbloquea: fin de la revisión de la fase 1. |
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
| Centro de mando y chat amplio | Encolado | Motivo: fuera de la fase 1 para que sea pequeña y demostrable. Desbloquea: aprobación de la fase 1. |
| Paleta de comandos, notificaciones de estado, modo bandeja | Encolado | Motivo: la fase 1 ya está entregada, falta que el usuario la revise y apruebe la fase 2. Desbloquea: aprobación del usuario. |
| Ajustes de backend pedidos por el frontend (modo de permisos real, detener subagente, respuesta a AskUserQuestion, datos al retomar, costo por agente) | Encolado | Motivo: se priorizan tras revisar la fase 1 con el usuario. Desbloquea: revisión de la fase 1. |

## Decisiones
- Se mantiene la estructura fija del diseño de Claude Deck 2 (chat + vista + barra lateral). Los paneles en mosaico del pedido original quedan descartados por decisión del usuario.
