//! Hooks en `.claude/settings.local.json` del proyecto. Solo se tocan los que
//! llevan nuestra marca.

use std::path::{Path, PathBuf};

use deck_config::ErrorConfig;
use deck_config::json::{escribir, leer_para_editar, respaldar};
use serde_json::{Map, Value, json};

use crate::{MARCA, VAR_PESTANA, VAR_PUERTO};

const EVENTOS: [&str; 5] = [
    "SessionStart",
    "UserPromptSubmit",
    "Notification",
    "Stop",
    "SessionEnd",
];

/// Reenvía al servidor el JSON que Claude Code entrega por stdin. Nunca falla,
/// para no molestar con la app cerrada. No usa variables de PowerShell: Claude
/// Code puede lanzar el hook desde bash, que las expandiría vacías.
pub fn comando_hook() -> String {
    let ps = format!(
        "try{{if(-not [Environment]::GetEnvironmentVariable('{VAR_PUERTO}')){{exit 0}};\
         [Console]::InputEncoding=[Text.Encoding]::UTF8;\
         Invoke-RestMethod -Uri ('http://127.0.0.1:'+\
         [Environment]::GetEnvironmentVariable('{VAR_PUERTO}')+'/evento?pestana='+\
         [Environment]::GetEnvironmentVariable('{VAR_PESTANA}')) -Method Post \
         -Headers @{{'X-Claude-Deck'='rs'}} -ContentType 'application/json; charset=utf-8' \
         -Body ([Text.Encoding]::UTF8.GetBytes([Console]::In.ReadToEnd())) -TimeoutSec 3|Out-Null}}\
         catch{{}};exit 0"
    );
    format!("powershell -NoProfile -ExecutionPolicy Bypass -Command \"{ps}\" #{MARCA}")
}

fn archivo(cwd: &Path) -> PathBuf {
    cwd.join(".claude").join("settings.local.json")
}

fn es_nuestro(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.trim_end().ends_with(&format!("#{MARCA}")))
}

pub fn instalar(cwd: &Path) -> Result<(), ErrorConfig> {
    aplicar(cwd, true)
}

pub fn quitar(cwd: &Path) -> Result<(), ErrorConfig> {
    aplicar(cwd, false)
}

/// Están todos y con el comando de esta versión.
pub fn instalados(cwd: &Path) -> bool {
    let Ok(v) = leer_para_editar(&archivo(cwd)) else {
        return false;
    };
    let comando = comando_hook();
    EVENTOS.iter().all(|e| {
        v["hooks"][e]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g["hooks"].as_array())
            .flatten()
            .any(|h| h["command"] == comando.as_str())
    })
}

fn aplicar(cwd: &Path, poner: bool) -> Result<(), ErrorConfig> {
    let ruta = archivo(cwd);
    let antes = leer_para_editar(&ruta)?;
    let mut ajustes = antes.clone();
    let forma = || ErrorConfig(format!("{} no tiene la forma esperada", ruta.display()));
    let raiz = ajustes.as_object_mut().ok_or_else(forma)?;
    let hooks = raiz
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(forma)?;

    for lista in hooks.values_mut().filter_map(Value::as_array_mut) {
        lista.retain_mut(|grupo| {
            let Some(h) = grupo.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let habia = h.len();
            h.retain(|x| !es_nuestro(x));
            // Un grupo que ya estaba vacío es cosa del usuario.
            h.len() == habia || !h.is_empty()
        });
    }
    if poner {
        for e in EVENTOS {
            hooks
                .entry(e)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or_else(forma)?
                .push(json!({ "hooks": [{ "type": "command", "command": comando_hook() }] }));
        }
    }
    hooks.retain(|e, v| !(EVENTOS.contains(&e.as_str()) && v == &json!([])));
    if hooks.is_empty() {
        raiz.remove("hooks");
    }
    if ajustes == antes {
        return Ok(());
    }
    respaldar(&ruta)?;
    escribir(&ruta, &ajustes)
}
