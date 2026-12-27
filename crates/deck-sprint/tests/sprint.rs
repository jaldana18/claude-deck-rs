//! Contra un servidor MCP falso: este mismo ejecutable, lanzado con el filtro
//! `servidor_falso`. Lo que libtest escribe por stdout sirve de ruido.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use deck_sprint::{Azure, ErrorSprint};
use serde_json::{Value, json};
use smol::block_on;

const VAR_DIR: &str = "DECK_MCP_FALSO";

#[test]
#[ignore = "es el servidor falso, no una prueba"]
fn servidor_falso() {
    let Ok(dir) = std::env::var(VAR_DIR).map(PathBuf::from) else {
        return;
    };
    let anotar = |archivo: &str, linea: &str| {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(archivo))
            .unwrap();
        writeln!(f, "{linea}").unwrap();
    };
    anotar("arranques", &std::process::id().to_string());
    let decir = |v: Value| {
        let mut o = std::io::stdout();
        writeln!(o, "{v}").unwrap();
        o.flush().unwrap();
    };
    println!("aviso que no es JSON");
    for linea in std::io::stdin().lock().lines() {
        let m: Value = serde_json::from_str(&linea.unwrap()).unwrap();
        let id = m["id"].clone();
        match m["method"].as_str() {
            Some("initialize") => {
                decir(json!({"jsonrpc":"2.0","id":"p1","method":"ping"}));
                decir(json!({"jsonrpc":"2.0","id":id,"result":{
                    "protocolVersion":"2025-06-18","capabilities":{},"serverInfo":{"name":"f"}}}));
            }
            Some("notifications/initialized") => anotar("mensajes", "inicializado"),
            Some("tools/call") => {
                let a = &m["params"]["arguments"];
                anotar("mensajes", &m["params"].to_string());
                let bien = |v: Value| (format!("Project: [X]\n{v}"), false);
                let (texto, error) = match (
                    m["params"]["name"].as_str().unwrap(),
                    a["action"].as_str().unwrap_or(""),
                ) {
                    ("core_list_projects", _) => {
                        bien(json!([{"id":"1","name":"Zeta"},{"id":"2","name":"Ánfora"}]))
                    }
                    ("core_list_project_teams", _) if a["project"] == "morir" => return,
                    ("core_list_project_teams", _) => ("TF400813: sin permiso".into(), true),
                    ("work", _) => bien(json!({"value":[
                        {"id":"i1","name":"Sprint 1","attributes":{"timeFrame":"past"}},
                        {"id":"i2","name":"Sprint 2","attributes":{"timeFrame":"current",
                            "startDate":"2026-12-21T00:00:00Z","finishDate":"2027-01-03T00:00:00Z"}}
                    ]})),
                    (_, "list_for_iteration") => {
                        assert_eq!(a["iterationId"], "i2");
                        let r: Vec<Value> = (1..=150)
                            .map(|n| {
                                json!({"rel":null,"target":{"id":n,
                                "url":format!("https://x/_apis/wit/workItems/{n}")}})
                            })
                            .collect();
                        bien(
                            json!({"workItemRelations":r,"otro":{"id":999,"url":"https://x/otro"}}),
                        )
                    }
                    (_, "get_batch") => {
                        let ids = a["ids"].as_array().unwrap();
                        assert!(ids.len() <= 100);
                        bien(json!(
                            ids.iter()
                                .map(|n| json!({"id":n,"fields":{
                            "System.Title":format!("Tarea ñ {n}"),
                            "System.State":"Active","System.WorkItemType":"User Story",
                            "System.AssignedTo":{"displayName":"Persona Uno"},
                            "Microsoft.VSTS.Scheduling.StoryPoints":3.0}}))
                                .collect::<Vec<_>>()
                        ))
                    }
                    otra => panic!("herramienta inesperada: {otra:?}"),
                };
                decir(json!({"jsonrpc":"2.0","id":id,"result":{
                    "content":[{"type":"text","text":texto}],"isError":error}}));
            }
            // Respuesta a nuestro ping.
            None => anotar("mensajes", &format!("pong {id} {}", m["result"])),
            otro => panic!("{otro:?}"),
        }
    }
}

struct Entorno {
    dir: PathBuf,
}

