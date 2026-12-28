//! Agentes que terminaron hace rato: se apartan de las vistas para que no
//! tapen a los que importan ahora.

use std::collections::HashSet;

use deck_core::{Actividad, Agente, PRINCIPAL};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

use crate::app::{Deck, Menu, Pestana, ahora_ms};
use crate::componentes::*;
use crate::presentacion as pr;
use crate::tema::{Tema, radio};

/// Horas que se pueden elegir; 0 es no ocultar ninguno.
const UMBRALES: [u64; 5] = [1, 2, 3, 6, 0];
const POR_DEFECTO: u64 = 2;
pub const AJUSTE: &str = "ocultar_agentes_h";

pub fn umbral_guardado(ajustes: &Value) -> u64 {
    ajustes
        .get(AJUSTE)
        .and_then(Value::as_u64)
        .filter(|h| UMBRALES.contains(h))
        .unwrap_or(POR_DEFECTO)
}

pub fn nombre_umbral(horas: u64) -> String {
    match horas {
        0 => "Mostrar todos".into(),
        h => format!("{h} h"),
    }
}

/// Un transcript sin horas deja ceros, que no son un final.
fn fin(a: &Actividad, g: &Agente) -> Option<u64> {
    g.fin_ms.filter(|ms| *ms > 0).or_else(|| {
        a.llamadas(&g.id)
            .map(|c| c.fin_ms.unwrap_or(c.inicio_ms))
            .max()
            .filter(|ms| *ms > 0)
    })
}

/// Los terminados hace más de `horas`. Quien tiene un descendiente a la vista
/// se queda: sin él, el árbol no se entendería.
pub fn antiguos(a: &Actividad, ahora: u64, horas: u64) -> HashSet<String> {
    if horas == 0 {
        return HashSet::new();
    }
    let limite = ahora.saturating_sub(horas * 3_600_000);
    let mut fuera: HashSet<String> = a
        .agentes
        .iter()
        .filter(|g| g.id != PRINCIPAL && !pr::vivo(g))
        .filter(|g| fin(a, g).is_some_and(|ms| ms < limite))
        .map(|g| g.id.clone())
        .collect();
    for g in &a.agentes {
        if fuera.contains(&g.id) {
            continue;
        }
        let mut padre = g.padre.as_deref();
        while let Some(id) = padre {
            fuera.remove(id);
            padre = a.agente(id).and_then(|x| x.padre.as_deref());
        }
    }
    fuera
}

impl Deck {
    /// Los que no se enseñan ahora mismo en esa pestaña.
    pub fn agentes_fuera(&self, p: &Pestana, a: &Actividad) -> HashSet<String> {
        if p.ver_antiguos {
            return HashSet::new();
        }
        antiguos(a, ahora_ms(), self.horas_antiguos)
    }

    pub fn linea_antiguos(
        &self,
        p: &Pestana,
        a: &Actividad,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let n = antiguos(a, ahora_ms(), self.horas_antiguos).len();
        self.aviso_antiguos(n, p.ver_antiguos, t, cx, |d| {
            if let Some(p) = d.actual_mut() {
                p.ver_antiguos = !p.ver_antiguos;
            }
        })
    }

