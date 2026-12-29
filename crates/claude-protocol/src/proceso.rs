//! Lanzamiento del CLI `claude` instalado en el PC.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use async_channel::Receiver;
use async_process::{Child, Command};
use futures_lite::AsyncReadExt;

use crate::Error;
use crate::conexion::{Conexion, conectar};
use crate::control::ModoPermisos;
use crate::mensajes::Mensaje;

/// Qué configuración de Claude Code carga la sesión (`--setting-sources`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FuentesConfig {
    /// `~/.claude` + `.claude/` del proyecto + `settings.local.json`.
    #[default]
    Todas,
    /// Solo la del proyecto: el proyecto decidió no usar la global.
    SoloProyecto,
}

#[derive(Debug, Clone)]
pub struct OpcionesSesion {
    /// Ruta a `claude.exe`; `None` la busca con `localizar_claude`.
    pub ejecutable: Option<PathBuf>,
    pub cwd: PathBuf,
    pub modelo: Option<String>,
    pub modelo_respaldo: Option<String>,
    pub modo_permisos: ModoPermisos,
    /// Permite pasar a `bypassPermissions` en vivo; sin este flag el CLI
    /// ignora ese modo.
    pub permitir_bypass: bool,
    /// Id de sesión a retomar (`--resume`).
    pub reanudar: Option<String>,
    pub fuentes_config: FuentesConfig,
    pub esfuerzo: Option<String>,
    pub max_turnos: Option<u32>,
    pub dirs_adicionales: Vec<PathBuf>,
    /// Emite `stream_event` con los deltas mientras el modelo escribe.
    pub mensajes_parciales: bool,
    /// Sin esto los modelos recientes devuelven el pensamiento vacío.
    pub resumir_pensamiento: bool,
    pub args_extra: Vec<String>,
}

impl OpcionesSesion {
    pub fn nuevas(cwd: impl Into<PathBuf>) -> Self {
        OpcionesSesion {
            ejecutable: None,
            cwd: cwd.into(),
            modelo: None,
            modelo_respaldo: None,
            modo_permisos: ModoPermisos::Default,
            permitir_bypass: false,
            reanudar: None,
            fuentes_config: FuentesConfig::Todas,
            esfuerzo: None,
            max_turnos: None,
            dirs_adicionales: Vec::new(),
            mensajes_parciales: true,
            resumir_pensamiento: true,
            args_extra: Vec::new(),
        }
    }

    /// Argumentos del CLI, en el mismo formato que usa el Agent SDK.
    pub fn argumentos(&self) -> Vec<String> {
        let mut a: Vec<String> = [
            "--output-format",
            "stream-json",
            "--verbose",
            "--input-format",
            "stream-json",
            "--permission-prompt-tool",
            "stdio",
        ]
        .map(String::from)
        .to_vec();
        if self.mensajes_parciales {
            a.push("--include-partial-messages".into());
        }
        if let Some(m) = &self.modelo {
            a.extend(["--model".into(), m.clone()]);
        }
        if let Some(m) = &self.modelo_respaldo {
            a.extend(["--fallback-model".into(), m.clone()]);
        }
        a.extend([
            "--permission-mode".into(),
            self.modo_permisos.como_str().into(),
        ]);
        if self.permitir_bypass {
            a.push("--allow-dangerously-skip-permissions".into());
        }
        if let Some(id) = &self.reanudar {
            a.push(format!("--resume={id}"));
        }
        a.push(match self.fuentes_config {
            FuentesConfig::Todas => "--setting-sources=user,project,local".into(),
            FuentesConfig::SoloProyecto => "--setting-sources=project,local".into(),
        });
        if let Some(e) = &self.esfuerzo {
            a.extend(["--effort".into(), e.clone()]);
        }
        if let Some(n) = self.max_turnos {
            a.extend(["--max-turns".into(), n.to_string()]);
        }
        for d in &self.dirs_adicionales {
            a.extend(["--add-dir".into(), d.display().to_string()]);
        }
        if self.resumir_pensamiento {
            a.extend(["--thinking-display".into(), "summarized".into()]);
        }
        a.extend(self.args_extra.iter().cloned());
        a
    }
}

/// Busca el `claude.exe` instalado: npm global y después el instalador nativo.
pub fn localizar_claude() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    candidatos(appdata.as_deref(), home.as_deref())
        .into_iter()
        .find(|c| c.is_file())
}

fn candidatos(appdata: Option<&Path>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut c = Vec::new();
    if let Some(a) = appdata {
        c.push(a.join(r"npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe"));
    }
    if let Some(h) = home {
        c.push(h.join(r".local\bin\claude.exe"));
    }
    c
}

/// Proceso de `claude` en marcha. Al soltarlo se mata el proceso.
pub struct ProcesoClaude {
    pub conexion: Conexion,
    pub mensajes: Receiver<Mensaje>,
    hijo: Child,
    stderr: Arc<Mutex<String>>,
}

