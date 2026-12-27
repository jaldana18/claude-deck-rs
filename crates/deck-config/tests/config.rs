use std::path::{Path, PathBuf};

use deck_config::*;
use serde_json::{Value, json};

struct Entorno {
    home: PathBuf,
    proyecto: PathBuf,
}

fn entorno(nombre: &str) -> Entorno {
    let base = std::env::temp_dir().join(format!("deck-config-{nombre}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let e = Entorno {
        home: base.join("home"),
        proyecto: base.join("proyecto"),
    };
    std::fs::create_dir_all(e.home.join(".claude")).unwrap();
    std::fs::create_dir_all(e.proyecto.join(".claude")).unwrap();
    e
}

fn escribir(ruta: &Path, texto: &str) {
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, texto).unwrap();
}

fn leer(ruta: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(ruta).unwrap()).unwrap()
}

#[test]
fn escanea_y_fusiona_usuario_y_proyecto() {
    let e = entorno("escaneo");
    escribir(
        &e.home.join(".claude/agents/revisor.md"),
        "---\nname: revisor\ndescription: Revisa código\n---\ncuerpo",
    );
    escribir(
        &e.proyecto
            .join(".claude/agents/sub/apagado.md.deck-disabled"),
        "---\nname: apagado\n---",
    );
    escribir(
        &e.proyecto.join(".claude/commands/desplegar.md"),
        "sin frontmatter",
    );
    escribir(
        &e.proyecto.join(".claude/skills/odd/SKILL.md"),
        "---\nname: odd\ndescription: Flujo ODD\n---",
    );
    escribir(
        &e.proyecto.join(".claude/settings.local.json"),
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"node x.js claude-deck-notify"}]}]}}"#,
    );
    escribir(
        &e.proyecto.join(".mcp.json"),
        r#"{"mcpServers":{"azure":{"command":"npx","args":["-y","az"]}}}"#,
    );
    escribir(
        &e.home.join(".claude.json"),
        r#"{"mcpServers":{"global":{"type":"http","url":"https://x"}}}"#,
    );
    escribir(&e.proyecto.join("CLAUDE.md"), "# Proyecto");

    let c = escanear_con(&e.proyecto, &e.home);
    assert_eq!(c.agentes.len(), 2);
    let revisor = c.agentes.iter().find(|a| a.nombre == "revisor").unwrap();
    assert_eq!((revisor.ambito, revisor.activo), (Ambito::Usuario, true));
    assert_eq!(revisor.descripcion, "Revisa código");
    let apagado = c.agentes.iter().find(|a| a.nombre == "apagado").unwrap();
    assert!(!apagado.activo);
    assert_eq!(c.comandos[0].nombre, "/desplegar");
    assert_eq!(c.skills[0].descripcion, "Flujo ODD");
    assert!(c.hooks[0].gestionado);
    let azure = c.mcp.iter().find(|m| m.nombre == "azure").unwrap();
    assert_eq!(azure.descripcion, "npx -y az");
    assert!(
        c.mcp
            .iter()
            .find(|m| m.nombre == "global")
            .unwrap()
            .solo_lectura
    );
    assert!(
        c.claude_md
            .iter()
            .any(|m| m.ambito == Ambito::Proyecto && m.existe)
    );
}

#[test]
fn agente_ida_y_vuelta() {
    let e = entorno("agente");
    let ruta = e.proyecto.join(".claude/agents/a.md");
    escribir(&ruta, "---\nname: a\n---");
    let apagada = alternar_archivo(&ruta, false).unwrap();
    assert!(apagada.to_string_lossy().ends_with("a.md.deck-disabled"));
    assert!(!ruta.exists());
    assert_eq!(alternar_archivo(&apagada, true).unwrap(), ruta);
    assert!(ruta.exists());
}

