//! Rutas de archivo dentro de lo que escribe Claude: cuáles lo son y a qué
//! archivo de este equipo llevan.

use std::cell::Cell;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

#[derive(Clone, Debug, PartialEq)]
pub struct Referencia {
    pub ruta: PathBuf,
    pub linea: Option<u32>,
    pub columna: Option<u32>,
}

/// Consultas al disco que se permiten por mensaje.
const CONSULTAS: usize = 400;
const CONSULTAS_DOCUMENTO: usize = 5000;
const LARGO_MAX: usize = 400;
/// Palabras que puede abarcar una ruta absoluta con espacios sin comillas.
const PALABRAS_MAX: usize = 7;
/// Archivos con nombre propio, sin extensión que los delate.
const CON_NOMBRE: [&str; 10] = [
    "dockerfile",
    "makefile",
    "license",
    "licence",
    "readme",
    "changelog",
    "jenkinsfile",
    "procfile",
    "gemfile",
    "justfile",
];

static POSICION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(.+?)(?::(\d{1,7})(?:[-–]\d+|:(\d{1,5})(?:[-–][\d:]+)?)?|#L(\d{1,7})(?:-L?\d+)?|\((\d{1,7})(?:,\s?(\d{1,5}))?\))$",
    )
    .unwrap()
});
static ARCHIVO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[^/\\]*[^/\\.\s][^/\\]*\.[A-Za-z][A-Za-z0-9_-]{0,11}$").unwrap()
});

/// Separa `:línea:columna`, `#L12` y `(12,5)`.
fn partir_posicion(s: &str) -> (&str, Option<u32>, Option<u32>) {
    let Some(c) = POSICION.captures(s) else {
        return (s, None, None);
    };
    let n = |i: usize| c.get(i).and_then(|m| m.as_str().parse().ok());
    (
        c.get(1).map_or(s, |m| m.as_str()),
        n(2).or_else(|| n(4)).or_else(|| n(5)),
        n(3).or_else(|| n(6)),
    )
}

/// `NUL` y compañía existen en todas las carpetas de Windows.
fn es_dispositivo(nombre: &str) -> bool {
    let n = nombre.split('.').next().unwrap_or("").trim_end();
    let n = n.to_ascii_uppercase();
    matches!(
        n.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (n.len() == 4
        && (n.starts_with("COM") || n.starts_with("LPT"))
        && n.ends_with(|c: char| c.is_ascii_digit()))
}

/// Si tiene pinta de ruta, antes de mirar el disco.
fn parece_ruta(s: &str) -> bool {
    let nombre = s.rsplit(['/', '\\']).next().unwrap_or(s);
    if s.contains(['/', '\\']) {
        // Fracciones, fechas y «24/7».
        return !s
            .split(['/', '\\'])
            .all(|x| x.chars().all(|c| c.is_ascii_digit() || ".,%".contains(c)));
    }
    let oculto = nombre
        .strip_prefix('.')
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_alphabetic()) && !r.contains(' '));
    oculto || ARCHIVO.is_match(nombre) || CON_NOMBRE.contains(&nombre.to_lowercase().as_str())
}

