//! Lo que el usuario elige en la interfaz y vuelve al reiniciar: los ajustes
//! globales y la disposición de cada pestaña.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::app::{CHAT_DEFECTO, CHAT_MAX, CHAT_MIN, Vista};

pub const TEMA: &str = "tema";
pub const ANCHO_CHAT: &str = "ancho_chat";
pub const ULTIMAS: &str = "ultimas";
pub const SOLO_CHAT: &str = "solo_chat";
pub const BANDEJA: &str = "bandeja";
pub const CENTRO_POR_PROYECTO: &str = "centro_por_proyecto";
pub const CONSOLA_ALTA: &str = "consola_alta";

pub const ZOOM_MIN: f32 = 0.5;
pub const ZOOM_MAX: f32 = 1.5;

#[derive(Debug, PartialEq)]
pub struct Preferencias {
    pub oscuro: bool,
    pub ancho_chat: f32,
    pub ultimas: usize,
    pub solo_chat_nuevas: bool,
    pub bandeja: bool,
    pub centro_por_proyecto: bool,
    pub consola_alta: bool,
    pub horas_antiguos: u64,
}

impl Preferencias {
    pub fn leer(ajustes: &Value) -> Self {
        let si = |clave: &str| ajustes.get(clave).and_then(Value::as_bool) == Some(true);
        Preferencias {
            oscuro: ajustes.get(TEMA).and_then(Value::as_str) == Some("oscuro"),
            ancho_chat: ajustes
                .get(ANCHO_CHAT)
                .and_then(Value::as_f64)
                .map_or(CHAT_DEFECTO, |v| v as f32)
                .clamp(CHAT_MIN, CHAT_MAX),
            ultimas: match ajustes.get(ULTIMAS).and_then(Value::as_u64) {
                Some(n @ (3 | 5 | 8)) => n as usize,
                _ => 5,
            },
            solo_chat_nuevas: si(SOLO_CHAT),
            bandeja: si(BANDEJA),
            centro_por_proyecto: si(CENTRO_POR_PROYECTO),
            consola_alta: si(CONSOLA_ALTA),
            horas_antiguos: crate::antiguos::umbral_guardado(ajustes),
        }
    }
}

/// Cómo dejó el usuario una pestaña; va en la `disposicion` de su workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct Disposicion {
    pub vista: Vista,
    pub solo_chat: bool,
    pub zoom: f32,
    pub documentos: Vec<PathBuf>,
    /// El que se estaba viendo.
    pub documento: Option<usize>,
}

impl Default for Disposicion {
    fn default() -> Self {
        Disposicion {
            vista: Vista::Flujo,
            solo_chat: false,
            zoom: 1.,
            documentos: Vec::new(),
            documento: None,
        }
    }
}

impl Disposicion {
    /// Los documentos que ya no existen se descartan sin decir nada.
    pub fn leer(v: &Value) -> Self {
        let guardados = v.get("documentos").and_then(Value::as_array);
        let activo = v.get("documento").and_then(Value::as_u64);
        let mut documentos = Vec::new();
        let mut documento = None;
        for (i, r) in guardados.into_iter().flatten().enumerate() {
            let Some(r) = r.as_str().map(PathBuf::from).filter(|r| r.is_file()) else {
                continue;
            };
            if activo == Some(i as u64) {
                documento = Some(documentos.len());
            }
            documentos.push(r);
        }
        Disposicion {
            documentos,
            documento,
            vista: Vista::desde(v.get("vista").and_then(Value::as_str)),
            solo_chat: v.get("solo_chat").and_then(Value::as_bool) == Some(true),
            zoom: v
                .get("zoom")
                .and_then(Value::as_f64)
                .map_or(1., |z| z as f32)
                .clamp(ZOOM_MIN, ZOOM_MAX),
        }
    }

