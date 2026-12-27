//! Sprint de Azure DevOps reutilizando el servidor MCP que el usuario ya tiene
//! configurado en Claude Code. La app lanza su propio proceso del servidor y
//! solo llama a herramientas de lectura.

#[cfg(windows)]
mod arbol;
mod config;
mod mcp;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use async_lock::Mutex;
use serde::Serialize;
use serde_json::{Value, json};

use config::ConfigServidor;
use mcp::Conexion;

#[derive(Debug, thiserror::Error)]
pub enum ErrorSprint {
    #[error(
        "No se encontró el MCP de azure-devops en ~/.claude.json ni en el .mcp.json del proyecto."
    )]
    SinServidor,
    #[error(
        "El .mcp.json de este proyecto trae un MCP de Azure DevOps sin aprobar. Apruébalo en Claude Code con /mcp."
    )]
    SinAprobar,
    #[error("No se pudo arrancar el MCP de azure-devops: {0}")]
    Arranque(std::io::Error),
    #[error("El MCP de azure-devops se cerró.")]
    Cerrado,
    #[error("El MCP de azure-devops no respondió a tiempo.")]
    Tiempo,
    #[error("Azure DevOps: {0}")]
    Herramienta(String),
    #[error("Este equipo no tiene ninguna iteración.")]
    SinIteracion,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Iteracion {
    pub id: String,
    pub nombre: String,
    pub actual: bool,
    /// Fechas ISO 8601 tal como las da Azure.
    pub inicio: Option<String>,
    pub fin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tarea {
    pub id: u64,
    pub titulo: String,
    pub estado: String,
    pub tipo: String,
    pub asignada_a: Option<String>,
    pub puntos: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sprint {
    pub iteracion: Iteracion,
    pub tareas: Vec<Tarea>,
}

/// Una por app: todas las pestañas comparten el mismo servidor. Al soltarla
/// se cierra el proceso.
pub struct Azure {
    home: PathBuf,
    estado: Mutex<Estado>,
}

#[derive(Default)]
struct Estado {
    /// `~/.claude.json` puede pesar decenas de MB: no se relee en cada llamada.
    config: Option<(PathBuf, Instant, ConfigServidor)>,
    conexion: Option<(ConfigServidor, Conexion)>,
}

const VIGENCIA_CONFIG: Duration = Duration::from_secs(60);
/// `get_batch` falla con sprints grandes si se piden todas a la vez.
const LOTE: usize = 100;

impl Azure {
    /// `home`: carpeta del usuario, donde está `.claude.json`.
    pub fn nuevo(home: impl Into<PathBuf>) -> Azure {
        Azure {
            home: home.into(),
            estado: Mutex::default(),
        }
    }

    pub async fn proyectos(&self, cwd: &Path) -> Result<Vec<String>, ErrorSprint> {
        Ok(nombres(
            &self.llamar(cwd, "core_list_projects", json!({})).await?,
        ))
    }

    pub async fn equipos(&self, cwd: &Path, proyecto: &str) -> Result<Vec<String>, ErrorSprint> {
        let r = self
            .llamar(
                cwd,
                "core_list_project_teams",
                json!({ "project": proyecto }),
            )
            .await?;
        Ok(nombres(&r))
    }

    pub async fn iteraciones(
        &self,
        cwd: &Path,
        proyecto: &str,
        equipo: &str,
    ) -> Result<Vec<Iteracion>, ErrorSprint> {
        let r = self
            .llamar(
                cwd,
                "work",
                json!({ "action": "list_team_iterations", "project": proyecto, "team": equipo }),
            )
            .await?;
        Ok(filas(&r).iter().filter_map(iteracion).collect())
    }

    /// `iteracion`: id elegido por el usuario; `None` = la actual.
    pub async fn sprint(
        &self,
        cwd: &Path,
        proyecto: &str,
        equipo: &str,
        iteracion_id: Option<&str>,
    ) -> Result<Sprint, ErrorSprint> {
        let mut todas = self.iteraciones(cwd, proyecto, equipo).await?;
        let i = match iteracion_id {
            Some(id) => todas.iter().position(|i| i.id == id),
            None => todas
                .iter()
                .position(|i| i.actual)
                .or(todas.len().checked_sub(1)),
        }
        .ok_or(ErrorSprint::SinIteracion)?;
        let iteracion = todas.swap_remove(i);

        let lista = self
            .llamar(
                cwd,
                "wit_work_item",
                json!({ "action": "list_for_iteration", "project": proyecto, "team": equipo,
                    "iterationId": iteracion.id }),
            )
            .await?;
        let mut ids = BTreeSet::new();
        juntar_ids(&lista, &mut ids);
        let ids: Vec<u64> = ids.into_iter().collect();

        let mut tareas = Vec::with_capacity(ids.len());
        for lote in ids.chunks(LOTE) {
            let r = self
                .llamar(
                    cwd,
                    "wit_work_item",
                    json!({ "action": "get_batch", "project": proyecto, "ids": lote, "fields": [
                        "System.Id", "System.Title", "System.State", "System.WorkItemType",
                        "System.AssignedTo", "Microsoft.VSTS.Scheduling.StoryPoints"
                    ] }),
                )
                .await?;
            tareas.extend(filas(&r).iter().filter_map(tarea));
        }
        Ok(Sprint { iteracion, tareas })
    }

    /// Cierra el servidor; la siguiente llamada lo vuelve a lanzar.
    pub async fn cerrar(&self) {
        self.estado.lock().await.conexion = None;
    }

    async fn llamar(&self, cwd: &Path, nombre: &str, args: Value) -> Result<Value, ErrorSprint> {
        let mut estado = self.estado.lock().await;
        let config = match &estado.config {
            Some((c, t, config)) if c == cwd && t.elapsed() < VIGENCIA_CONFIG => config.clone(),
            _ => {
                let (c, home) = (cwd.to_owned(), self.home.clone());
                let config = blocking::unblock(move || config::buscar(&c, &home)).await?;
                estado.config = Some((cwd.to_owned(), Instant::now(), config.clone()));
                config
            }
        };
        let mut reintento = false;
        loop {
            // Se saca mientras dura la llamada: si el llamador la cancela a
            // medias, la conexión se descarta en vez de quedar desincronizada.
            let reutilizada = estado.conexion.take().filter(|(c, _)| *c == config);
            let habia = reutilizada.is_some();
            let mut conexion = match reutilizada {
                Some((_, c)) => c,
                None => Conexion::abrir(&config).await?,
            };
            match conexion.llamar(nombre, &args).await {
                // Todas son lecturas: repetir una vez es seguro.
                Err(ErrorSprint::Cerrado) if habia && !reintento => reintento = true,
                r @ Err(ErrorSprint::Cerrado | ErrorSprint::Tiempo) => {
                    return r.map(|_| Value::Null);
                }
                r => {
                    estado.conexion = Some((config, conexion));
                    return r.map(|t| extraer_json(&t));
                }
            }
        }
    }
}

/// El servidor rodea a veces el JSON de un preámbulo o de marcas de contenido
/// no confiable, que también llevan corchetes: gana el bloque más largo.
fn extraer_json(texto: &str) -> Value {
    let mut mejor = (0, Value::Null);
    let mut i = 0;
    while let Some(p) = texto[i..].find(['{', '[']) {
        let inicio = i + p;
        let mut lector = serde_json::Deserializer::from_str(&texto[inicio..]).into_iter::<Value>();
        i = match lector.next() {
            Some(Ok(v)) => {
                let largo = lector.byte_offset();
                if largo > mejor.0 {
                    mejor = (largo, v);
                }
                inicio + largo
            }
            _ => inicio + 1,
        };
    }
    mejor.1
}

/// Las respuestas llegan como lista, como `{value: []}` o con otra clave.
fn filas(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(l) => l.clone(),
        Value::Object(o) => o
            .get("value")
            .and_then(Value::as_array)
            .or_else(|| {
                o.values()
                    .filter_map(Value::as_array)
                    .find(|l| l.first().is_some_and(Value::is_object))
            })
            .cloned()
            .unwrap_or_else(|| {
                if o.contains_key("id") || o.contains_key("name") {
                    vec![v.clone()]
                } else {
                    Vec::new()
                }
            }),
        _ => Vec::new(),
    }
}

fn nombres(v: &Value) -> Vec<String> {
    let mut n: Vec<String> = filas(v)
        .iter()
        .filter_map(|f| f["name"].as_str())
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect();
    n.sort_by_key(|n| n.to_lowercase());
    n
}

fn iteracion(f: &Value) -> Option<Iteracion> {
    let fecha = |k: &str| f["attributes"][k].as_str().map(str::to_owned);
    // El servidor puede dar `timeFrame` como texto o como el número del enum.
    let marco = &f["attributes"]["timeFrame"];
    Some(Iteracion {
        id: f["id"].as_str()?.to_owned(),
        nombre: f["name"].as_str()?.to_owned(),
        actual: marco == "current" || marco == 1,
        inicio: fecha("startDate"),
        fin: fecha("finishDate"),
    })
}

/// La lista del sprint mezcla relaciones y otros objetos con `id`.
fn juntar_ids(v: &Value, ids: &mut BTreeSet<u64>) {
    match v {
        Value::Array(l) => l.iter().for_each(|x| juntar_ids(x, ids)),
        Value::Object(o) => {
            let url = o.get("url").and_then(Value::as_str);
            if let Some(id) = o.get("id").and_then(Value::as_u64)
                && url.is_none_or(|u| u.contains("workItems"))
            {
                ids.insert(id);
            }
            o.values().for_each(|x| juntar_ids(x, ids));
        }
        _ => {}
    }
}

fn tarea(fila: &Value) -> Option<Tarea> {
    let campos = fila.get("fields").unwrap_or(fila);
    let texto = |k: &str| campos[k].as_str().unwrap_or_default().to_owned();
    let asignada = &campos["System.AssignedTo"];
    let t = Tarea {
        id: fila["id"].as_u64().or(campos["System.Id"].as_u64())?,
        titulo: texto("System.Title"),
        estado: texto("System.State"),
        tipo: texto("System.WorkItemType"),
        asignada_a: asignada
            .as_str()
            .or(asignada["displayName"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        puntos: campos["Microsoft.VSTS.Scheduling.StoryPoints"].as_f64(),
    };
    (!t.titulo.is_empty()).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_entre_texto_y_marcas() {
        let t =
            "Project: [Uno], Team: {x}\n<<UNTRUSTED [1]>>\n[{\"id\":7,\"n\":\"a ] }\"}]\n<<END>>";
        assert_eq!(extraer_json(t), json!([{"id": 7, "n": "a ] }"}]));
        assert_eq!(extraer_json("nada"), Value::Null);
    }
}