/// Ruta completa de `s` vista desde `cwd`. Las de red se descartan: solo
/// preguntar si existen ya envía las credenciales de Windows a ese servidor.
fn completar(s: &str, cwd: &Path) -> Option<PathBuf> {
    if s.is_empty()
        || s.len() > LARGO_MAX
        || s.contains(['*', '?', '<', '>', '|', '"', '\n', '\t', '\0'])
        || s.contains("://")
        || s.starts_with("\\\\")
        || s.starts_with("//")
    {
        return None;
    }
    let normal = s.replace('/', "\\");
    let b = normal.as_bytes();
    let unidad = |i: usize| b.get(i).is_some_and(u8::is_ascii_alphabetic);
    let ruta = if unidad(0) && b.get(1) == Some(&b':') {
        if b.get(2) != Some(&b'\\') || normal[2..].contains(':') {
            return None;
        }
        PathBuf::from(&normal)
    } else if normal.contains(':') {
        return None;
    } else if let Some(r) = normal.strip_prefix("~\\") {
        PathBuf::from(std::env::var_os("USERPROFILE")?).join(r)
    } else if b[0] == b'\\' {
        // `/c/Users/…`, como las escribe Git Bash. Otra barra inicial es un
        // comando (`/compact`) o la ruta de una web.
        if !(unidad(1) && b.get(2) == Some(&b'\\')) {
            return None;
        }
        PathBuf::from(format!("{}:{}", &normal[1..2], &normal[2..]))
    } else {
        cwd.join(&normal)
    };
    let mut nombres = 0;
    for parte in normal.split('\\').filter(|p| !p.is_empty()) {
        if parte == "." || parte == ".." {
            continue;
        }
        nombres += 1;
        // Windows quita puntos y espacios finales: abriría otro archivo.
        if es_dispositivo(parte) || parte.ends_with(['.', ' ']) || parte.starts_with(' ') {
            return None;
        }
    }
    (nombres > 0).then(|| limpiar(&ruta))
}

/// Resuelve `.` y `..` sin tocar el disco.
fn limpiar(ruta: &Path) -> PathBuf {
    let mut r = PathBuf::new();
    for c in ruta.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                r.pop();
            }
            c => r.push(c),
        }
    }
    r
}

/// Busca rutas; `existe` es la única que mira el disco.
pub struct Buscador<'a> {
    bases: Vec<&'a Path>,
    existe: &'a dyn Fn(&Path) -> bool,
    quedan: Cell<usize>,
}

impl<'a> Buscador<'a> {
    pub fn nuevo(cwd: &'a Path, existe: &'a dyn Fn(&Path) -> bool) -> Self {
        Buscador {
            bases: vec![cwd],
            existe,
            quedan: Cell::new(CONSULTAS),
        }
    }

    /// `s` entero, si es una ruta que existe.
    /// Un documento: lo relativo es a su carpeta y, si ahí no está, al proyecto.
    pub fn de_documento(mut self, carpeta: &'a Path) -> Self {
        self.bases.insert(0, carpeta);
        self.quedan.set(CONSULTAS_DOCUMENTO);
        self
    }

    pub fn entera(&self, s: &str) -> Option<Referencia> {
        let (base, linea, columna) = partir_posicion(s);
        // Un archivo puede llamarse `a(1).txt`, pero no acabar en `:12`.
        [(s, None, None), (base, linea, columna)]
            .into_iter()
            .skip(usize::from(linea.is_some() && !s.ends_with(')')))
            .take(if linea.is_some() { 2 } else { 1 })
            .filter(|(s, ..)| parece_ruta(s))
            .flat_map(|x| self.bases.iter().map(move |base| (x, *base)))
            .find_map(|((s, linea, columna), base)| {
                let ruta = completar(s, base)?;
                self.quedan.set(self.quedan.get().checked_sub(1)?);
                (self.existe)(&ruta).then_some(Referencia {
                    ruta,
                    linea,
                    columna,
                })
            })
    }

    /// Destino de un enlace Markdown que no es una web.
    pub fn enlace(&self, destino: &str) -> Option<Referencia> {
        let d = destino
            .strip_prefix("file:///")
            .unwrap_or(destino)
            .trim_start_matches("vscode://file/");
        self.entera(&sin_porcentajes(d)).or_else(|| {
            // `guia.md#instalar`
            let (sin_seccion, _) = d.split_once('#')?;
            self.entera(&sin_porcentajes(sin_seccion))
        })
    }

    /// Todas las que haya en un texto corrido.
    pub fn en_texto(&self, s: &str) -> Vec<(Range<usize>, Referencia)> {
        let mut r = Vec::new();
        let mut i = 0;
        while let Some(salto) = s[i..].find(|c: char| !c.is_whitespace()) {
            let ini = i + salto;
            let fin = s[ini..]
                .find(char::is_whitespace)
                .map_or(s.len(), |n| ini + n);
            match self.desde(s, ini, fin) {
                Some((rango, x)) => {
                    i = rango.end;
                    r.push((rango, x));
                }
                None => i = fin,
            }
        }
        r
    }