#[test]
fn hook_ida_y_vuelta_sin_tocar_lo_demas() {
    let e = entorno("hook");
    let settings = e.proyecto.join(".claude/settings.json");
    escribir(
        &settings,
        &json!({
            "permissions": {"allow": ["Bash(git:*)"]},
            "hooks": {"PostToolUse": [{"matcher": "Edit", "hooks": [
                {"type": "command", "command": "fmt.sh"},
                {"type": "command", "command": "lint.sh"}
            ]}]}
        })
        .to_string(),
    );
    let c = escanear_con(&e.proyecto, &e.home);
    let lint = c
        .hooks
        .iter()
        .find(|h| h.comando == "lint.sh")
        .unwrap()
        .clone();

    alternar_hook_con(&lint, &e.proyecto, &e.home, false).unwrap();
    let s = leer(&settings);
    assert_eq!(s["permissions"]["allow"][0], "Bash(git:*)");
    assert_eq!(
        s["hooks"]["PostToolUse"][0]["hooks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let c = escanear_con(&e.proyecto, &e.home);
    let off = c.hooks.iter().find(|h| h.comando == "lint.sh").unwrap();
    assert!(!off.activo);
    assert!(
        e.proyecto
            .join(".claude/.deck-backups")
            .read_dir()
            .unwrap()
            .count()
            >= 1
    );

    alternar_hook_con(off, &e.proyecto, &e.home, true).unwrap();
    let s = leer(&settings);
    let comandos: Vec<_> = s["hooks"]["PostToolUse"][0]["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["command"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(comandos, ["fmt.sh", "lint.sh"]);
    let c = escanear_con(&e.proyecto, &e.home);
    assert_eq!(c.hooks.iter().filter(|h| h.comando == "lint.sh").count(), 1);
}

#[test]
fn quitar_el_ultimo_hook_borra_el_evento() {
    let e = entorno("hook-ultimo");
    let settings = e.proyecto.join(".claude/settings.json");
    escribir(
        &settings,
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"x"}]}]}}"#,
    );
    let h = escanear_con(&e.proyecto, &e.home).hooks.remove(0);
    alternar_hook_con(&h, &e.proyecto, &e.home, false).unwrap();
    assert!(leer(&settings)["hooks"].get("Stop").is_none());
}

#[test]
fn mcp_ida_y_vuelta() {
    let e = entorno("mcp");
    let mcp = e.proyecto.join(".mcp.json");
    escribir(
        &mcp,
        r#"{"mcpServers":{"a":{"command":"x"},"b":{"command":"y"}}}"#,
    );
    alternar_mcp(&e.proyecto, "a", false).unwrap();
    assert!(leer(&mcp)["mcpServers"].get("a").is_none());
    assert_eq!(
        leer(&e.proyecto.join(".claude/deck-disabled.json"))["mcp"]["a"]["command"],
        "x"
    );
    let c = escanear_con(&e.proyecto, &e.home);
    assert!(!c.mcp.iter().find(|m| m.nombre == "a").unwrap().activo);

    alternar_mcp(&e.proyecto, "a", true).unwrap();
    assert_eq!(leer(&mcp)["mcpServers"]["a"]["command"], "x");
    assert!(
        leer(&e.proyecto.join(".claude/deck-disabled.json"))["mcp"]
            .get("a")
            .is_none()
    );
}

#[test]
fn un_json_roto_no_se_reescribe() {
    let e = entorno("roto");
    let mcp = e.proyecto.join(".mcp.json");
    escribir(&mcp, "{ roto");
    assert!(alternar_mcp(&e.proyecto, "a", false).is_err());
    assert_eq!(std::fs::read_to_string(&mcp).unwrap(), "{ roto");
}

#[test]
fn lo_de_solo_lectura_no_se_alterna() {
    let e = entorno("solo-lectura");
    escribir(
        &e.home.join(".claude.json"),
        r#"{"mcpServers":{"g":{"command":"x"}}}"#,
    );
    let c = escanear_con(&e.proyecto, &e.home);
    let g = c.mcp.iter().find(|m| m.nombre == "g").unwrap();
    assert!(alternar(g, &e.proyecto, false).is_err());
}
