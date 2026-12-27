//! Grafo de ramas y commits del repo de un proyecto, vía el `git` instalado
//! (sin libgit2, que exigiría compilar C).
//!
//! Las llamadas son bloqueantes: la UI debe hacerlas en el executor de fondo.

use std::path::Path;
use std::process::Command;

use serde::Serialize;

const SEP: char = '\u{1f}';
const MAX_COMMITS: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Commit {
    pub hash: String,
    pub padres: Vec<String>,
    pub autor: String,
    /// Fecha relativa tal como la da git («hace 2 horas»).
    pub fecha: String,
    /// Ramas y etiquetas que apuntan a este commit.
    pub refs: Vec<String>,
    pub asunto: String,
    /// Carril (columna) del commit en el grafo.
    pub carril: usize,
    /// Carriles de los padres que no son el primero (merges).
    pub carriles_merge: Vec<usize>,
    /// Carriles que siguen vivos después de esta fila.
    pub activos_despues: Vec<usize>,
    /// Carriles que confluyen en este commit y se cierran.
    pub cierra: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rama {
    pub nombre: String,
    pub actual: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct InfoGit {
    pub es_repo: bool,
    pub rama: String,
    /// Archivos con cambios sin commitear.
    pub cambios: usize,
    pub ramas: Vec<Rama>,
    pub commits: Vec<Commit>,
    pub error: Option<String>,
}

/// Commit leído de `git log`, antes de asignarle carriles.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitCrudo {
    pub hash: String,
    pub padres: Vec<String>,
    pub autor: String,
    pub fecha: String,
    pub refs: Vec<String>,
    pub asunto: String,
}

/// Asigna carriles para pintar el grafo: cada carril «espera» un hash; el
/// commit toma el carril que lo esperaba (o uno libre), deja ahí su primer
/// padre y abre carriles para los demás.
pub fn asignar_carriles(commits: Vec<CommitCrudo>) -> Vec<Commit> {
    let mut carriles: Vec<Option<String>> = Vec::new();
    let libre = |c: &mut Vec<Option<String>>| match c.iter().position(Option::is_none) {
        Some(i) => i,
        None => {
            c.push(None);
            c.len() - 1
        }
    };
    commits
        .into_iter()
        .map(|c| {
            let carril = carriles
                .iter()
                .position(|h| h.as_deref() == Some(c.hash.as_str()))
                .unwrap_or_else(|| libre(&mut carriles));
            let mut cierra = Vec::new();
            for (i, h) in carriles.iter_mut().enumerate() {
                if i != carril && h.as_deref() == Some(c.hash.as_str()) {
                    *h = None;
                    cierra.push(i);
                }
            }
            carriles[carril] = c.padres.first().cloned();
            let mut carriles_merge = Vec::new();
            for padre in c.padres.iter().skip(1) {
                let l = match carriles
                    .iter()
                    .position(|h| h.as_deref() == Some(padre.as_str()))
                {
                    Some(l) => l,
                    None => {
                        let l = libre(&mut carriles);
                        carriles[l] = Some(padre.clone());
                        l
                    }
                };
                carriles_merge.push(l);
            }
            let activos_despues = carriles
                .iter()
                .enumerate()
                .filter_map(|(i, h)| h.is_some().then_some(i))
                .collect();
            Commit {
                hash: c.hash,
                padres: c.padres,
                autor: c.autor,
                fecha: c.fecha,
                refs: c.refs,
                asunto: c.asunto,
                carril,
                carriles_merge,
                activos_despues,
                cierra,
            }
        })
        .collect()
}

fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Sin esto, cada llamada abre una ventana de consola desde la app gráfica.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let salida = cmd
        .output()
        .map_err(|e| format!("no se pudo ejecutar git: {e}"))?;
    if salida.status.success() {
        Ok(String::from_utf8_lossy(&salida.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&salida.stderr).trim().to_owned())
    }
}

pub fn parsear_log(log: &str) -> Vec<CommitCrudo> {
    log.lines()
        .filter(|l| !l.is_empty())
        .map(|linea| {
            let mut p = linea.split(SEP);
            let mut sig = || p.next().unwrap_or("").to_owned();
            let hash = sig();
            let padres = sig().split_whitespace().map(str::to_owned).collect();
            let autor = sig();
            let fecha = sig();
            let refs = sig()
                .split(',')
                .map(|r| r.trim().trim_start_matches("HEAD -> ").to_owned())
                .filter(|r| !r.is_empty() && r != "HEAD")
                .collect();
            let asunto = sig();
            CommitCrudo {
                hash,
                padres,
                autor,
                fecha,
                refs,
                asunto,
            }
        })
        .collect()
}

