//! Importación de Claude Deck v1 (la app Electron), de solo lectura.
//!
//! v1 puede estar abierta: su archivo se lee de una vez, sin bloquearlo, y no
//! se escribe nada en su carpeta. Lo de `remote*` (tokens, claves y
//! dispositivos) ni se mira.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::{EstadoDeck, ModoPestana, PestanaGuardada, PrefsProyecto, Workspace, clave_proyecto};

/// Lo que v1 aplica si nadie tocó el ajuste.
const AUTOCOMPACTADO_V1: f64 = 150_000.;

#[derive(Debug, Clone, PartialEq)]
pub struct SnippetV1 {
    pub id: String,
    pub nombre: String,
    pub texto: String,
    pub enviar: bool,
    /// Como `clave_proyecto`.
    pub proyecto: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PestanaV1 {
    pub guardada: PestanaGuardada,
    /// Volcado de la terminal, ya como lo espera `Store::guardar_historial`.
    pub historial: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Importacion {
    pub pestanas: Vec<PestanaV1>,
    /// Id, ya convertido, de la pestaña que v1 tenía a la vista.
    pub activa: Option<String>,
    /// Solo los que se apartan de lo que hay por defecto.
    pub proyectos: Vec<(String, PrefsProyecto)>,
    pub snippets: Vec<SnippetV1>,
    /// Lo que no tiene equivalente, para contárselo al usuario.
    pub notas: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Aplicado {
    /// Ids de las pestañas añadidas, en orden.
    pub pestanas: Vec<String>,
    pub proyectos: usize,
}

const SIN_PERMISOS: &str = "bypassPermissions";

/// `dir` es la carpeta de datos de v1 (`%APPDATA%\claude-deck`).
pub fn leer(dir: &Path) -> io::Result<Importacion> {
    let ruta = dir.join("deck-state.json");
    // v1 reescribe el archivo entero: se puede pillar a medias.
    let mut intentos = 0;
    let v: Value = loop {
        match serde_json::from_slice(&std::fs::read(&ruta)?) {
            Ok(v) => break v,
            Err(_) if intentos < 5 => {
                intentos += 1;
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidData, e)),
        }
    };
    Ok(convertir(&v, |id| {
        let archivo: String = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        std::fs::read_to_string(dir.join("scrollback").join(format!("{archivo}.term"))).ok()
    }))
}

fn convertir(v: &Value, scrollback: impl Fn(&str) -> Option<String>) -> Importacion {
    let mut r = Importacion::default();
    let mut proyectos: Vec<(String, PrefsProyecto)> = Vec::new();
    for (cwd, p) in v["projectPrefs"].as_object().into_iter().flatten() {
        proyectos.push((
            clave_proyecto(Path::new(cwd)),
            PrefsProyecto {
                usa_config_global: p["useGlobalConfig"].as_bool().unwrap_or(true),
                azure_proyecto: texto(&p["azureProject"]),
                azure_equipo: texto(&p["azureTeam"]),
                ..Default::default()
            },
        ));
    }

    let global = v["globalSettings"]["autoCompactTokens"]
        .as_f64()
        .unwrap_or(AUTOCOMPACTADO_V1);
    let (mut otros_cli, mut parametros, mut paneles) = (0, 0, 0);
    for t in v["tabs"].as_array().into_iter().flatten() {
        let (Some(id), Some(cwd)) = (texto(&t["id"]), texto(&t["cwd"])) else {
            continue;
        };
        let chat = t["mode"].as_str() == Some("chat");
        let otro_cli = t["cli"].as_str().is_some_and(|c| c != "claude");
        let modo = match (chat, otro_cli) {
            (true, _) => ModoPestana::Agentes,
            (false, true) => ModoPestana::Consola,
            (false, false) => ModoPestana::Terminal,
        };
        otros_cli += usize::from(modo == ModoPestana::Consola);
        paneles += usize::from(!chat && t["paneLayout"].as_str().is_some_and(|p| p != "single"));
        parametros += usize::from(t["llmParams"].as_object().is_some_and(|o| {
            o.iter()
                .any(|(k, v)| !k.starts_with("autoCompact") && !v.is_null())
        }));
        let permisos = texto(&t["permissionMode"]);
        let sin_permisos = permisos.as_deref() == Some(SIN_PERMISOS);

        let clave = clave_proyecto(Path::new(&cwd));
        let i = match proyectos.iter().position(|(c, _)| *c == clave) {
            Some(i) => i,
            None => {
                let usa_config_global = t["useGlobalConfig"].as_bool().unwrap_or(true);
                proyectos.push((
                    clave,
                    PrefsProyecto {
                        usa_config_global,
                        ..Default::default()
                    },
                ));
                proyectos.len() - 1
            }
        };
        // Aquí el umbral es del proyecto: manda su primera pestaña con dato.
        if chat && proyectos[i].1.autocompactar.is_none() {
            proyectos[i].1.autocompactar = autocompactado(t, global);
        }

        r.pestanas.push(PestanaV1 {
            historial: (!chat).then(|| scrollback(&id)).flatten().map(historial),
            guardada: PestanaGuardada {
                id: id_nuevo(&id),
                // v1 titula con la carpeta: eso no lo eligió nadie, y como
                // manual impediría los títulos automáticos.
                titulo_manual: texto(&t["title"])
                    .is_some_and(|x| !x.eq_ignore_ascii_case(&carpeta(Path::new(&cwd)))),
                titulo: texto(&t["title"]).unwrap_or_else(|| carpeta(Path::new(&cwd))),
                cwd: PathBuf::from(cwd),
                modo,
                claude_session_id: texto(&t["claudeSessionId"])
                    .filter(|_| modo != ModoPestana::Consola),
                modelo: texto(&t["model"]),
                modelo_respaldo: texto(&t["fallbackModel"]),
                modo_permisos: permisos,
                auto_total_confirmado: sin_permisos,
                creada_ms: t["createdAt"].as_u64().unwrap_or(0),
            },
        });
    }
    r.activa = texto(&v["activeTabId"]).map(|id| id_nuevo(&id));
    r.proyectos = proyectos
        .into_iter()
        .filter(|(_, p)| *p != PrefsProyecto::default())
        .collect();

    for s in v["snippets"].as_array().into_iter().flatten() {
        let (Some(id), Some(cuerpo)) = (texto(&s["id"]), texto(&s["text"])) else {
            continue;
        };
        r.snippets.push(SnippetV1 {
            id: id_nuevo(&id),
            nombre: texto(&s["name"]).unwrap_or_else(|| cuerpo.clone()),
            texto: cuerpo,
            enviar: s["submit"].as_bool().unwrap_or(false),
            proyecto: texto(&s["projectCwd"]).map(|c| clave_proyecto(Path::new(&c))),
        });
    }

    for (n, nota) in [
        (parametros, "con instrucciones o parámetros del modelo"),
        (otros_cli, "de otro CLI, abiertas como PowerShell"),
        (paneles, "con paneles divididos, que quedan en uno"),
    ] {
        if n > 0 {
            r.notas.push(format!("{n} {nota}"));
        }
    }
    r
}

/// v1 mide en tokens y aquí se guarda la fracción de la ventana: sin saber la
/// ventana de la sesión no hay conversión posible.
fn autocompactado(t: &Value, global: f64) -> Option<f64> {
    let p = &t["llmParams"];
    let de_la_pestana = p["autoCompactTokens"].as_f64();
    let pct = p["autoCompactPct"].as_f64().filter(|p| *p > 0.);
    if let (None, Some(pct)) = (de_la_pestana, pct) {
        return Some((pct / 100.).min(0.95));
    }
    let tokens = de_la_pestana.unwrap_or(global);
    let ventana = t["lastHealth"]["contextWindow"].as_f64()?;
    (tokens > 0. && ventana > 0.).then(|| (tokens / ventana).min(0.95))
}

/// El serializador de xterm deja la pantalla alternativa al final: lo que había
/// en una TUI a pantalla completa no es historial.
fn historial(volcado: String) -> String {
    match volcado.find("\x1b[?1049h") {
        Some(i) => volcado[..i].to_owned(),
        None => volcado,
    }
}

/// Estable, para reconocer lo ya importado; el prefijo evita chocar con los de
/// aquí.
fn id_nuevo(id: &str) -> String {
    let limpio: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("v1-{limpio}")
}

fn texto(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

fn carpeta(cwd: &Path) -> String {
    cwd.file_name().map_or_else(
        || cwd.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl Importacion {
    /// Añade lo que falte. Lo que ya está en la app nueva manda: repetirlo no
    /// duplica ni pisa nada.
    /// Devuelve el modo sin permisos a las pestañas ya importadas que lo
    /// perdieron. Las que tienen otro modo guardado no se tocan.
    pub fn corregir_permisos(&self, e: &mut EstadoDeck) -> usize {
        let mut n = 0;
        for g in self.pestanas.iter().map(|p| &p.guardada) {
            if g.modo_permisos.as_deref() != Some(SIN_PERMISOS) {
                continue;
            }
            if let Some(p) = e.pestana_mut(&g.id).filter(|p| p.modo_permisos.is_none()) {
                p.modo_permisos = Some(SIN_PERMISOS.to_owned());
                p.auto_total_confirmado = true;
                n += 1;
            }
        }
        n
    }

    pub fn aplicar(&self, e: &mut EstadoDeck) -> Aplicado {
        let mut r = Aplicado::default();
        let mut ids: HashSet<String> = e.pestanas.iter().map(|p| p.id.clone()).collect();
        let mut sesiones: HashSet<String> = e
            .pestanas
            .iter()
            .filter_map(|p| p.claude_session_id.clone())
            .collect();
        let vacio = e.pestanas.is_empty();
        for p in &self.pestanas {
            let g = &p.guardada;
            let repetida = g
                .claude_session_id
                .as_ref()
                .is_some_and(|s| !sesiones.insert(s.clone()));
            if repetida || !ids.insert(g.id.clone()) {
                continue;
            }
            // `workspace_activo` se guarda por nombre: no puede repetirse.
            let base = carpeta(&g.cwd);
            let mut nombre = base.clone();
            let mut n = 2;
            while e.workspaces.iter().any(|w| w.nombre == nombre) {
                nombre = format!("{base} {n}");
                n += 1;
            }
            if vacio && self.activa.as_ref() == Some(&g.id) {
                e.workspace_activo = Some(nombre.clone());
            }
            e.workspaces.push(Workspace {
                nombre,
                cwd: g.cwd.clone(),
                pestanas: vec![g.id.clone()],
                disposicion: Value::Null,
            });
            e.pestanas.push(g.clone());
            r.pestanas.push(g.id.clone());
        }
        for (clave, p) in &self.proyectos {
            match e.proyectos.get_mut(clave) {
                None => {
                    e.proyectos.insert(clave.clone(), p.clone());
                    r.proyectos += 1;
                }
                Some(q) => {
                    let antes = q.clone();
                    q.autocompactar = q.autocompactar.or(p.autocompactar);
                    // Un equipo de otro proyecto de Azure no serviría.
                    if q.azure_proyecto.is_none() {
                        q.azure_proyecto = p.azure_proyecto.clone();
                        q.azure_equipo = p.azure_equipo.clone();
                    }
                    r.proyectos += usize::from(antes != *q);
                }
            }
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ejemplo() -> Value {
        json!({
            "tabs": [
                { "id": "aaa", "title": "Carrito", "cwd": "C:\\Demo\\Tienda", "profile": "shell",
                  "mode": "chat", "claudeSessionId": "s-1", "model": "opus",
                  "fallbackModel": "sonnet", "permissionMode": "bypassPermissions",
                  "useGlobalConfig": true, "llmParams": { "systemPromptAppend": "breve" },
                  "lastHealth": { "contextWindow": 1000000 }, "createdAt": 5 },
                { "id": "bbb", "title": "Api", "cwd": "C:\\Demo\\Api", "profile": "claude",
                  "claudeSessionId": "s-2", "permissionMode": "plan", "useGlobalConfig": false,
                  "createdAt": 6 },
                { "id": "ccc", "title": "Otro CLI", "cwd": "C:\\Demo\\tienda", "profile": "claude",
                  "mode": "terminal", "cli": "codex", "paneLayout": "cols", "createdAt": 7 }
            ],
            "activeTabId": "bbb",
            "snippets": [
                { "id": "x", "name": "Pruebas", "text": "corre las pruebas", "submit": true },
                { "id": "y", "name": "Local", "text": "solo aquí", "submit": false,
                  "projectCwd": "C:\\Demo\\Tienda\\" }
            ],
            "projectPrefs": {
                "c:\\demo\\tienda": { "useGlobalConfig": false, "azureProject": "Demo",
                                       "azureTeam": "Equipo", "shell": "cmd" },
                "c:\\demo\\igual": { "useGlobalConfig": true }
            },
            "globalSettings": { "autoCompactTokens": 300000 },
            "remote": { "enabled": true, "tunelToken": "NO-IMPORTAR" },
            "remoteDevices": [{ "nombre": "NO-IMPORTAR" }],
            "remoteHashes": ["NO-IMPORTAR"],
            "remotePushKeys": { "privateKey": "NO-IMPORTAR" },
            "remotePushSubs": [{ "endpoint": "NO-IMPORTAR" }]
        })
    }

    #[test]
    fn lee_una_carpeta_de_v1_sin_tocarla() {
        let dir = std::env::temp_dir().join(format!("deck-v1-{}", crate::ahora_ms()));
        std::fs::create_dir_all(dir.join("scrollback")).unwrap();
        let original = serde_json::to_vec(&ejemplo()).unwrap();
        std::fs::write(dir.join("deck-state.json"), &original).unwrap();
        std::fs::write(
            dir.join("scrollback/bbb.term"),
            "\x1b[32mhola\x1b[0m\r\n\x1b[?1049h\x1b[Hmenú",
        )
        .unwrap();
        std::fs::write(dir.join("scrollback/aaa.term"), "de un chat").unwrap();

        let r = leer(&dir).unwrap();
        let p: Vec<_> = r.pestanas.iter().map(|p| &p.guardada).collect();
        assert_eq!(
            p.iter().map(|p| p.modo).collect::<Vec<_>>(),
            [
                ModoPestana::Agentes,
                ModoPestana::Terminal,
                ModoPestana::Consola
            ]
        );
        assert_eq!(
            (p[0].titulo.as_str(), p[0].titulo_manual),
            ("Carrito", true)
        );
        assert_eq!((p[1].titulo.as_str(), p[1].titulo_manual), ("Api", false));
        assert_eq!(p[0].claude_session_id.as_deref(), Some("s-1"));
        assert_eq!(p[0].modelo.as_deref(), Some("opus"));
        assert_eq!(p[0].modelo_respaldo.as_deref(), Some("sonnet"));
        assert_eq!(p[0].modo_permisos.as_deref(), Some("bypassPermissions"));
        assert_eq!(p[1].modo_permisos.as_deref(), Some("plan"));
        assert_eq!(r.activa.as_deref(), Some("v1-bbb"));
        assert_eq!(r.pestanas[0].historial, None);
        assert_eq!(
            r.pestanas[1].historial.as_deref(),
            Some("\x1b[32mhola\x1b[0m\r\n")
        );
        assert_eq!(r.notas.len(), 3);

        let prefs = |c: &str| r.proyectos.iter().find(|(k, _)| k == c).map(|(_, p)| p);
        let tienda = prefs("c:\\demo\\tienda").unwrap();
        assert!(!tienda.usa_config_global);
        assert_eq!(tienda.autocompactar, Some(0.3));
        assert_eq!(tienda.azure_proyecto.as_deref(), Some("Demo"));
        assert_eq!(tienda.azure_equipo.as_deref(), Some("Equipo"));
        assert!(!prefs("c:\\demo\\api").unwrap().usa_config_global);
        assert_eq!(prefs("c:\\demo\\igual"), None);
        assert_eq!(r.snippets[0].proyecto, None);
        assert!(r.snippets[0].enviar);
        assert_eq!(r.snippets[1].proyecto.as_deref(), Some("c:\\demo\\tienda"));

        let mut e = EstadoDeck::default();
        r.aplicar(&mut e);
        let todo = format!("{r:?}{}", serde_json::to_string(&e).unwrap());
        assert!(!todo.contains("NO-IMPORTAR"));

        assert_eq!(
            std::fs::read(dir.join("deck-state.json")).unwrap(),
            original
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn las_ya_importadas_recuperan_su_modo_si_no_eligieron_otro() {
        let r = convertir(&ejemplo(), |_| None);
        let mut e = EstadoDeck::default();
        r.aplicar(&mut e);
        e.pestanas[0].modo_permisos = None;
        e.pestanas[1].modo_permisos = None;
        assert_eq!(r.corregir_permisos(&mut e), 1);
        assert_eq!(
            e.pestanas[0].modo_permisos.as_deref(),
            Some("bypassPermissions")
        );
        assert_eq!(e.pestanas[1].modo_permisos, None);

        e.pestanas[0].modo_permisos = Some("default".into());
        assert_eq!(r.corregir_permisos(&mut e), 0);
    }

    #[test]
    fn repetir_la_importacion_no_cambia_nada() {
        let r = convertir(&ejemplo(), |_| None);
        let mut e = EstadoDeck::default();
        let primera = r.aplicar(&mut e);
        assert_eq!(primera.pestanas, ["v1-aaa", "v1-bbb", "v1-ccc"]);
        assert_eq!(primera.proyectos, 2);
        assert_eq!(e.workspace_activo.as_deref(), Some("Api"));
        assert_eq!(e.workspaces[2].nombre, "tienda");
        let antes = e.clone();
        assert_eq!(r.aplicar(&mut e), Aplicado::default());
        assert_eq!(e, antes);
    }

    #[test]
    fn lo_de_la_app_nueva_manda() {
        let mut e = EstadoDeck::default();
        e.pestanas.push(PestanaGuardada {
            id: "p1".into(),
            claude_session_id: Some("s-1".into()),
            ..Default::default()
        });
        e.workspace_activo = Some("Mío".into());
        e.prefs_mut(Path::new("C:/Demo/Tienda")).autocompactar = Some(0.8);
        let r = convertir(&ejemplo(), |_| None).aplicar(&mut e);
        assert_eq!(r.pestanas, ["v1-bbb", "v1-ccc"]);
        assert_eq!(e.workspace_activo.as_deref(), Some("Mío"));
        let p = e.prefs(Path::new("C:/Demo/Tienda"));
        assert!(p.usa_config_global);
        assert_eq!(p.autocompactar, Some(0.8));
        assert_eq!(p.azure_proyecto.as_deref(), Some("Demo"));
    }

    #[test]
    fn manda_lo_de_la_pestana_y_cero_es_apagado() {
        let salud = json!({ "contextWindow": 200000 });
        let con = |p: Value| autocompactado(&json!({"llmParams": p, "lastHealth": salud}), 150000.);
        assert_eq!(con(json!({ "autoCompactPct": 60 })), Some(0.6));
        assert_eq!(
            con(json!({ "autoCompactPct": 60, "autoCompactTokens": 0 })),
            None
        );
        assert_eq!(con(json!({})), Some(0.75));
        assert_eq!(con(json!({ "autoCompactTokens": 900000 })), Some(0.95));
        assert_eq!(autocompactado(&json!({}), 150000.), None);
    }
}