impl Entorno {
    fn nuevo(nombre: &str) -> Entorno {
        let dir = std::env::temp_dir().join(format!("deck-sprint-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("proyecto")).unwrap();
        Entorno { dir }
    }

    /// Con `cmd /c` de por medio, como `npx`: el servidor es un nieto.
    fn servidor(&self) -> Value {
        json!({ "azure-devops": {
            "command": "cmd.exe",
            "args": ["/c", std::env::current_exe().unwrap(),
                "servidor_falso", "--exact", "--ignored", "--nocapture"],
            "env": { VAR_DIR: self.dir }
        }})
    }

    fn escribir(&self, ruta: &str, v: Value) {
        std::fs::write(self.dir.join(ruta), v.to_string()).unwrap();
    }

    fn leer(&self, archivo: &str) -> Vec<String> {
        std::fs::read_to_string(self.dir.join(archivo))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn proyecto(&self) -> PathBuf {
        self.dir.join("proyecto")
    }
}

fn vivo(pid: &str) -> bool {
    let o = std::process::Command::new("tasklist")
        .args(["/NH", "/FI", &format!("PID eq {pid}")])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).contains(pid)
}

#[test]
fn sprint_actual_en_lotes_y_sin_huerfanos() {
    let e = Entorno::nuevo("actual");
    e.escribir(".claude.json", json!({ "mcpServers": e.servidor() }));
    let (a, cwd) = (Azure::nuevo(&e.dir), e.proyecto());

    let (s, p) = block_on(futures_lite::future::zip(
        a.sprint(&cwd, "X", "E", None),
        a.proyectos(&cwd),
    ));
    let s = s.unwrap();
    assert_eq!(p.unwrap(), ["Zeta", "Ánfora"]);
    assert_eq!(
        (s.iteracion.nombre.as_str(), s.iteracion.actual),
        ("Sprint 2", true)
    );
    assert_eq!(s.tareas.len(), 150);
    assert_eq!(s.tareas[0].titulo, "Tarea ñ 1");
    assert_eq!(s.tareas[0].asignada_a.as_deref(), Some("Persona Uno"));
    assert_eq!(s.tareas[0].puntos, Some(3.0));

    let r = block_on(a.equipos(&cwd, "X"));
    assert!(matches!(r, Err(ErrorSprint::Herramienta(t)) if t.contains("TF400813")));

    let mensajes = e.leer("mensajes");
    assert!(mensajes.contains(&"inicializado".to_owned()));
    assert!(mensajes.contains(&"pong \"p1\" {}".to_owned()));
    let arranques = e.leer("arranques");
    assert_eq!(arranques.len(), 1, "una sola conexión compartida");
    assert!(vivo(&arranques[0]));
    drop(a);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!vivo(&arranques[0]), "el nieto muere con la conexión");
    let _ = std::fs::remove_dir_all(&e.dir);
}

#[test]
fn si_el_servidor_muere_reconecta_una_vez() {
    let e = Entorno::nuevo("muere");
    // Alcance local de otro proyecto: también vale.
    e.escribir(
        ".claude.json",
        json!({ "projects": { "C:/otro": { "mcpServers": e.servidor() } } }),
    );
    let (a, cwd) = (Azure::nuevo(&e.dir), e.proyecto());
    block_on(a.proyectos(&cwd)).unwrap();
    let r = block_on(a.equipos(&cwd, "morir"));
    assert!(matches!(r, Err(ErrorSprint::Cerrado)), "{r:?}");
    assert_eq!(e.leer("arranques").len(), 2);
    block_on(a.proyectos(&cwd)).unwrap();
    assert_eq!(e.leer("arranques").len(), 3);
    drop(a);
    let _ = std::fs::remove_dir_all(&e.dir);
}

#[test]
fn el_mcp_json_del_proyecto_necesita_aprobacion() {
    let e = Entorno::nuevo("aprobar");
    let cwd = e.proyecto();
    let pedir = |cwd: &Path| block_on(Azure::nuevo(&e.dir).proyectos(cwd));
    assert!(matches!(pedir(&cwd), Err(ErrorSprint::SinServidor)));

    e.escribir("proyecto/.mcp.json", json!({ "mcpServers": e.servidor() }));
    assert!(matches!(pedir(&cwd), Err(ErrorSprint::SinAprobar)));
    assert!(e.leer("arranques").is_empty());

    let clave = cwd.to_string_lossy().replace('\\', "/");
    e.escribir(
        ".claude.json",
        json!({ "projects": { clave: { "enabledMcpjsonServers": ["azure-devops"] } } }),
    );
    assert_eq!(pedir(&cwd).unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(&e.dir);
}
