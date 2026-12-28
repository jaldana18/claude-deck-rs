//! Escaneo de la configuración de un proyecto.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::json::leer_o_nada;
use crate::{Ambito, MARCAS_HOOK_DECK, SUFIJO_DESACTIVADO};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum TipoElemento {
    Agente,
    Comando,
    Skill,
    Mcp,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Elemento {
    pub tipo: TipoElemento,
    pub nombre: String,
    pub descripcion: String,
    pub ambito: Ambito,
    pub activo: bool,
    /// Archivo que se renombra al alternar (agentes, comandos, skills) o el
    /// archivo de definición (MCP).
    pub ruta: PathBuf,
    /// Se muestra pero no se toca desde la app (MCP de `~/.claude.json`).
    pub solo_lectura: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hook {
    pub evento: String,
    pub matcher: String,
    pub comando: String,
    pub ambito: Ambito,
    pub activo: bool,
    /// Settings donde vive (o vivía, si está desactivado).
    pub archivo: PathBuf,
    /// Instalado por Claude Deck, no por el usuario.
    pub gestionado: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClaudeMd {
    pub ambito: Ambito,
    pub ruta: PathBuf,
    pub existe: bool,
    pub bytes: u64,
    pub vista_previa: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConfigProyecto {
    pub cwd: PathBuf,
    pub agentes: Vec<Elemento>,
    pub comandos: Vec<Elemento>,
    pub skills: Vec<Elemento>,
    pub hooks: Vec<Hook>,
    pub mcp: Vec<Elemento>,
    pub claude_md: Vec<ClaudeMd>,
}

pub(crate) fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default()
}

pub fn escanear(cwd: &Path) -> ConfigProyecto {
    escanear_con(cwd, &home())
}

/// Como `escanear`, con la carpeta de usuario explícita (para tests).
pub fn escanear_con(cwd: &Path, home: &Path) -> ConfigProyecto {
    let usuario = home.join(".claude");
    let proyecto = cwd.join(".claude");

    let mut hooks = Vec::new();
    hooks.extend(hooks_de(&usuario.join("settings.json"), Ambito::Usuario));
    hooks.extend(hooks_de(&proyecto.join("settings.json"), Ambito::Proyecto));
    hooks.extend(hooks_de(
        &proyecto.join("settings.local.json"),
        Ambito::Proyecto,
    ));
    for (ambito, archivo) in [
        (Ambito::Usuario, usuario.join("deck-disabled.json")),
        (Ambito::Proyecto, proyecto.join("deck-disabled.json")),
    ] {
        let registro = leer_o_nada(&archivo).unwrap_or(Value::Null);
        for h in registro
            .get("hooks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let s = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
            let comando = s("command");
            hooks.push(Hook {
                evento: s("event"),
                matcher: s("matcher"),
                gestionado: es_de_deck(&comando),
                comando,
                ambito,
                activo: false,
                archivo: PathBuf::from(s("file")),
            });
        }
    }

    ConfigProyecto {
        cwd: cwd.to_path_buf(),
        agentes: [
            md_de(
                &usuario.join("agents"),
                Ambito::Usuario,
                TipoElemento::Agente,
                0,
            ),
            md_de(
                &proyecto.join("agents"),
                Ambito::Proyecto,
                TipoElemento::Agente,
                0,
            ),
        ]
        .concat(),
        comandos: [
            md_de(
                &usuario.join("commands"),
                Ambito::Usuario,
                TipoElemento::Comando,
                0,
            ),
            md_de(
                &proyecto.join("commands"),
                Ambito::Proyecto,
                TipoElemento::Comando,
                0,
            ),
        ]
        .concat(),
        skills: [
            skills_de(&usuario.join("skills"), Ambito::Usuario),
            skills_de(&proyecto.join("skills"), Ambito::Proyecto),
        ]
        .concat(),
        hooks,
        mcp: mcp_de(cwd, home),
        claude_md: vec![
            claude_md(&usuario.join("CLAUDE.md"), Ambito::Usuario),
            claude_md(&cwd.join("CLAUDE.md"), Ambito::Proyecto),
        ],
    }
}

fn es_de_deck(comando: &str) -> bool {
    MARCAS_HOOK_DECK.iter().any(|m| comando.contains(m))
}

/// Campos `clave: valor` del frontmatter YAML (solo el nivel superior).
pub fn frontmatter(md: &str) -> Vec<(String, String)> {
    let md = md.trim_start_matches('\u{feff}');
    let Some(resto) = md.strip_prefix("---") else {
        return Vec::new();
    };
    let Some(fin) = resto.find("\n---") else {
        return Vec::new();
    };
    resto[..fin]
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            let k = k.trim();
            (!k.is_empty()
                && !k.starts_with(' ')
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .then(|| (k.to_lowercase(), v.trim().to_owned()))
        })
        .collect()
}

fn campo(fm: &[(String, String)], clave: &str) -> Option<String> {
    fm.iter().find(|(k, _)| k == clave).map(|(_, v)| v.clone())
}

/// Agentes y comandos: `.md` en la carpeta y subcarpetas (Claude Code admite
/// organizarlos en subcarpetas).
fn md_de(dir: &Path, ambito: Ambito, tipo: TipoElemento, profundidad: u8) -> Vec<Elemento> {
    let mut v = Vec::new();
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return v;
    };
    if profundidad > 3 {
        return v;
    }
    let mut entradas: Vec<_> = entradas.filter_map(Result::ok).collect();
    entradas.sort_by_key(|e| e.file_name());
    for e in entradas {
        let ruta = e.path();
        if ruta.is_dir() {
            v.extend(md_de(&ruta, ambito, tipo, profundidad + 1));
            continue;
        }
        let nombre_archivo = e.file_name().to_string_lossy().into_owned();
        let sufijo_off = format!(".md{SUFIJO_DESACTIVADO}");
        let (base, activo) = if let Some(b) = nombre_archivo.strip_suffix(&sufijo_off) {
            (b.to_owned(), false)
        } else if let Some(b) = nombre_archivo.strip_suffix(".md") {
            (b.to_owned(), true)
        } else {
            continue;
        };
        let fm = std::fs::read_to_string(&ruta)
            .map(|t| frontmatter(&t))
            .unwrap_or_default();
        let nombre = campo(&fm, "name").unwrap_or(base);
        v.push(Elemento {
            tipo,
            nombre: if tipo == TipoElemento::Comando {
                format!("/{nombre}")
            } else {
                nombre
            },
            descripcion: campo(&fm, "description").unwrap_or_default(),
            ambito,
            activo,
            ruta,
            solo_lectura: false,
        });
    }
    v
}

fn skills_de(dir: &Path, ambito: Ambito) -> Vec<Elemento> {
    let mut v = Vec::new();
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return v;
    };
    let mut entradas: Vec<_> = entradas
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .collect();
    entradas.sort_by_key(|e| e.file_name());
    for e in entradas {
        let activa = e.path().join("SKILL.md");
        let inactiva = e.path().join(format!("SKILL.md{SUFIJO_DESACTIVADO}"));
        let (ruta, activo) = if activa.is_file() {
            (activa, true)
        } else if inactiva.is_file() {
            (inactiva, false)
        } else {
            continue;
        };
        let fm = std::fs::read_to_string(&ruta)
            .map(|t| frontmatter(&t))
            .unwrap_or_default();
        v.push(Elemento {
            tipo: TipoElemento::Skill,
            nombre: e.file_name().to_string_lossy().into_owned(),
            descripcion: campo(&fm, "description").unwrap_or_default(),
            ambito,
            activo,
            ruta,
            solo_lectura: false,
        });
    }
    v
}

