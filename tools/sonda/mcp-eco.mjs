// Servidor MCP mínimo por stdio para las capturas de la sonda: `eco` devuelve
// el texto y `falla` responde siempre con error.
import { createInterface } from 'node:readline'

const responder = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id, result }) + '\n')

const herramientas = [
  {
    name: 'eco',
    description: 'Devuelve el texto recibido',
    inputSchema: { type: 'object', properties: { texto: { type: 'string' } }, required: ['texto'] }
  },
  {
    name: 'falla',
    description: 'Siempre falla',
    inputSchema: { type: 'object', properties: {} }
  }
]

createInterface({ input: process.stdin }).on('line', (l) => {
  const m = JSON.parse(l)
  if (m.id === undefined) return
  switch (m.method) {
    case 'initialize':
      return responder(m.id, {
        protocolVersion: m.params?.protocolVersion ?? '2025-06-18',
        capabilities: { tools: {} },
        serverInfo: { name: 'prueba', version: '1.0.0' }
      })
    case 'tools/list':
      return responder(m.id, { tools: herramientas })
    case 'tools/call':
      if (m.params.name === 'eco') {
        return responder(m.id, { content: [{ type: 'text', text: `eco: ${m.params.arguments?.texto ?? ''}` }] })
      }
      return responder(m.id, { content: [{ type: 'text', text: 'Fallo provocado por la prueba' }], isError: true })
    default:
      return process.stdout.write(
        JSON.stringify({ jsonrpc: '2.0', id: m.id, error: { code: -32601, message: 'método no soportado' } }) + '\n'
      )
  }
})