const MAX_STDERR: usize = 16 * 1024;

impl ProcesoClaude {
    /// Lanza el CLI. El futuro devuelto lee stdout y stderr y hay que lanzarlo
    /// en un executor.
    pub fn lanzar(
        opciones: &OpcionesSesion,
    ) -> Result<(ProcesoClaude, impl Future<Output = ()> + Send + 'static), Error> {
        let exe = match &opciones.ejecutable {
            Some(e) => e.clone(),
            None => localizar_claude().ok_or(Error::ClaudeNoEncontrado)?,
        };
        let mut cmd = Command::new(&exe);
        cmd.args(opciones.argumentos())
            .current_dir(&opciones.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Si la app se lanzó desde una terminal de Claude Deck, sus sesiones
            // no deben hacerse pasar por esa pestaña ante los hooks.
            .env_remove("CLAUDE_DECK_RS_PESTANA")
            .env_remove("CLAUDE_DECK_RS_PUERTO")
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            use async_process::windows::CommandExt;
            // Una app gráfica que lanza un ejecutable de consola abre una
            // ventana de consola por proceso si no se pide lo contrario.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut hijo = cmd.spawn()?;
        let stdin = hijo.stdin.take().ok_or(Error::Cerrada)?;
        let stdout = hijo.stdout.take().ok_or(Error::Cerrada)?;
        let mut err = hijo.stderr.take().ok_or(Error::Cerrada)?;

        let (conexion, mensajes, lector) = conectar(stdout, stdin);
        let stderr = Arc::new(Mutex::new(String::new()));
        let destino = stderr.clone();
        let lector_err = async move {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let mut s = destino
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                s.push_str(&String::from_utf8_lossy(&buf[..n]));
                if s.len() > MAX_STDERR {
                    let mut corte = s.len() - MAX_STDERR;
                    while !s.is_char_boundary(corte) {
                        corte += 1;
                    }
                    s.drain(..corte);
                }
            }
        };
        let tareas = async move {
            futures_lite::future::zip(lector, lector_err).await;
        };
        Ok((
            ProcesoClaude {
                conexion,
                mensajes,
                hijo,
                stderr,
            },
            tareas,
        ))
    }

    pub fn pid(&self) -> u32 {
        self.hijo.id()
    }

    /// Últimos KB de stderr, para diagnosticar una salida inesperada.
    pub fn stderr_reciente(&self) -> String {
        self.stderr
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Cierra stdin y espera a que el proceso salga.
    pub async fn cerrar(mut self) -> Result<std::process::ExitStatus, Error> {
        self.conexion.cerrar_entrada().await;
        Ok(self.hijo.status().await?)
    }

    /// Espera a que el proceso salga por su cuenta.
    pub async fn esperar(&mut self) -> Result<std::process::ExitStatus, Error> {
        Ok(self.hijo.status().await?)
    }

    pub fn matar(&mut self) -> Result<(), Error> {
        Ok(self.hijo.kill()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argumentos_por_defecto_como_el_sdk() {
        let a = OpcionesSesion::nuevas("C:/p").argumentos();
        assert_eq!(
            a[..7],
            [
                "--output-format",
                "stream-json",
                "--verbose",
                "--input-format",
                "stream-json",
                "--permission-prompt-tool",
                "stdio"
            ]
        );
        assert!(a.contains(&"--include-partial-messages".to_string()));
        assert!(a.contains(&"--setting-sources=user,project,local".to_string()));
        assert!(!a.iter().any(|x| x.starts_with("--resume")));
        assert!(!a.contains(&"--allow-dangerously-skip-permissions".to_string()));
    }

    #[test]
    fn argumentos_de_sesion_retomada_sin_config_global() {
        let mut o = OpcionesSesion::nuevas("C:/p");
        o.reanudar = Some("abc-123".into());
        o.fuentes_config = FuentesConfig::SoloProyecto;
        o.modelo = Some("opus".into());
        o.modo_permisos = ModoPermisos::AcceptEdits;
        o.dirs_adicionales = vec!["D:/otro".into()];
        let a = o.argumentos();
        assert!(a.contains(&"--resume=abc-123".to_string()));
        assert!(a.contains(&"--setting-sources=project,local".to_string()));
        assert!(a.windows(2).any(|w| w == ["--model", "opus"]));
        assert!(
            a.windows(2)
                .any(|w| w == ["--permission-mode", "acceptEdits"])
        );
        assert!(a.windows(2).any(|w| w == ["--add-dir", "D:/otro"]));
    }

    #[test]
    fn candidatos_en_orden_npm_y_luego_nativo() {
        let c = candidatos(Some(Path::new(r"C:\A")), Some(Path::new(r"C:\H")));
        assert!(c[0].ends_with(r"claude-code\bin\claude.exe"));
        assert!(c[1].ends_with(r".local\bin\claude.exe"));
    }
}
