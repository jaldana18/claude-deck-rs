//! Persistencia de Claude Deck en `%APPDATA%\ClaudeDeckRS\deck-state.json`.
//!
//! El directorio es distinto del de la app Electron para que las dos convivan.

pub mod v1;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const VERSION_ESTADO: u32 = 1;
const ARCHIVO: &str = "deck-state.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ModoPestana {
    /// Vista de agentes sobre el protocolo stream-json.
    #[default]
    Agentes,
    /// La TUI de `claude` en un ConPTY.
    Terminal,
    /// Solo PowerShell, sin Claude: las pestañas de otros CLI de v1.
    Consola,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PestanaGuardada {
    pub id: String,
    pub titulo: String,
    /// El título lo puso el usuario: uno automático no debe sustituirlo.
    pub titulo_manual: bool,
    pub cwd: PathBuf,
    pub modo: ModoPestana,
    /// Sesión de Claude Code a retomar con `--resume`.
    pub claude_session_id: Option<String>,
    pub modelo: Option<String>,
    /// Modelo al que pasa el CLI si el principal está saturado (`--fallback-model`).
    /// Solo se aplica al lanzar: cambiarlo exige reabrir la sesión.
    pub modelo_respaldo: Option<String>,
    /// `default`, `acceptEdits`, `plan`…; texto para no atar el formato a una
    /// versión del protocolo.
    pub modo_permisos: Option<String>,
    /// El usuario ya aceptó una vez trabajar sin permisos en esta pestaña.
    pub auto_total_confirmado: bool,
    pub creada_ms: u64,
}