    /// `consolas` en `None`: todavía no se han abierto en esta ejecución, y
    /// las guardadas siguen valiendo.
    pub fn escribir(&self, v: &mut Value, consolas: Option<Vec<String>>) {
        let consolas = consolas
            .map(Value::from)
            .or_else(|| v.get("consolas").cloned())
            .unwrap_or_else(|| json!([]));
        *v = json!({
            "vista": self.vista.clave(),
            "solo_chat": self.solo_chat,
            "zoom": (self.zoom as f64 * 10.).round() / 10.,
            "consolas": consolas,
            "documentos": self.documentos,
            "documento": self.documento,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_protocol::ModoPermisos;
    use core::prelude::v1::test;
    use deck_store::{PestanaGuardada, Store, Workspace};
    use std::path::Path;

    #[test]
    fn todo_lo_elegido_vuelve_al_reiniciar() {
        let dir = std::env::temp_dir().join(format!("deck-elegido-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cwd = Path::new(r"C:\Demo\Tienda");
        let elegida = Disposicion {
            vista: Vista::Detalle,
            solo_chat: true,
            zoom: 0.7,
            ..Default::default()
        };

        let store = Store::en(&dir).unwrap();
        let mut e = store.cargar().unwrap().estado;
        let g = PestanaGuardada {
            id: "a".into(),
            titulo: "Mi nombre".into(),
            titulo_manual: true,
            cwd: cwd.into(),
            modelo: Some("opus".into()),
            modelo_respaldo: Some("haiku".into()),
            modo_permisos: Some(ModoPermisos::BypassPermissions.como_str().into()),
            auto_total_confirmado: true,
            ..Default::default()
        };
        let mut w = Workspace {
            nombre: "tienda".into(),
            pestanas: vec!["a".into()],
            ..Default::default()
        };
        elegida.escribir(&mut w.disposicion, None);
        e.pestanas = vec![
            PestanaGuardada {
                id: "z".into(),
                ..Default::default()
            },
            g,
        ];
        e.workspaces.push(w);
        let p = e.prefs_mut(cwd);
        p.usa_config_global = false;
        p.autocompactar = Some(0.6);
        e.ajustes = json!({
            TEMA: "oscuro", ANCHO_CHAT: 500.0, ULTIMAS: 8, SOLO_CHAT: true, BANDEJA: true,
            CENTRO_POR_PROYECTO: true, CONSOLA_ALTA: true, crate::antiguos::AJUSTE: 6,
        });
        store.guardar(&e).unwrap();

        let r = Store::en(&dir).unwrap().cargar().unwrap().estado;
        assert_eq!(r.pestanas, e.pestanas);
        assert_eq!(Disposicion::leer(&r.workspaces[0].disposicion), elegida);
        assert_eq!(r.prefs(cwd), e.prefs(cwd));
        assert_eq!(
            Preferencias::leer(&r.ajustes),
            Preferencias {
                oscuro: true,
                ancho_chat: 500.,
                ultimas: 8,
                solo_chat_nuevas: true,
                bandeja: true,
                centro_por_proyecto: true,
                consola_alta: true,
                horas_antiguos: 6,
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cada_vista_se_reconoce_al_volver() {
        for vista in [Vista::Flujo, Vista::Global, Vista::Detalle, Vista::Amplio] {
            let d = Disposicion {
                vista,
                ..Default::default()
            };
            let mut v = Value::Null;
            d.escribir(&mut v, None);
            assert_eq!(Disposicion::leer(&v), d);
        }
        assert_eq!(Disposicion::leer(&Value::Null), Disposicion::default());
    }

    #[test]
    fn los_documentos_abiertos_vuelven_y_los_borrados_se_descartan() {
        let dir = std::env::temp_dir().join(format!("deck-docs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rutas = ["a.md", "b.txt", "c.md"].map(|n| dir.join(n));
        for r in &rutas {
            std::fs::write(r, "x").unwrap();
        }
        let d = Disposicion {
            documentos: rutas.to_vec(),
            documento: Some(2),
            ..Default::default()
        };
        let mut v = Value::Null;
        d.escribir(&mut v, None);
        let v: Value = serde_json::from_str(&v.to_string()).unwrap();
        assert_eq!(Disposicion::leer(&v), d);

        std::fs::remove_file(&rutas[0]).unwrap();
        let r = Disposicion::leer(&v);
        assert_eq!(r.documentos, rutas[1..]);
        assert_eq!(r.documento, Some(1));
        // Si falta el que se veía, se vuelve a la vista de agentes.
        std::fs::remove_file(&rutas[2]).unwrap();
        let r = Disposicion::leer(&v);
        assert_eq!((r.documentos.len(), r.documento), (1, None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cambiar_de_vista_no_olvida_las_consolas_sin_abrir() {
        let mut v = json!({ "consolas": ["c1", "c2"] });
        Disposicion::default().escribir(&mut v, None);
        assert_eq!(v["consolas"], json!(["c1", "c2"]));
        Disposicion::default().escribir(&mut v, Some(Vec::new()));
        assert_eq!(v["consolas"], json!([]));
    }
}