    fn desde(&self, s: &str, ini: usize, fin: usize) -> Option<(Range<usize>, Referencia)> {
        // Entre comillas puede llevar espacios.
        let mut cs = s[ini..].chars();
        let cierre = match cs.next()? {
            '"' => Some('"'),
            '\'' => Some('\''),
            '“' => Some('”'),
            '«' => Some('»'),
            _ => None,
        };
        if let Some(c) = cierre {
            let dentro = s.len() - cs.as_str().len();
            let resto = s[dentro..].split('\n').next().unwrap_or("");
            if let Some(n) = resto.find(c)
                && let Some(x) = self.entera(&resto[..n])
            {
                return Some((dentro..dentro + n, x));
            }
        }

        let palabra = recortar(s, ini..fin);
        let b = s[palabra.clone()].as_bytes();
        let absoluta = b.len() > 2
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/');
        if absoluta {
            // La más larga que exista: `C:\Mis cosas\a.txt` antes que `C:\Mis`.
            let linea = s[palabra.start..].split('\n').next().unwrap_or("");
            let mut fines: Vec<usize> = linea
                .match_indices(' ')
                .map(|(n, _)| palabra.start + n)
                .chain([palabra.start + linea.len()])
                .take(PALABRAS_MAX)
                .collect();
            fines.retain(|f| *f > fin);
            for f in fines.into_iter().rev() {
                let rango = recortar(s, palabra.start..f);
                if let Some(x) = self.entera(&s[rango.clone()]) {
                    return Some((rango, x));
                }
            }
        }
        self.entera(&s[palabra.clone()]).map(|x| (palabra, x))
    }
}

/// Quita la puntuación que rodea a una palabra. Un paréntesis de cierre se
/// queda si el suyo de apertura está dentro.
fn recortar(s: &str, mut r: Range<usize>) -> Range<usize> {
    const ABREN: &str = "([{\"'`«“‘*¿¡";
    const CIERRAN: &str = "]}\"'`»”’*.,;:!?…";
    while let Some(c) = s[r.clone()].chars().next().filter(|c| ABREN.contains(*c)) {
        r.start += c.len_utf8();
    }
    while let Some(c) = s[r.clone()].chars().next_back() {
        if !(CIERRAN.contains(c) || (c == ')' && !s[r.clone()].contains('('))) {
            break;
        }
        r.end -= c.len_utf8();
    }
    r
}