    pub fn aviso_antiguos(
        &self,
        n: usize,
        viendo: bool,
        t: &Tema,
        cx: &mut Context<Self>,
        alternar: impl Fn(&mut Deck) + 'static,
    ) -> Option<Div> {
        if n == 0 {
            return None;
        }
        let acento = t.acento;
        let enlace = |id: &'static str, texto: String| {
            div()
                .id(id)
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.texto)
                .cursor_pointer()
                .hover(move |s| s.text_color(acento))
                .child(texto)
        };
        let que = pr::plural(n, "agente terminado", "agentes terminados");
        let que = match (viendo, n) {
            (true, _) => que,
            (false, 1) => format!("{que} oculto"),
            (false, _) => format!("{que} ocultos"),
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(t.texto_2)
                .child(que)
                .child("·")
                .child(
                    enlace(
                        "ver-antiguos",
                        if viendo { "Ocultar" } else { "Ver" }.into(),
                    )
                    .on_click(cx.listener(move |d, _, _, cx| {
                        alternar(d);
                        cx.notify();
                    })),
                )
                .child("·")
                .child(
                    enlace(
                        "umbral-antiguos",
                        format!("más de {}", nombre_umbral(self.horas_antiguos)),
                    )
                    .tooltip(pista_de("Cambiar a partir de cuándo se ocultan"))
                    .on_click(cx.listener(|d, e: &ClickEvent, _, cx| {
                        d.menu = Some(Menu::Umbral(e.position()));
                        cx.notify();
                    })),
                ),
        )
    }

    pub fn menu_umbral(&self, t: &Tema, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Menu::Umbral(en)) = self.menu else {
            return None;
        };
        let hover = t.hover;
        let menu = div()
            .occlude()
            .w(px(250.))
            .p(px(4.))
            .rounded(radio::TARJETA)
            .border_1()
            .border_color(t.borde_fuerte)
            .bg(t.superficie)
            .shadow_lg()
            .child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .text_size(px(12.))
                    .text_color(t.texto_2)
                    .child("Ocultar los terminados hace más de"),
            )
            .children(UMBRALES.iter().enumerate().map(|(i, h)| {
                let h = *h;
                div()
                    .id(("umbral", i))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .px(px(10.))
                    .rounded(radio::CONTROL)
                    .cursor_pointer()
                    .when(h == self.horas_antiguos, |d| d.bg(t.acento_suave))
                    .hover(move |s| s.bg(hover))
                    .child(nombre_umbral(h))
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.menu = None;
                        d.horas_antiguos = h;
                        d.ajustar(AJUSTE, json!(h));
                        cx.notify();
                    }))
            }));
        Some(
            deferred(anchored().position(en).snap_to_window().child(menu))
                .with_priority(2)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_protocol::parsear_linea;
    use core::prelude::v1::test;

    const H: u64 = 3_600_000;

    fn lanzar(a: &mut Actividad, id: &str, padre: Option<&str>, ms: u64) {
        let m = json!({"type":"assistant","parent_tool_use_id":padre,"session_id":"s","uuid":id,
            "message":{"id":id,"type":"message","role":"assistant","model":"m","content":[
                {"type":"tool_use","id":id,"name":"Agent","input":{"description":id}}]}});
        a.aplicar(&parsear_linea(&m.to_string()).unwrap(), ms);
    }

    fn terminar(a: &mut Actividad, id: &str, padre: Option<&str>, ms: u64) {
        let m = json!({"type":"user","parent_tool_use_id":padre,"session_id":"s","uuid":"u",
            "message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":id,"content":"ok"}]}});
        a.aplicar(&parsear_linea(&m.to_string()).unwrap(), ms);
    }

    fn ids(h: HashSet<String>) -> Vec<String> {
        let mut v: Vec<_> = h.into_iter().collect();
        v.sort();
        v
    }

    #[test]
    fn solo_se_ocultan_los_que_terminaron_antes_del_umbral() {
        let mut a = Actividad::new();
        // Empezaron a la vez: cuenta cuándo acabaron, no cuándo empezaron.
        for id in ["viejo", "reciente", "vivo"] {
            lanzar(&mut a, id, None, H);
        }
        terminar(&mut a, "viejo", None, 7 * H);
        terminar(&mut a, "reciente", None, 9 * H);
        assert_eq!(ids(antiguos(&a, 10 * H, 2)), ["viejo"]);
        assert_eq!(ids(antiguos(&a, 12 * H, 2)), ["reciente", "viejo"]);
        assert!(antiguos(&a, 10 * H, 6).is_empty());
        assert!(antiguos(&a, 99 * H, 0).is_empty());
    }

    #[test]
    fn el_padre_de_uno_visible_se_queda() {
        let mut a = Actividad::new();
        lanzar(&mut a, "padre", None, H);
        lanzar(&mut a, "hijo", Some("padre"), H);
        terminar(&mut a, "padre", None, 2 * H);
        assert!(antiguos(&a, 10 * H, 2).is_empty());
        terminar(&mut a, "hijo", Some("padre"), 3 * H);
        assert_eq!(ids(antiguos(&a, 10 * H, 2)), ["hijo", "padre"]);
    }

    #[test]
    fn un_umbral_raro_vuelve_al_de_siempre() {
        assert_eq!(umbral_guardado(&json!({})), 2);
        assert_eq!(umbral_guardado(&json!({ AJUSTE: 0 })), 0);
        assert_eq!(umbral_guardado(&json!({ AJUSTE: 5 })), 2);
    }
}
