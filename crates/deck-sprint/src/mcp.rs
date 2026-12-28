//! Cliente MCP mínimo por stdio: JSON-RPC, un mensaje por línea.

use std::time::Duration;

use async_process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use futures_lite::io::BufReader;
use futures_lite::{AsyncBufReadExt, AsyncWriteExt, FutureExt};
use serde_json::{Value, json};

use crate::ErrorSprint;
use crate::config::ConfigServidor;

const VERSION_PROTOCOLO: &str = "2025-06-18";
/// La primera vez `npx` puede tener que descargar el paquete.
const LIMITE_ARRANQUE: Duration = Duration::from_secs(120);
const LIMITE_LLAMADA: Duration = Duration::from_secs(60);

pub(crate) struct Conexion {
    // Antes que `_hijo`: al soltarla debe caer el árbol entero.
    #[cfg(windows)]
    _arbol: crate::arbol::Arbol,
    _hijo: Child,
    entrada: ChildStdin,
    salida: BufReader<ChildStdout>,
    siguiente: u64,
}

impl Conexion {
    pub async fn abrir(c: &ConfigServidor) -> Result<Conexion, ErrorSprint> {
        // En Windows son guiones `.cmd` y no se pueden lanzar directamente.
        let guion = cfg!(windows) && ["npx", "npm", "pnpm", "yarn"].contains(&c.programa.as_str());
        let mut cmd = if guion {
            let mut cmd = Command::new("cmd.exe");
            cmd.arg("/c").arg(&c.programa);
            cmd
        } else {
            Command::new(&c.programa)
        };
        cmd.args(&c.args)
            .envs(c.entorno.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            use async_process::windows::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut hijo = cmd.spawn().map_err(ErrorSprint::Arranque)?;
        let mut con = Conexion {
            #[cfg(windows)]
            _arbol: crate::arbol::Arbol::de(hijo.id()).map_err(ErrorSprint::Arranque)?,
            entrada: hijo.stdin.take().expect("stdin es un pipe"),
            salida: BufReader::new(hijo.stdout.take().expect("stdout es un pipe")),
            _hijo: hijo,
            siguiente: 0,
        };
        let inicio = json!({
            "protocolVersion": VERSION_PROTOCOLO,
            "capabilities": {},
            "clientInfo": { "name": "claude-deck-rs", "version": env!("CARGO_PKG_VERSION") }
        });
        con.pedir("initialize", inicio, LIMITE_ARRANQUE).await?;
        con.enviar(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await?;
        Ok(con)
    }

    /// Devuelve el texto de la herramienta; `isError` es un error.
    pub async fn llamar(&mut self, nombre: &str, args: &Value) -> Result<String, ErrorSprint> {
        let r = self
            .pedir(
                "tools/call",
                json!({ "name": nombre, "arguments": args }),
                LIMITE_LLAMADA,
            )
            .await?;
        let texto = r["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if r["isError"] == true {
            return Err(ErrorSprint::Herramienta(recortar(&texto)));
        }
        Ok(texto)
    }

    async fn pedir(
        &mut self,
        metodo: &str,
        params: Value,
        limite: Duration,
    ) -> Result<Value, ErrorSprint> {
        async {
            self.siguiente += 1;
            let id = self.siguiente;
            self.enviar(&json!({ "jsonrpc": "2.0", "id": id, "method": metodo, "params": params }))
                .await?;
            loop {
                let mut m = self.recibir().await?;
                if m.get("method").is_some() {
                    self.atender(&m).await?;
                } else if m["id"] == id {
                    if let Some(e) = m.get("error") {
                        let texto = e["message"].as_str().unwrap_or("error sin detalle");
                        return Err(ErrorSprint::Herramienta(recortar(texto)));
                    }
                    return Ok(m["result"].take());
                }
            }
        }
        .or(async {
            async_io::Timer::after(limite).await;
            Err(ErrorSprint::Tiempo)
        })
        .await
    }

    /// Peticiones del servidor al cliente: solo se admite `ping`.
    async fn atender(&mut self, m: &Value) -> Result<(), ErrorSprint> {
        let Some(id) = m.get("id") else {
            return Ok(());
        };
        let r = if m["method"] == "ping" {
            json!({ "jsonrpc": "2.0", "id": id, "result": {} })
        } else {
            json!({ "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": "Método no soportado" } })
        };
        self.enviar(&r).await
    }

    async fn enviar(&mut self, m: &Value) -> Result<(), ErrorSprint> {
        let mut linea = m.to_string();
        linea.push('\n');
        async {
            self.entrada.write_all(linea.as_bytes()).await?;
            self.entrada.flush().await
        }
        .await
        .map_err(|_| ErrorSprint::Cerrado)
    }

    async fn recibir(&mut self) -> Result<Value, ErrorSprint> {
        loop {
            let mut linea = Vec::new();
            match self.salida.read_until(b'\n', &mut linea).await {
                Ok(0) | Err(_) => return Err(ErrorSprint::Cerrado),
                Ok(_) => {}
            }
            // `npx` y algunos servidores escriben avisos por stdout.
            if let Ok(v @ Value::Object(_)) = serde_json::from_slice(&linea) {
                return Ok(v);
            }
        }
    }
}

fn recortar(s: &str) -> String {
    if s.is_empty() {
        return "el servidor devolvió un error sin detalle".into();
    }
    s.chars().take(400).collect()
}
