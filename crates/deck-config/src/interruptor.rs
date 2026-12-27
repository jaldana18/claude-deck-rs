//! Activar y desactivar de forma reversible.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::escaner::{Elemento, Hook, TipoElemento, home};
use crate::json::{escribir, leer_para_editar, respaldar};
use crate::{Ambito, ErrorConfig, SUFIJO_DESACTIVADO};

/// Agentes, comandos y skills: renombra `x.md` ↔ `x.md.deck-disabled`.
/// Devuelve la ruta nueva.
pub fn alternar_archivo(ruta: &Path, activar: bool) -> Result<PathBuf, ErrorConfig> {
    let texto = ruta.to_string_lossy();
    let nueva = match (activar, texto.strip_suffix(SUFIJO_DESACTIVADO)) {
        (true, Some(base)) => PathBuf::from(base),
        (false, None) if texto.ends_with(".md") => {
            PathBuf::from(format!("{texto}{SUFIJO_DESACTIVADO}"))
        }
        _ => return Ok(ruta.to_path_buf()),
    };
    if nueva.exists() {
        return Err(ErrorConfig(format!(
            "Ya existe {}; resuélvelo a mano antes de alternar.",
            nueva.display()
        )));
    }
    std::fs::rename(ruta, &nueva)?;
    Ok(nueva)
}

/// Alterna un elemento escaneado (agente, comando, skill o MCP de proyecto).
pub fn alternar(elemento: &Elemento, cwd: &Path, activar: bool) -> Result<(), ErrorConfig> {
    if elemento.solo_lectura {
        return Err(ErrorConfig(format!(
            "«{}» está en {} y no se modifica desde Claude Deck.",
            elemento.nombre,
            elemento.ruta.display()
        )));
    }
    match elemento.tipo {
        TipoElemento::Agente | TipoElemento::Comando | TipoElemento::Skill => {
            alternar_archivo(&elemento.ruta, activar).map(drop)
        }
        TipoElemento::Mcp => alternar_mcp(cwd, &elemento.nombre, activar),
    }
}

fn archivo_desactivados(ambito: Ambito, cwd: &Path, home: &Path) -> PathBuf {
    match ambito {
        Ambito::Usuario => home.join(".claude").join("deck-disabled.json"),
        Ambito::Proyecto => cwd.join(".claude").join("deck-disabled.json"),
    }
}

fn como_objeto(v: &mut Value) -> &mut Map<String, Value> {
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut().expect("recién convertido en objeto")
}

pub fn alternar_hook(hook: &Hook, cwd: &Path, activar: bool) -> Result<(), ErrorConfig> {
    alternar_hook_con(hook, cwd, &home(), activar)
}

/// Desactivar saca la entrada del settings y la guarda íntegra en
/// `deck-disabled.json`; activar hace el camino inverso. Siempre con copia.
pub fn alternar_hook_con(
    hook: &Hook,
    cwd: &Path,
    home: &Path,
    activar: bool,
) -> Result<(), ErrorConfig> {
    let ruta_registro = archivo_desactivados(hook.ambito, cwd, home);
    let mut registro = leer_para_editar(&ruta_registro)?;
    let mut settings = leer_para_editar(&hook.archivo)?;
    respaldar(&hook.archivo)?;

    let raiz = como_objeto(&mut settings);
    let hooks = como_objeto(raiz.entry("hooks").or_insert_with(|| json!({})));
    let mismo = |h: &Value| h.get("command").and_then(Value::as_str) == Some(hook.comando.as_str());
    let del_matcher =
        |e: &Value| e.get("matcher").and_then(Value::as_str).unwrap_or("") == hook.matcher;

    if activar {
        let entradas = hooks
            .entry(hook.evento.clone())
            .or_insert_with(|| json!([]));
        if !entradas.is_array() {
            *entradas = json!([]);
        }
        let entradas = entradas.as_array_mut().expect("es array");
        let i = match entradas.iter().position(del_matcher) {
            Some(i) => i,
            None => {
                entradas.push(if hook.matcher.is_empty() {
                    json!({ "hooks": [] })
                } else {
                    json!({ "matcher": hook.matcher, "hooks": [] })
                });
                entradas.len() - 1
            }
        };
        let lista = como_objeto(&mut entradas[i])
            .entry("hooks")
            .or_insert_with(|| json!([]));
        if let Some(lista) = lista.as_array_mut()
            && !lista.iter().any(mismo)
        {
            lista.push(json!({ "type": "command", "command": hook.comando }));
        }
    } else if let Some(entradas) = hooks.get_mut(&hook.evento).and_then(Value::as_array_mut) {
        for e in entradas.iter_mut().filter(|e| del_matcher(e)) {
            if let Some(lista) = e.get_mut("hooks").and_then(Value::as_array_mut) {
                lista.retain(|h| !mismo(h));
            }
        }
        entradas.retain(|e| {
            e.get("hooks")
                .and_then(Value::as_array)
                .is_some_and(|l| !l.is_empty())
        });
        if entradas.is_empty() {
            hooks.remove(&hook.evento);
        }
    }

    let lista = como_objeto(&mut registro)
        .entry("hooks")
        .or_insert_with(|| json!([]));
    if !lista.is_array() {
        *lista = json!([]);
    }
    let lista = lista.as_array_mut().expect("es array");
    let es_este = |h: &Value| {
        h.get("event").and_then(Value::as_str) == Some(hook.evento.as_str())
            && h.get("command").and_then(Value::as_str) == Some(hook.comando.as_str())
    };
    if activar {
        lista.retain(|h| !es_este(h));
    } else if !lista.iter().any(es_este) {
        lista.push(json!({
            "event": hook.evento,
            "matcher": hook.matcher,
            "command": hook.comando,
            "file": hook.archivo.to_string_lossy(),
        }));
    }

    escribir(&hook.archivo, &settings)?;
    escribir(&ruta_registro, &registro)
}

/// MCP de proyecto: mueve la definición entre `.mcp.json` y
/// `.claude/deck-disabled.json`.
pub fn alternar_mcp(cwd: &Path, nombre: &str, activar: bool) -> Result<(), ErrorConfig> {
    let ruta_mcp = cwd.join(".mcp.json");
    let ruta_registro = cwd.join(".claude").join("deck-disabled.json");
    let mut mcp = leer_para_editar(&ruta_mcp)?;
    let mut registro = leer_para_editar(&ruta_registro)?;

    let servidores = como_objeto(
        como_objeto(&mut mcp)
            .entry("mcpServers")
            .or_insert_with(|| json!({})),
    );
    let apartados = como_objeto(
        como_objeto(&mut registro)
            .entry("mcp")
            .or_insert_with(|| json!({})),
    );
    let (origen, destino) = if activar {
        (apartados, servidores)
    } else {
        (servidores, apartados)
    };
    let Some(def) = origen.remove(nombre) else {
        return Ok(());
    };
    destino.insert(nombre.to_owned(), def);

    respaldar(&ruta_mcp)?;
    escribir(&ruta_mcp, &mcp)?;
    escribir(&ruta_registro, &registro)
}