fn sin_porcentajes(s: &str) -> String {
    let b = s.as_bytes();
    let mut r = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        r.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(r).unwrap_or_else(|_| s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CWD: &str = r"C:\proy";
    const ARCHIVOS: [&str; 17] = [
        r"C:\proy\src\main.rs",
        r"C:\proy\src",
        r"C:\proy\README.md",
        r"C:\proy\package.json",
        r"C:\proy\.env",
        r"C:\proy\.env.local",
        r"C:\proy\.github\workflows\ci.yml",
        r"C:\proy\Dockerfile",
        r"C:\proy\docs\informe final.pdf",
        r"C:\proy\copia (1).txt",
        r"C:\proy\año\niño.md",
        r"C:\proy\__init__.py",
        r"C:\otro\hermano.ts",
        r"C:\Mis cosas\foto de hoy.png",
        r"C:\Mis",
        r"C:\proy\[id]\page.tsx",
        r"C:\proy\a+b@2x.png",
    ];

    fn existe(p: &Path) -> bool {
        // Como Windows: los dispositivos existen en cualquier carpeta.
        let n = p.file_name().unwrap_or_default().to_string_lossy();
        n.eq_ignore_ascii_case("nul")
            || ARCHIVOS.iter().any(|a| {
                a.eq_ignore_ascii_case(&p.to_string_lossy())
                    || a.to_lowercase() == p.to_string_lossy().to_lowercase()
            })
    }

    fn hallar(s: &str) -> Vec<(String, String, Option<u32>, Option<u32>)> {
        Buscador::nuevo(Path::new(CWD), &existe)
            .en_texto(s)
            .into_iter()
            .map(|(r, x)| {
                (
                    s[r].to_owned(),
                    x.ruta.display().to_string(),
                    x.linea,
                    x.columna,
                )
            })
            .collect()
    }

    fn una(s: &str) -> (String, String, Option<u32>, Option<u32>) {
        let h = hallar(s);
        assert_eq!(h.len(), 1, "{s}: {h:?}");
        h[0].clone()
    }

    #[test]
    fn encuentra_rutas_en_frases_reales() {
        for (frase, visto, ruta) in [
            (
                "Edité src/main.rs para arreglarlo.",
                "src/main.rs",
                ARCHIVOS[0],
            ),
            (
                "Mira ./src/main.rs, por favor",
                "./src/main.rs",
                ARCHIVOS[0],
            ),
            (r"Está en src\main.rs.", r"src\main.rs", ARCHIVOS[0]),
            (
                "El punto de entrada (src/main.rs) cambió",
                "src/main.rs",
                ARCHIVOS[0],
            ),
            ("¿Abro README.md?", "README.md", ARCHIVOS[2]),
            (
                "Falta algo en package.json: el nombre",
                "package.json",
                ARCHIVOS[3],
            ),
            ("Copia .env a mano", ".env", ARCHIVOS[4]),
            ("y también .env.local…", ".env.local", ARCHIVOS[5]),
            (
                "falla .github/workflows/ci.yml",
                ".github/workflows/ci.yml",
                ARCHIVOS[6],
            ),
            ("El Dockerfile está bien", "Dockerfile", ARCHIVOS[7]),
            (
                "Creé \"docs/informe final.pdf\" hoy",
                "docs/informe final.pdf",
                ARCHIVOS[8],
            ),
            (
                "Creé «docs/informe final.pdf».",
                "docs/informe final.pdf",
                ARCHIVOS[8],
            ),
            ("en año/niño.md hay eñes", "año/niño.md", ARCHIVOS[10]),
            ("vacío: __init__.py", "__init__.py", ARCHIVOS[11]),
            ("ver ../otro/hermano.ts", "../otro/hermano.ts", ARCHIVOS[12]),
            (
                r"en C:\otro\hermano.ts hay",
                r"C:\otro\hermano.ts",
                ARCHIVOS[12],
            ),
            (
                "en /c/otro/hermano.ts hay",
                "/c/otro/hermano.ts",
                ARCHIVOS[12],
            ),
            (
                r"guardada en C:\Mis cosas\foto de hoy.png, listo",
                r"C:\Mis cosas\foto de hoy.png",
                ARCHIVOS[13],
            ),
            ("la página [id]/page.tsx no", "[id]/page.tsx", ""),
            ("el icono a+b@2x.png", "a+b@2x.png", ARCHIVOS[16]),
        ] {
            // Un corchete inicial se toma por puntuación: no se enlaza, pero
            // tampoco lleva a otro sitio.
            if ruta.is_empty() {
                assert!(hallar(frase).is_empty());
                continue;
            }
            let h = una(frase);
            assert_eq!(h.0, visto, "{frase}");
            assert_eq!(h.1.to_lowercase(), ruta.to_lowercase(), "{frase}");
            assert_eq!((h.2, h.3), (None, None), "{frase}");
        }
        assert_eq!(hallar("src/main.rs y README.md, o src/").len(), 3);
    }

    #[test]
    fn entiende_linea_y_columna() {
        for (frase, linea, columna) in [
            ("en src/main.rs:42 falla", Some(42), None),
            ("en src/main.rs:42:7: error", Some(42), Some(7)),
            ("(src/main.rs:42-50)", Some(42), None),
            ("src/main.rs#L42", Some(42), None),
            ("src/main.rs#L42-L50", Some(42), None),
            ("src/main.rs(42,7): error TS2322", Some(42), Some(7)),
            (r"at C:\proy\src\main.rs:42:7", Some(42), Some(7)),
        ] {
            let h = una(frase);
            assert!(h.1.ends_with("main.rs"), "{frase}: {h:?}");
            assert_eq!((h.2, h.3), (linea, columna), "{frase}");
        }
        let b = Buscador::nuevo(Path::new(CWD), &existe);
        let copia = b.entera("copia (1).txt").unwrap();
        assert_eq!(
            (copia.ruta.to_str(), copia.linea),
            (Some(ARCHIVOS[9]), None)
        );
    }

    #[test]
    fn no_confunde_lo_que_no_es_una_ruta() {
        // Aquí todo existe: lo que se rechaza es por su forma.
        let todo = |_: &Path| true;
        let b = Buscador::nuevo(Path::new(CWD), &todo);
        for frase in [
            "https://ejemplo.com/src/main.rs",
            "Mira https://github.com/a/b/blob/main/src/x.rs#L3 y dime",
            "http://localhost:3000/index.html",
            "ftp://servidor/a.txt",
            "abierto 24/7, 1/2 taza y 3/4",
            "el 27/12/2026 a las 10:30",
            "subió un 3.5% con la v1.0.2 y la 2.0",
            "usa /compact o /code-review",
            "responde GET /api/usuarios",
            "NUL y CON no son archivos",
            "redirige a /dev/null",
            "salida > NUL.txt",
            r"\\servidor\compartido\a.txt",
            "//servidor/compartido/a.txt",
            "src/**/*.ts",
            "¿a.rs|b.rs?",
            "C:sin-barra.txt",
            "archivo.txt:oculto",
            "hola. Adiós... y ya",
            "Son las 12:30:45",
            "- a, b; c!",
            ". .. ... / \\",
            "una palabra normal",
            "vale 10,5 €",
        ] {
            let h = b.en_texto(frase);
            assert!(h.is_empty(), "{frase}: {h:?}");
        }
    }

    #[test]
    fn lo_que_no_existe_no_se_enlaza() {
        for frase in [
            "Está hecho en Node.js y Vue.js",
            "elige entrada/salida y/o ambas",
            "npm run build && git commit",
            "llama a self.pestanas.len() o a foo.bar",
            "ejemplo.com y usuario@correo.com",
            "borré src/viejo.rs",
            "@types/node y @anthropic-ai/claude-agent-sdk",
            "tcp/ip, client/server",
            "p. ej. esto, etc.",
        ] {
            assert!(hallar(frase).is_empty(), "{frase}: {:?}", hallar(frase));
        }
        let b = Buscador::nuevo(Path::new(CWD), &existe);
        for comando in ["cat src/main.rs", "cargo test -p x", "src", "main"] {
            assert_eq!(b.entera(comando), None, "{comando}");
        }
        assert!(b.entera("src/").is_some());
    }

    #[test]
    fn los_enlaces_de_markdown_tambien() {
        let b = Buscador::nuevo(Path::new(CWD), &existe);
        let r = |s| b.enlace(s).map(|x| (x.ruta.display().to_string(), x.linea));
        assert_eq!(r("src/main.rs#L9"), Some((ARCHIVOS[0].into(), Some(9))));
        assert_eq!(
            r("docs/informe%20final.pdf"),
            Some((ARCHIVOS[8].into(), None))
        );
        assert_eq!(
            r("file:///C:/otro/hermano.ts"),
            Some((ARCHIVOS[12].into(), None))
        );
        assert_eq!(r("https://x.y/src/main.rs"), None);
        assert_eq!(r("file://servidor/src/main.rs"), None);
        assert_eq!(r("#seccion"), None);
    }

    #[test]
    fn un_mensaje_enorme_no_consulta_sin_fin() {
        let n = Cell::new(0);
        let cuenta = |_: &Path| {
            n.set(n.get() + 1);
            false
        };
        Buscador::nuevo(Path::new(CWD), &cuenta).en_texto(&"a/b.rs ".repeat(5000));
        assert_eq!(n.get(), CONSULTAS);
    }
}
