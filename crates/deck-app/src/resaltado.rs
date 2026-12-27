//! Colores para los bloques de código. No interpreta el lenguaje: distingue
//! comentarios, cadenas, números y palabras clave, que es lo que ayuda a leer.

use std::ops::Range;

use crate::tema::codigo;

const PALABRAS: &[&str] = &[
    "abstract",
    "and",
    "as",
    "async",
    "await",
    "begin",
    "bool",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "create",
    "def",
    "default",
    "del",
    "delete",
    "do",
    "done",
    "drop",
    "echo",
    "elif",
    "else",
    "end",
    "enum",
    "esac",
    "except",
    "export",
    "extends",
    "false",
    "fi",
    "finally",
    "fn",
    "for",
    "foreach",
    "from",
    "func",
    "function",
    "group",
    "if",
    "impl",
    "implements",
    "import",
    "in",
    "insert",
    "interface",
    "into",
    "is",
    "join",
    "lambda",
    "let",
    "limit",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "namespace",
    "new",
    "nil",
    "none",
    "not",
    "null",
    "on",
    "or",
    "order",
    "package",
    "param",
    "pass",
    "private",
    "protected",
    "pub",
    "public",
    "raise",
    "readonly",
    "ref",
    "return",
    "select",
    "self",
    "set",
    "static",
    "struct",
    "super",
    "switch",
    "then",
    "this",
    "throw",
    "trait",
    "true",
    "try",
    "type",
    "undefined",
    "union",
    "unsafe",
    "update",
    "use",
    "using",
    "values",
    "var",
    "void",
    "where",
    "while",
    "with",
    "yield",
];

struct Reglas {
    almohadilla: bool,
    barras: bool,
    guiones: bool,
    shell: bool,
    /// Las palabras clave se comparan sin mayúsculas.
    sql: bool,
    palabras: bool,
}

fn reglas(lenguaje: &str) -> Reglas {
    let l = lenguaje.to_lowercase();
    let es = |v: &[&str]| v.contains(&l.as_str());
    let shell = es(&[
        "sh",
        "bash",
        "zsh",
        "shell",
        "console",
        "powershell",
        "ps1",
        "pwsh",
        "bat",
        "cmd",
    ]);
    let sql = es(&["sql", "psql", "postgresql", "mysql", "plsql"]);
    Reglas {
        almohadilla: shell
            || es(&[
                "py",
                "python",
                "rb",
                "ruby",
                "yaml",
                "yml",
                "toml",
                "ini",
                "dockerfile",
                "makefile",
                "r",
                "elixir",
                "ex",
                "env",
                "conf",
            ]),
        barras: es(&[
            "rs",
            "rust",
            "js",
            "jsx",
            "ts",
            "tsx",
            "javascript",
            "typescript",
            "java",
            "kt",
            "kotlin",
            "go",
            "c",
            "h",
            "cpp",
            "c++",
            "cs",
            "csharp",
            "swift",
            "php",
            "scala",
            "dart",
            "scss",
            "css",
            "jsonc",
            "json5",
            "proto",
            "groovy",
        ]),
        guiones: sql || es(&["lua", "haskell", "hs"]),
        shell,
        sql,
        palabras: !es(&[
            "", "text", "txt", "texto", "md", "markdown", "log", "output", "html", "xml",
        ]),
    }
}

