// Sonda del protocolo stream-json de `claude`: lanza el CLI como lo hace el
// Agent SDK, recorre un escenario y guarda cada línea (entrada y salida) en
// JSONL. Esas capturas son los fixtures de crates/claude-protocol.
//
// Uso: node sonda.mjs <escenario> <archivo-salida.jsonl>
// Escenarios: basico | denegar | editar | mcp | subagente
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { mkdtempSync, writeFileSync, existsSync } from 'node:fs'
import { tmpdir, homedir } from 'node:os'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const [escenario, salida] = process.argv.slice(2)
if (!escenario || !salida) {
  console.error('uso: node sonda.mjs <basico|denegar|subagente> <salida.jsonl>')
  process.exit(2)
}

const candidatos = [
  join(process.env.APPDATA ?? '', 'npm', 'node_modules', '@anthropic-ai', 'claude-code', 'bin', 'claude.exe'),
  join(homedir(), '.local', 'bin', 'claude.exe')
]
const cli = candidatos.find((c) => existsSync(c))
if (!cli) throw new Error('No encuentro claude.exe')

const cwd = mkdtempSync(join(tmpdir(), 'sonda-claude-'))
const args = [
  '--output-format', 'stream-json', '--verbose',
  '--input-format', 'stream-json',
  '--permission-prompt-tool', 'stdio',
  '--include-partial-messages',
  '--model', 'haiku',
  '--permission-mode', 'default',
  // Sin MCP ni config del usuario: la captura debe ser reproducible y no
  // tocar servidores externos.
  '--setting-sources=project,local',
  '--strict-mcp-config'
]
if (escenario === 'mcp') {
  const servidor = join(dirname(fileURLToPath(import.meta.url)), 'mcp-eco.mjs')
  args.push('--mcp-config', JSON.stringify({ mcpServers: { prueba: { command: process.execPath, args: [servidor] } } }))
}
const hijo = spawn(cli, args, { cwd, stdio: ['pipe', 'pipe', 'pipe'] })
const t0 = Date.now()
const lineas = []
const registrar = (dir, msg) => lineas.push({ dir, t: Date.now() - t0, msg })

let esperas = []
createInterface({ input: hijo.stdout }).on('line', (l) => {
  let msg
  try { msg = JSON.parse(l) } catch { registrar('raw', l); return }
  registrar('out', msg)
  if (msg.type === 'control_request' && msg.request?.subtype === 'can_use_tool') alPedirPermiso(msg)
  esperas = esperas.filter((e) => !(e.pred(msg) && (e.resolve(msg), true)))
})
let stderr = ''
hijo.stderr.on('data', (d) => { stderr += d })

const enviar = (obj) => { registrar('in', obj); hijo.stdin.write(JSON.stringify(obj) + '\n') }
const esperar = (pred, ms = 120_000) => new Promise((resolve, reject) => {
  const e = { pred, resolve }
  esperas.push(e)
  setTimeout(() => reject(new Error('timeout esperando mensaje')), ms).unref()
})
let n = 0
const control = async (request) => {
  const request_id = `sonda-${++n}`
  enviar({ type: 'control_request', request_id, request })
  return esperar((m) => m.type === 'control_response' && m.response?.request_id === request_id)
}
const usuario = (texto) => enviar({
  type: 'user', session_id: '', parent_tool_use_id: null,
  message: { role: 'user', content: [{ type: 'text', text: texto }] }
})
const resultado = () => esperar((m) => m.type === 'result')

let politica = 'allow'
function alPedirPermiso(msg) {
  const r = msg.request
  const response = politica === 'allow'
    ? { behavior: 'allow', updatedInput: r.input, toolUseID: r.tool_use_id }
    : { behavior: 'deny', message: 'Denegado por la sonda', toolUseID: r.tool_use_id }
  enviar({ type: 'control_response', response: { subtype: 'success', request_id: msg.request_id, response } })
}

const escenarios = {
  async basico() {
    await control({ subtype: 'initialize' })
    usuario('Usa la herramienta Write para crear hola.txt con el texto "hola". No hagas nada más.')
    await resultado()
    await control({ subtype: 'set_permission_mode', mode: 'plan' })
    usuario('Escribe los números del 1 al 300 en palabras, uno por línea.')
    await esperar((m) => m.type === 'stream_event' && m.event?.type === 'content_block_delta')
    await control({ subtype: 'interrupt' })
    await resultado()
  },
  async denegar() {
    politica = 'deny'
    await control({ subtype: 'initialize' })
    usuario('Usa la herramienta Write para crear hola.txt con el texto "hola". Si no te dejan, termina sin reintentar.')
    await resultado()
  },
  async editar() {
    writeFileSync(join(cwd, 'notas.txt'), 'uno\ndos\ntres\n')
    await control({ subtype: 'initialize' })
    usuario('En notas.txt cambia la línea "dos" por "DOS" usando la herramienta Edit. No hagas nada más.')
    await resultado()
  },
  async mcp() {
    await control({ subtype: 'initialize' })
    usuario('Llama a la herramienta mcp__prueba__eco con texto "hola" y después a mcp__prueba__falla. Luego responde solo "listo".')
    await resultado()
  },
  async subagente() {
    writeFileSync(join(cwd, 'a.txt'), 'a')
    writeFileSync(join(cwd, 'b.txt'), 'b')
    await control({ subtype: 'initialize' })
    usuario('Lanza un subagente (herramienta Agent/Task, subagent_type "general-purpose") que liste los archivos de este directorio con Glob y te diga cuántos hay. Luego responde solo con ese número.')
    await resultado()
  }
}

try {
  await escenarios[escenario]()
} catch (e) {
  registrar('error', String(e))
} finally {
  hijo.stdin.end()
  await new Promise((r) => { hijo.on('exit', r); setTimeout(r, 15_000).unref() })
  hijo.kill()
  // La respuesta de `initialize` trae la cuenta (email y organización): los
  // fixtures van a git, así que cualquier email se sustituye.
  const anonimizar = (s) => s.replace(/[\w.+-]+@[\w-]+\.[\w.-]+/g, 'usuario@ejemplo.com')
  writeFileSync(salida, lineas.map((l) => anonimizar(JSON.stringify(l))).join('\n') + '\n')
  const tipos = lineas.map((l) => `${l.dir}:${l.msg?.type ?? ''}${l.msg?.subtype ? '/' + l.msg.subtype : ''}${l.msg?.request?.subtype ? '/' + l.msg.request.subtype : ''}`)
  const resumen = {}
  for (const t of tipos) resumen[t] = (resumen[t] ?? 0) + 1
  console.log(JSON.stringify({ escenario, lineas: lineas.length, cwd, resumen }, null, 1))
  if (stderr.trim()) console.log('STDERR:', stderr.slice(0, 1500))
}