pub fn info(cwd: &Path) -> InfoGit {
    if git(cwd, &["rev-parse", "--is-inside-work-tree"]).is_err() {
        return InfoGit::default();
    }
    let formato = format!("--pretty=format:%H{SEP}%P{SEP}%an{SEP}%ar{SEP}%D{SEP}%s");
    let n = MAX_COMMITS.to_string();
    let r = (|| -> Result<InfoGit, String> {
        let rama = git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .to_owned();
        let cambios = git(cwd, &["status", "--porcelain"])?
            .lines()
            .filter(|l| !l.is_empty())
            .count();
        let ramas = git(cwd, &["branch", "--format=%(HEAD)%(refname:short)"])?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| Rama {
                nombre: l.trim_start_matches('*').to_owned(),
                actual: l.starts_with('*'),
            })
            .collect();
        // Un repo recién creado no tiene commits: `git log` falla y no es un error.
        let log =
            git(cwd, &["log", "--all", "--topo-order", "-n", &n, &formato]).unwrap_or_default();
        Ok(InfoGit {
            es_repo: true,
            rama,
            cambios,
            ramas,
            commits: asignar_carriles(parsear_log(&log)),
            error: None,
        })
    })();
    r.unwrap_or_else(|e| InfoGit {
        es_repo: true,
        error: Some(e.chars().take(300).collect()),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(hash: &str, padres: &[&str]) -> CommitCrudo {
        CommitCrudo {
            hash: hash.into(),
            padres: padres.iter().map(|p| p.to_string()).collect(),
            autor: "a".into(),
            fecha: "ayer".into(),
            refs: vec![],
            asunto: hash.into(),
        }
    }

    #[test]
    fn historia_lineal_en_un_carril() {
        let f = asignar_carriles(vec![c("a", &["b"]), c("b", &["c"]), c("c", &[])]);
        assert_eq!(f.iter().map(|r| r.carril).collect::<Vec<_>>(), [0, 0, 0]);
        assert!(f[0].carriles_merge.is_empty());
        assert!(f[2].activos_despues.is_empty());
    }

    #[test]
    fn un_merge_abre_carril_para_el_segundo_padre() {
        let f = asignar_carriles(vec![
            c("m", &["a", "f"]),
            c("a", &["base"]),
            c("f", &["base"]),
        ]);
        assert_eq!(f[0].carril, 0);
        assert_eq!(f[0].carriles_merge.len(), 1);
        assert!(f[0].carriles_merge[0] > 0);
        assert_eq!(f[0].activos_despues.len(), 2);
    }

    #[test]
    fn confluencia_cierra_el_carril() {
        let f = asignar_carriles(vec![
            c("m", &["a", "f"]),
            c("a", &["base"]),
            c("f", &["base"]),
            c("base", &[]),
        ]);
        assert!(!f[3].cierra.is_empty());
        assert!(f[3].activos_despues.is_empty());
    }

    #[test]
    fn commits_vivos_a_la_vez_no_comparten_carril() {
        let f = asignar_carriles(vec![c("m", &["a", "f"]), c("a", &["x"]), c("f", &["y"])]);
        assert_ne!(f[1].carril, f[2].carril);
    }

    #[test]
    fn parsea_refs_y_padres() {
        let log = format!(
            "h1{SEP}p1 p2{SEP}Ana{SEP}hace 1 hora{SEP}HEAD -> main, origin/main{SEP}Asunto"
        );
        let c = &parsear_log(&log)[0];
        assert_eq!(c.padres, ["p1", "p2"]);
        assert_eq!(c.refs, ["main", "origin/main"]);
        assert_eq!(c.asunto, "Asunto");
    }

    #[test]
    fn lee_un_repo_real() {
        let dir = std::env::temp_dir().join(format!("deck-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = |a: &[&str]| git(&dir, a).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "uno",
        ]);
        g(&["checkout", "-q", "-b", "rama"]);
        g(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "dos",
        ]);
        std::fs::write(dir.join("x.txt"), "x").unwrap();

        let i = info(&dir);
        assert!(i.es_repo);
        assert_eq!(i.rama, "rama");
        assert_eq!(i.cambios, 1);
        assert_eq!(i.commits.len(), 2);
        assert_eq!(i.commits[0].asunto, "dos");
        assert!(i.ramas.iter().any(|r| r.nombre == "rama" && r.actual));
        assert!(!info(&std::env::temp_dir().join("no-existe-deck-git")).es_repo);
    }
}