fn hooks_de(archivo: &Path, ambito: Ambito) -> Vec<Hook> {
    let mut v = Vec::new();
    let Some(json) = leer_o_nada(archivo) else {
        return v;
    };
    let Some(eventos) = json.get("hooks").and_then(Value::as_object) else {
        return v;
    };
    for (evento, entradas) in eventos {
        for entrada in entradas.as_array().into_iter().flatten() {
            let matcher = entrada.get("matcher").and_then(Value::as_str).unwrap_or("");
            for h in entrada
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(comando) = h.get("command").and_then(Value::as_str) else {
                    continue;
                };
                v.push(Hook {
                    evento: evento.clone(),
                    matcher: matcher.to_owned(),
                    comando: comando.to_owned(),
                    ambito,
                    activo: true,
                    archivo: archivo.to_path_buf(),
                    gestionado: es_de_deck(comando),
                });
            }
        }
    }
    v
}

pub(crate) fn describir_mcp(def: &Value) -> String {
    if let Some(url) = def.get("url").and_then(Value::as_str) {
        let tipo = def.get("type").and_then(Value::as_str).unwrap_or("http");
        return format!("{tipo} → {url}");
    }
    if let Some(cmd) = def.get("command").and_then(Value::as_str) {
        let args = def
            .get("args")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let texto: Vec<&str> = std::iter::once(cmd).chain(args).collect();
        return texto.join(" ").chars().take(120).collect();
    }
    String::new()
}

fn mcp_de(cwd: &Path, home: &Path) -> Vec<Elemento> {
    let mut v = Vec::new();
    let archivo = cwd.join(".mcp.json");
    let mut empujar = |defs: Option<&serde_json::Map<String, Value>>,
                       ambito,
                       activo,
                       ruta: &Path,
                       solo_lectura| {
        for (nombre, def) in defs.into_iter().flatten() {
            v.push(Elemento {
                tipo: TipoElemento::Mcp,
                nombre: nombre.clone(),
                descripcion: describir_mcp(def),
                ambito,
                activo,
                ruta: ruta.to_path_buf(),
                solo_lectura,
            });
        }
    };
    let proyecto = leer_o_nada(&archivo);
    empujar(
        proyecto
            .as_ref()
            .and_then(|j| j.get("mcpServers"))
            .and_then(Value::as_object),
        Ambito::Proyecto,
        true,
        &archivo,
        false,
    );
    let desactivados = leer_o_nada(&cwd.join(".claude").join("deck-disabled.json"));
    empujar(
        desactivados
            .as_ref()
            .and_then(|j| j.get("mcp"))
            .and_then(Value::as_object),
        Ambito::Proyecto,
        false,
        &archivo,
        false,
    );
    // Los MCP de usuario viven en ~/.claude.json, el archivo de estado de
    // Claude Code: se muestran, pero tocarlo arriesga pisar su estado.
    let estado = home.join(".claude.json");
    let usuario = leer_o_nada(&estado);
    empujar(
        usuario
            .as_ref()
            .and_then(|j| j.get("mcpServers"))
            .and_then(Value::as_object),
        Ambito::Usuario,
        true,
        &estado,
        true,
    );
    v
}

fn claude_md(ruta: &Path, ambito: Ambito) -> ClaudeMd {
    let texto = std::fs::read_to_string(ruta).ok();
    ClaudeMd {
        ambito,
        ruta: ruta.to_path_buf(),
        existe: texto.is_some(),
        bytes: texto.as_ref().map_or(0, |t| t.len() as u64),
        vista_previa: texto
            .map(|t| t.chars().take(400).collect())
            .unwrap_or_default(),
    }
}
