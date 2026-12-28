// Sonda del protocolo stream-json de `claude`: lanza el CLI como lo hace el
// Agent SDK, recorre un escenario y guarda cada línea (entrada y salida) en
// JSONL. Esas capturas son los fixtures de crates/claude-protocol.
//
// Uso: node sonda.mjs <escenario> <archivo-salida.jsonl>
// Escenarios: basico | denegar | editar | mcp | subagente | modo | preguntar |
// imagen | detener | mensaje_subagente | autocompactar | editar_subagente | modelo |
// retomar | interrumpir_fondo | interrumpir_herramienta | imagen_grande
//
// SONDA_FUENTES cambia --setting-sources y SONDA_RESUME retoma una sesión
// (con SONDA_CWD, la carpeta donde empezó).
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

const cwd = process.env.SONDA_CWD ?? mkdtempSync(join(tmpdir(), 'sonda-claude-'))
const args = [
  '--output-format', 'stream-json', '--verbose',
  '--input-format', 'stream-json',
  '--permission-prompt-tool', 'stdio',
  '--include-partial-messages',
  '--model', 'haiku',
  '--permission-mode', 'default',
  // Sin MCP ni config del usuario: la captura debe ser reproducible y no
  // tocar servidores externos.
  `--setting-sources=${process.env.SONDA_FUENTES ?? 'project,local'}`,
  '--strict-mcp-config'
]
if (escenario === 'mcp') {
  const servidor = join(dirname(fileURLToPath(import.meta.url)), 'mcp-eco.mjs')
  args.push('--mcp-config', JSON.stringify({ mcpServers: { prueba: { command: process.execPath, args: [servidor] } } }))
}
if (process.env.SONDA_RESUME) args.push(`--resume=${process.env.SONDA_RESUME}`)
// Lanzada desde otra sesión de Claude Code, la sonda heredaría su identidad.
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLAUDE|ANTHROPIC)/.test(k)))
const hijo = spawn(cli, args, { cwd, env, stdio: ['pipe', 'pipe', 'pipe'] })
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
let responder = null
function alPedirPermiso(msg) {
  const r = msg.request
  const propia = responder?.(r)
  if (propia) {
    enviar({ type: 'control_response', response: { subtype: 'success', request_id: msg.request_id, response: { toolUseID: r.tool_use_id, ...propia } } })
    return
  }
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
  },
  async modo() {
    await control({ subtype: 'initialize' })
    await control({ subtype: 'set_permission_mode', mode: 'plan' })
    usuario('Prepara un plan de una línea para crear hola.txt y preséntalo con ExitPlanMode.')
    await resultado()
    await control({ subtype: 'set_permission_mode', mode: 'acceptEdits' })
    usuario('Responde solo "ok".')
    await resultado()
  },
  async preguntar() {
    responder = (r) => r.tool_name === 'AskUserQuestion'
      ? { behavior: 'allow', updatedInput: { ...r.input, answers: Object.fromEntries(r.input.questions.map((q) => [q.question, q.multiSelect ? q.options.slice(0, 2).map((o) => o.label).join(', ') : 'Turquesa oscuro'])) } }
      : null
    await control({ subtype: 'initialize' })
    usuario('Usa AskUserQuestion con dos preguntas: una de opción única sobre mi color favorito (rojo, azul) y otra multiSelect sobre frutas (pera, uva, kiwi). Luego repite literalmente lo que respondí a cada una.')
    await resultado()
  },
  async imagen() {
    await control({ subtype: 'initialize' })
    // PNG rojo de 32×32 generado aquí para no depender de un archivo.
    const { deflateSync, crc32 } = await import('node:zlib')
    const trozo = (tipo, datos) => {
      const cuerpo = Buffer.concat([Buffer.from(tipo), datos])
      const largo = Buffer.alloc(4); largo.writeUInt32BE(datos.length)
      const crc = Buffer.alloc(4); crc.writeUInt32BE(crc32(cuerpo))
      return Buffer.concat([largo, cuerpo, crc])
    }
    const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(32, 0); ihdr.writeUInt32BE(32, 4); ihdr[8] = 8; ihdr[9] = 2
    const fila = Buffer.concat([Buffer.from([0]), Buffer.concat(Array(32).fill(Buffer.from([255, 0, 0])))])
    const png = Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), trozo('IHDR', ihdr), trozo('IDAT', deflateSync(Buffer.concat(Array(32).fill(fila)))), trozo('IEND', Buffer.alloc(0))])
    writeFileSync(join(cwd, 'clave.txt'), 'La clave es MANDARINA')
    enviar({ type: 'user', session_id: '', parent_tool_use_id: null, message: { role: 'user', content: [
      { type: 'image', source: { type: 'base64', media_type: 'image/png', data: png.toString('base64') } },
      { type: 'document', source: { type: 'text', media_type: 'text/plain', data: 'La contraseña es CIRUELA' }, title: 'nota.txt' },
      { type: 'text', text: `¿De qué color es la imagen, qué contraseña dice el documento y qué clave dice @"${join(cwd, 'clave.txt')}"? Responde sin usar herramientas.` }
    ] } })
    await resultado()
  },
  async detener() {
    await control({ subtype: 'initialize' })
    usuario('Lanza un subagente general-purpose (herramienta Agent) en primer plano que ejecute con Bash "sleep 45" y luego responda "fin". Cuando acabe o se detenga, responde solo "listo".')
    const t = await esperar((m) => m.type === 'system' && m.subtype === 'task_started' && m.task_type === 'local_agent')
    await esperar((m) => m.type === 'assistant' && m.parent_tool_use_id === t.tool_use_id)
    await new Promise((r) => setTimeout(r, 2000))
    await control({ subtype: 'stop_task', task_id: t.task_id })
    await resultado()
    await control({ subtype: 'stop_task', task_id: 'no-existe' })
  },
  async mensaje_subagente() {
    await control({ subtype: 'initialize' })
    usuario('Lanza un subagente general-purpose (herramienta Agent) que ejecute tres veces seguidas, en llamadas separadas, el comando Bash "sleep 6" y que al final diga todas las palabras clave que haya recibido. Luego repite lo que dijo.')
    const t = await esperar((m) => m.type === 'system' && m.subtype === 'task_started' && m.task_type === 'local_agent')
    await esperar((m) => m.type === 'assistant' && m.parent_tool_use_id === t.tool_use_id)
    // Lo que parecería razonable, para ver qué hace el CLI con ello.
    for (const subtype of ['send_message', 'send_task_message', 'message_task', 'task_message']) {
      await control({ subtype, task_id: t.task_id, agent_id: t.task_id, message: 'La palabra clave es GRANADA' })
    }
    enviar({ type: 'user', session_id: '', parent_tool_use_id: t.tool_use_id, message: { role: 'user', content: [{ type: 'text', text: 'La palabra clave es PAPAYA' }] } })
    await resultado()
    usuario('¿Has recibido tú o el subagente alguna palabra clave? Di cuál y quién la recibió. No uses herramientas.')
    await resultado()
  },
  async autocompactar() {
    await control({ subtype: 'initialize' })
    await control({ subtype: 'get_context_usage', detail: 'summary' })
    await control({ subtype: 'apply_flag_settings', settings: { autoCompactEnabled: false } })
    await control({ subtype: 'get_context_usage', detail: 'summary' })
    await control({ subtype: 'apply_flag_settings', settings: { autoCompactEnabled: true, autoCompactWindow: 100000 } })
    await control({ subtype: 'get_context_usage', detail: 'summary' })
    await control({ subtype: 'get_session_cost' })
  },
  async editar_subagente() {
    writeFileSync(join(cwd, 'notas.txt'), 'uno\ndos\ntres\n')
    await control({ subtype: 'initialize' })
    usuario('Lanza un subagente general-purpose (herramienta Agent) que en notas.txt cambie "dos" por "DOS" con Edit y luego cree nuevo.txt con "hola" usando Write. Después responde solo "listo".')
    await resultado()
    await control({ subtype: 'get_context_usage', detail: 'summary' })
  },
  async modelo() {
    // Sin pedir modelo para el subagente: qué hereda.
    await control({ subtype: 'initialize' })
    usuario('Lanza dos subagentes con la herramienta Agent, sin indicar "model": uno Explore y otro general-purpose. Cada uno debe responder solo "ok" sin usar herramientas. Luego responde "listo".')
    await resultado()
  },
  async retomar() {
    await control({ subtype: 'initialize' })
    await control({ subtype: 'get_context_usage', detail: 'summary' })
    usuario('Responde solo "ok".')
    await resultado()
  },
  async interrumpir_fondo() {
    await control({ subtype: 'initialize', perTaskStopAffordance: true })
    usuario('Lanza un subagente general-purpose (herramienta Agent, run_in_background true) que ejecute con Bash "sleep 12" y responda "fin". En cuanto lo lances, escribe los números del 1 al 300 en palabras, uno por línea.')
    await esperar((m) => m.type === 'system' && m.subtype === 'task_started' && m.task_type === 'local_agent')
    await esperar((m) => m.type === 'stream_event' && m.event?.delta?.type === 'text_delta')
    await control({ subtype: 'interrupt' })
    await resultado()
    await esperar((m) => m.type === 'system' && m.subtype === 'task_notification', 40_000)
    await resultado()
  },
  async interrumpir_herramienta() {
    await control({ subtype: 'initialize' })
    usuario('Ejecuta con Bash, en primer plano, "sleep 30".')
    await esperar((m) => m.type === 'assistant' && JSON.stringify(m.message.content).includes('"Bash"'))
    await new Promise((r) => setTimeout(r, 2500))
    await control({ subtype: 'interrupt' })
    await resultado()
  },
  async imagen_grande() {
    // Ruido de 2600×2600: ~20 MB sin compresión útil, por encima del límite de la API.
    const { deflateSync, crc32 } = await import('node:zlib')
    const { randomBytes } = await import('node:crypto')
    const trozo = (tipo, datos) => {
      const cuerpo = Buffer.concat([Buffer.from(tipo), datos])
      const largo = Buffer.alloc(4); largo.writeUInt32BE(datos.length)
      const crc = Buffer.alloc(4); crc.writeUInt32BE(crc32(cuerpo))
      return Buffer.concat([largo, cuerpo, crc])
    }
    const n = 2600
    const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(n, 0); ihdr.writeUInt32BE(n, 4); ihdr[8] = 8; ihdr[9] = 2
    const filas = Array.from({ length: n }, () => Buffer.concat([Buffer.from([0]), randomBytes(n * 3)]))
    const png = Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), trozo('IHDR', ihdr), trozo('IDAT', deflateSync(Buffer.concat(filas))), trozo('IEND', Buffer.alloc(0))])
    await control({ subtype: 'initialize' })
    enviar({ type: 'user', session_id: '', parent_tool_use_id: null, message: { role: 'user', content: [
      { type: 'image', source: { type: 'base64', media_type: 'image/png', data: png.toString('base64') } },
      { type: 'text', text: 'Describe la imagen en cinco palabras.' }
    ] } })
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
    .replace(/("(?:accountUuid|organizationUuid|organization|organizationName|organization_uuid|stored_login_organization_uuid)":)"[^"]*"/g, '$1"anonimo"')
  writeFileSync(salida, lineas.map((l) => anonimizar(JSON.stringify(l))).join('\n') + '\n')
  const tipos = lineas.map((l) => `${l.dir}:${l.msg?.type ?? ''}${l.msg?.subtype ? '/' + l.msg.subtype : ''}${l.msg?.request?.subtype ? '/' + l.msg.request.subtype : ''}`)
  const resumen = {}
  for (const t of tipos) resumen[t] = (resumen[t] ?? 0) + 1
  console.log(JSON.stringify({ escenario, lineas: lineas.length, cwd, resumen }, null, 1))
  if (stderr.trim()) console.log('STDERR:', stderr.slice(0, 1500))
}
