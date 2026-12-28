//! Dónde tiene Claude Code el servidor MCP de Azure DevOps. El resultado puede
//! llevar credenciales: no se imprime ni implementa `Debug`.

use std::path::Path;

use serde_json::Value;

use crate::ErrorSprint;

#[derive(Clone, PartialEq)]
pub(crate) struct ConfigServidor {
    pub programa: String,
    pub args: Vec<String>,
    pub entorno: Vec<(String, String)>,
}

/// En orden: `.mcp.json` del proyecto, usuario, local de este proyecto y local
/// de cualquier otro (donde lo deja `claude mcp add` por defecto).
pub(crate) fn buscar(cwd: &Path, home: &Path) -> Result<ConfigServidor, ErrorSprint> {
    let global = leer(&home.join(".claude.json"));
    let proyectos = global["projects"].as_object();
    let este = proyectos
        .into_iter()
        .flatten()
        .find(|(ruta, _)| normal(ruta) == normal(&cwd.to_string_lossy()))
        .map_or(&Value::Null, |(_, v)| v);

    let del_proyecto = leer(&cwd.join(".mcp.json"));
    let mut sin_aprobar = false;
    if let Some((nombre, c)) = azure(&del_proyecto["mcpServers"]) {
        // `.mcp.json` viene con el repositorio: ejecutarlo sin que el usuario
        // lo haya aprobado en Claude Code sería correr código ajeno.
        let ajustes = [
            este.clone(),
            leer(&home.join(".claude").join("settings.json")),
            leer(&cwd.join(".claude").join("settings.local.json")),
        ];
        let en = |clave: &str| {
            ajustes.iter().any(|a| {
                a[clave]
                    .as_array()
                    .is_some_and(|l| l.iter().any(|x| x == nombre))
            })
        };
        let todos = ajustes
            .iter()
            .any(|a| a["enableAllProjectMcpServers"] == true);
        if !en("disabledMcpjsonServers") {
            if todos || en("enabledMcpjsonServers") {
                return Ok(c);
            }
            sin_aprobar = true;
        }
    }
    azure(&global["mcpServers"])
        .or_else(|| azure(&este["mcpServers"]))
        .or_else(|| proyectos?.values().find_map(|p| azure(&p["mcpServers"])))
        .map(|(_, c)| c)
        .ok_or(if sin_aprobar {
            ErrorSprint::SinAprobar
        } else {
            ErrorSprint::SinServidor
        })
}

fn leer(ruta: &Path) -> Value {
    std::fs::read(ruta)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

fn normal(ruta: &str) -> String {
    ruta.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn azure(servidores: &Value) -> Option<(&str, ConfigServidor)> {
    servidores.as_object()?.iter().find_map(|(nombre, c)| {
        let args: Vec<String> = c["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(expandir)
            .collect();
        let es = nombre.to_lowercase().contains("azure")
            || args.iter().any(|a| a.contains("azure-devops"));
        // Sin `command` es un servidor HTTP, que aquí no se habla.
        let programa = expandir(c["command"].as_str().filter(|_| es)?);
        let entorno = c["env"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), expandir(v.as_str()?))))
            .collect();
        Some((
            nombre.as_str(),
            ConfigServidor {
                programa,
                args,
                entorno,
            },
        ))
    })
}

/// `${VAR}` y `${VAR:-valor}`, como hace Claude Code con estos campos.
fn expandir(s: &str) -> String {
    let mut salida = String::new();
    let mut resto = s;
    while let Some(i) = resto.find("${") {
        let Some(fin) = resto[i..].find('}') else {
            break;
        };
        salida.push_str(&resto[..i]);
        let dentro = &resto[i + 2..i + fin];
        let (var, defecto) = match dentro.split_once(":-") {
            Some((v, d)) => (v, Some(d)),
            None => (dentro, None),
        };
        match (std::env::var(var), defecto) {
            (Ok(v), _) => salida.push_str(&v),
            (Err(_), Some(d)) => salida.push_str(d),
            (Err(_), None) => salida.push_str(&resto[i..=i + fin]),
        }
        resto = &resto[i + fin + 1..];
    }
    salida + resto
}

#[cfg(test)]
mod tests {
    use super::expandir;

    #[test]
    fn expande_variables() {
        assert_eq!(expandir("a ${DECK_NO_EXISTE:-b} c"), "a b c");
        assert_eq!(expandir("${DECK_NO_EXISTE}"), "${DECK_NO_EXISTE}");
        assert_eq!(expandir("${PATH}"), std::env::var("PATH").unwrap());
        assert_eq!(expandir("sin ${cerrar"), "sin ${cerrar");
    }
}