/// Tramos con color, ordenados y sin solape.
pub fn tramos(lenguaje: &str, s: &str) -> Vec<(Range<usize>, u32)> {
    if lenguaje.eq_ignore_ascii_case("diff") || lenguaje.eq_ignore_ascii_case("patch") {
        return tramos_diff(s);
    }
    let r = reglas(lenguaje);
    let sin_lenguaje = !r.palabras;
    if sin_lenguaje && !matches!(lenguaje, "html" | "xml") {
        return Vec::new();
    }
    let rust = matches!(lenguaje, "rs" | "rust");
    let b = s.as_bytes();
    let mut v = Vec::new();
    let mut i = 0;
    let mut inicio_de_orden = true;
    while i < b.len() {
        let c = b[i];
        let resto = &s[i..];
        let fin_linea = || resto.find('\n').map_or(b.len(), |n| i + n);
        let antes_blanco = i == 0 || b[i - 1].is_ascii_whitespace();
        let comentario = (r.almohadilla && c == b'#' && antes_blanco)
            || (r.barras && resto.starts_with("//"))
            || (r.guiones && resto.starts_with("--"));
        if comentario {
            let f = fin_linea();
            v.push((i..f, codigo::TEXTO_2));
            i = f;
        } else if (r.barras || r.sql) && resto.starts_with("/*") {
            let f = resto.find("*/").map_or(b.len(), |n| i + n + 2);
            v.push((i..f, codigo::TEXTO_2));
            i = f;
        } else if matches!(c, b'"' | b'\'' | b'`') {
            let f = if rust && c == b'\'' {
                fin_caracter(s, i)
            } else {
                fin_cadena(b, i)
            };
            // Una comilla suelta (un tiempo de vida, un apóstrofo) no abre nada.
            match f {
                Some(f) => {
                    v.push((i..f, codigo::VERDE));
                    i = f;
                }
                None => i += 1,
            }
            inicio_de_orden = false;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let f = b[i..]
                .iter()
                .position(|x| !(x.is_ascii_alphanumeric() || *x == b'_' || (*x == b'-' && r.shell)))
                .map_or(b.len(), |n| i + n);
            let palabra = &s[i..f];
            let clave = if r.sql {
                PALABRAS.contains(&palabra.to_lowercase().as_str())
            } else {
                PALABRAS.contains(&palabra) || matches!(palabra, "True" | "False" | "None" | "Self")
            };
            if r.shell && inicio_de_orden {
                v.push((i..f, codigo::ACENTO));
            } else if r.palabras && clave && !r.shell {
                v.push((i..f, codigo::AZUL));
            }
            inicio_de_orden = false;
            i = f;
        } else if c.is_ascii_digit() && !sin_lenguaje {
            let f = b[i..]
                .iter()
                .position(|x| !(x.is_ascii_alphanumeric() || matches!(x, b'.' | b'_')))
                .map_or(b.len(), |n| i + n);
            v.push((i..f, codigo::AMBAR));
            inicio_de_orden = false;
            i = f;
        } else {
            if matches!(c, b'\n' | b'|' | b';' | b'&') {
                inicio_de_orden = true;
            } else if !c.is_ascii_whitespace() && c != b'$' {
                inicio_de_orden = false;
            }
            i += resto.chars().next().map_or(1, char::len_utf8);
        }
    }
    v
}

/// Final de la cadena que abre en `i`; `None` si no se cierra en su línea.
fn fin_cadena(b: &[u8], i: usize) -> Option<usize> {
    let comilla = b[i];
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 1,
            b'\n' if comilla != b'`' => return None,
            c if c == comilla => return Some(j + 1),
            _ => {}
        }
        j += 1;
    }
    None
}

/// En Rust `'` abre un carácter o un tiempo de vida.
fn fin_caracter(s: &str, i: usize) -> Option<usize> {
    let mut c = s[i + 1..].char_indices();
    let (_, primero) = c.next()?;
    if primero == '\\' {
        return fin_cadena(s.as_bytes(), i);
    }
    c.next()
        .filter(|(_, x)| *x == '\'')
        .map(|(n, _)| i + 1 + n + 1)
}

fn tramos_diff(s: &str) -> Vec<(Range<usize>, u32)> {
    let mut ini = 0;
    let mut v = Vec::new();
    for l in s.split_inclusive('\n') {
        let r = ini..ini + l.trim_end().len();
        ini += l.len();
        let color = match l.as_bytes().first() {
            _ if l.starts_with("@@") => codigo::AZUL,
            _ if l.starts_with("+++") || l.starts_with("---") => codigo::TEXTO_2,
            Some(b'+') => codigo::VERDE,
            Some(b'-') => codigo::ROJO,
            _ => continue,
        };
        v.push((r, color));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pintado<'a>(l: &str, s: &'a str) -> Vec<(&'a str, u32)> {
        tramos(l, s).into_iter().map(|(r, c)| (&s[r], c)).collect()
    }

    #[test]
    fn rust_con_tiempos_de_vida_y_tildes() {
        let s = "fn á<'a>(x: &'a str) -> u8 { 12 } // año";
        assert_eq!(
            pintado("rust", s),
            [
                ("fn", codigo::AZUL),
                ("12", codigo::AMBAR),
                ("// año", codigo::TEXTO_2)
            ]
        );
    }

    #[test]
    fn en_la_consola_resalta_cada_orden() {
        assert_eq!(
            pintado("bash", "cargo test && git push # ya"),
            [
                ("cargo", codigo::ACENTO),
                ("git", codigo::ACENTO),
                ("# ya", codigo::TEXTO_2)
            ]
        );
    }

    #[test]
    fn sin_lenguaje_no_se_colorea() {
        assert!(tramos("", "if 1 // x").is_empty());
        assert_eq!(pintado("diff", "+a\n b\n-c").len(), 2);
    }
}