impl Default for PestanaGuardada {
    fn default() -> Self {
        PestanaGuardada {
            id: String::new(),
            titulo: String::new(),
            titulo_manual: false,
            cwd: PathBuf::new(),
            modo: ModoPestana::Agentes,
            claude_session_id: None,
            modelo: None,
            modelo_respaldo: None,
            modo_permisos: None,
            auto_total_confirmado: false,
            creada_ms: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrefsProyecto {
    /// Cargar también `~/.claude` (agentes, skills, hooks, MCP del usuario).
    pub usa_config_global: bool,
    pub modelo: Option<String>,
    pub modelo_respaldo: Option<String>,
    /// Fracción de contexto que dispara `/compact`; `None` = desactivado.
    pub autocompactar: Option<f64>,
    /// Proyecto y equipo de Azure DevOps del panel del sprint.
    pub azure_proyecto: Option<String>,
    pub azure_equipo: Option<String>,
}

impl Default for PrefsProyecto {
    fn default() -> Self {
        PrefsProyecto {
            usa_config_global: true,
            modelo: None,
            modelo_respaldo: None,
            autocompactar: None,
            azure_proyecto: None,
            azure_equipo: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub nombre: String,
    pub cwd: PathBuf,
    /// Ids de las pestañas del workspace, en orden.
    pub pestanas: Vec<String>,
    /// Disposición de paneles: la define la UI y aquí solo se guarda.
    pub disposicion: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstadoDeck {
    pub version: u32,
    pub pestanas: Vec<PestanaGuardada>,
    pub workspaces: Vec<Workspace>,
    pub workspace_activo: Option<String>,
    /// Por ruta de proyecto normalizada (ver `clave_proyecto`).
    pub proyectos: BTreeMap<String, PrefsProyecto>,
    /// Ajustes globales de la UI (tema, atajos…), opacos para el backend.
    pub ajustes: Value,
}

impl Default for EstadoDeck {
    fn default() -> Self {
        EstadoDeck {
            version: VERSION_ESTADO,
            pestanas: Vec::new(),
            workspaces: Vec::new(),
            workspace_activo: None,
            proyectos: BTreeMap::new(),
            ajustes: Value::Null,
        }
    }
}

impl EstadoDeck {
    pub fn prefs(&self, cwd: &Path) -> PrefsProyecto {
        self.proyectos
            .get(&clave_proyecto(cwd))
            .cloned()
            .unwrap_or_default()
    }

    pub fn prefs_mut(&mut self, cwd: &Path) -> &mut PrefsProyecto {
        self.proyectos.entry(clave_proyecto(cwd)).or_default()
    }

    pub fn pestana_mut(&mut self, id: &str) -> Option<&mut PestanaGuardada> {
        self.pestanas.iter_mut().find(|p| p.id == id)
    }
}

/// Windows no distingue mayúsculas ni separadores en rutas: `C:\Proy\` y
/// `c:/proy` son el mismo proyecto.
pub fn clave_proyecto(cwd: &Path) -> String {
    cwd.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Resultado de cargar: el estado y, si el archivo estaba dañado, dónde quedó
/// la copia apartada.
#[derive(Debug)]
pub struct Carga {
    pub estado: EstadoDeck,
    pub apartado: Option<PathBuf>,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// `%APPDATA%\ClaudeDeckRS`.
    pub fn por_defecto() -> io::Result<Store> {
        let appdata = std::env::var_os("APPDATA")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA no está definido"))?;
        Store::en(PathBuf::from(appdata).join("ClaudeDeckRS"))
    }

    pub fn en(dir: impl Into<PathBuf>) -> io::Result<Store> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        Ok(Store { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn ruta(&self) -> PathBuf {
        self.dir.join(ARCHIVO)
    }

    /// Falso solo en el primer arranque.
    pub fn existe(&self) -> bool {
        self.ruta().exists()
    }

    /// Un archivo ilegible no impide arrancar: se aparta con otro nombre (para
    /// poder recuperarlo a mano) y se empieza con el estado vacío.
    pub fn cargar(&self) -> io::Result<Carga> {
        let ruta = self.ruta();
        let texto = match std::fs::read_to_string(&ruta) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Carga {
                    estado: EstadoDeck::default(),
                    apartado: None,
                });
            }
            Err(e) => return Err(e),
        };
        match serde_json::from_str::<EstadoDeck>(&texto) {
            Ok(estado) => Ok(Carga {
                estado,
                apartado: None,
            }),
            Err(_) => {
                let apartado = self.dir.join(format!("{ARCHIVO}.danado-{}", ahora_ms()));
                std::fs::rename(&ruta, &apartado)?;
                Ok(Carga {
                    estado: EstadoDeck::default(),
                    apartado: Some(apartado),
                })
            }
        }
    }

    /// Escritura atómica: un corte de luz a mitad deja el archivo anterior
    /// intacto, nunca uno a medias.
    pub fn guardar(&self, estado: &EstadoDeck) -> io::Result<()> {
        let tmp = self.dir.join(format!("{ARCHIVO}.tmp"));
        let datos = serde_json::to_vec_pretty(estado).map_err(io::Error::other)?;
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&datos)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, self.ruta())
    }
}

pub fn ahora_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Volcados del historial de las pestañas de terminal, un archivo por panel.
impl Store {
    fn ruta_historial(&self, panel: &str) -> io::Result<PathBuf> {
        // El id se usa como nombre de archivo.
        let valido = !panel.is_empty()
            && panel
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if !valido {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("id de panel no válido: {panel}"),
            ));
        }
        Ok(self.dir.join("historial").join(format!("{panel}.ansi")))
    }

    pub fn guardar_historial(&self, panel: &str, volcado: &str) -> io::Result<()> {
        let ruta = self.ruta_historial(panel)?;
        std::fs::create_dir_all(self.dir.join("historial"))?;
        let tmp = ruta.with_extension("tmp");
        std::fs::write(&tmp, volcado)?;
        std::fs::rename(&tmp, &ruta)
    }

    /// `None` si no hay volcado o no se puede leer: la terminal arranca vacía.
    pub fn cargar_historial(&self, panel: &str) -> Option<String> {
        std::fs::read_to_string(self.ruta_historial(panel).ok()?).ok()
    }

    /// Borra los volcados de los paneles que ya no existen.
    pub fn podar_historiales(&self, vigentes: &[&str]) -> io::Result<()> {
        let Ok(archivos) = std::fs::read_dir(self.dir.join("historial")) else {
            return Ok(());
        };
        for a in archivos.flatten() {
            let ruta = a.path();
            let vigente = ruta
                .file_stem()
                .and_then(|n| n.to_str())
                .is_some_and(|n| vigentes.contains(&n));
            if !vigente {
                std::fs::remove_file(ruta)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporal(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deck-store-{nombre}-{}", ahora_ms()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn guarda_y_carga() {
        let store = Store::en(temporal("ida-vuelta")).unwrap();
        let mut e = EstadoDeck::default();
        e.pestanas.push(PestanaGuardada {
            id: "t1".into(),
            cwd: r"C:\Proy".into(),
            claude_session_id: Some("abc".into()),
            ..Default::default()
        });
        e.prefs_mut(Path::new("c:/proy/")).usa_config_global = false;
        store.guardar(&e).unwrap();

        let c = store.cargar().unwrap();
        assert!(c.apartado.is_none());
        assert_eq!(c.estado, e);
        assert!(!c.estado.prefs(Path::new(r"C:\Proy")).usa_config_global);
        assert!(!store.dir().join("deck-state.json.tmp").exists());
    }

    #[test]
    fn sin_archivo_arranca_vacio() {
        let c = Store::en(temporal("vacio")).unwrap().cargar().unwrap();
        assert_eq!(c.estado, EstadoDeck::default());
    }

    #[test]
    fn un_archivo_danado_se_aparta() {
        let store = Store::en(temporal("danado")).unwrap();
        std::fs::write(store.dir().join("deck-state.json"), "{ no es json").unwrap();
        let c = store.cargar().unwrap();
        assert_eq!(c.estado, EstadoDeck::default());
        let apartado = c.apartado.unwrap();
        assert_eq!(std::fs::read_to_string(apartado).unwrap(), "{ no es json");
    }

    #[test]
    fn campos_nuevos_o_ausentes_no_rompen_la_carga() {
        let store = Store::en(temporal("compat")).unwrap();
        std::fs::write(
            store.dir().join("deck-state.json"),
            r#"{"version":1,"pestanas":[{"id":"t1","campo_futuro":true}],"otro_futuro":1}"#,
        )
        .unwrap();
        let c = store.cargar().unwrap();
        assert!(c.apartado.is_none());
        assert_eq!(c.estado.pestanas[0].id, "t1");
        assert_eq!(c.estado.pestanas[0].modo, ModoPestana::Agentes);
    }

    #[test]
    fn historiales_de_terminal() {
        let store = Store::en(temporal("historial")).unwrap();
        assert_eq!(store.cargar_historial("t1"), None);
        store.guardar_historial("t1", "\x1b[0;1mñ").unwrap();
        store.guardar_historial("t2", "b").unwrap();
        store.podar_historiales(&["t1"]).unwrap();
        assert_eq!(store.cargar_historial("t1").as_deref(), Some("\x1b[0;1mñ"));
        assert_eq!(store.cargar_historial("t2"), None);
        assert!(store.guardar_historial("../fuera", "x").is_err());
    }
}
