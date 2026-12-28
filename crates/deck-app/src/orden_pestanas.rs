//! Reordenar las pestañas: arrastrando, desde el menú o con el teclado.

use std::collections::HashMap;
use std::time::Instant;

use deck_store::EstadoDeck;
use gpui::{prelude::*, *};

use crate::app::Deck;
use crate::pestanas::{DURACION, suavizar};
use crate::tema::{Tema, fuente};

/// Lo que se arrastra: el id de la pestaña.
pub struct Arrastrada(pub String);

pub struct Fantasma {
    pub titulo: String,
    pub ancho: f32,
}

impl Render for Fantasma {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Tema>();
        div()
            .w(px(self.ancho))
            .h(px(32.))
            .flex()
            .items_center()
            .px(px(12.))
            .rounded(px(7.))
            .border_1()
            .border_color(t.acento)
            .bg(t.superficie)
            .shadow_md()
            .text_color(t.texto)
            .font_family(fuente::INTERFAZ)
            .text_size(px(13.))
            .child(div().min_w_0().truncate().child(self.titulo.clone()))
    }
}

/// Cuántos sitios de distancia le faltan a cada pestaña para llegar al suyo.
#[derive(Default)]
pub struct Desplazos(HashMap<String, (Instant, f32)>);

impl Desplazos {
    pub fn de(&self, id: &str) -> f32 {
        self.0.get(id).map_or(0., |(desde, sitios)| {
            sitios * (1. - suavizar(desde.elapsed().as_secs_f32() / DURACION))
        })
    }

    /// Olvida los que ya llegaron. `true` si queda alguno en marcha.
    pub fn avanzar(&mut self) -> bool {
        self.0
            .retain(|_, (desde, _)| desde.elapsed().as_secs_f32() < DURACION);
        !self.0.is_empty()
    }

    /// Las que estaban a medio camino siguen desde donde se veían.
    fn recolocar(&mut self, antes: &[String], ahora: &[String]) {
        let vistas: Vec<f32> = antes
            .iter()
            .enumerate()
            .map(|(i, id)| i as f32 + self.de(id))
            .collect();
        let inicio = Instant::now();
        self.0 = antes
            .iter()
            .zip(vistas)
            .filter_map(|(id, x)| {
                let falta = x - ahora.iter().position(|y| y == id)? as f32;
                (falta.abs() > 0.01).then(|| (id.clone(), (inicio, falta)))
            })
            .collect();
    }
}

/// Deja lo guardado en el orden de la barra.
fn ordenar(e: &mut EstadoDeck, ids: &[String]) {
    let sitio = |id: &String| ids.iter().position(|x| x == id).unwrap_or(usize::MAX);
    e.pestanas.sort_by_key(|p| sitio(&p.id));
    for w in &mut e.workspaces {
        w.pestanas.sort_by_key(sitio);
    }
    e.workspaces
        .sort_by_key(|w| w.pestanas.iter().map(sitio).min().unwrap_or(usize::MAX));
}

impl Deck {
    pub fn mover_pestana(&mut self, de: usize, a: usize, cx: &mut Context<Self>) {
        let total = self.pestanas.len();
        if de == a || de >= total || a >= total {
            return;
        }
        let ids = |d: &Self| -> Vec<String> { d.pestanas.iter().map(|p| p.id.clone()).collect() };
        let antes = ids(self);
        let p = self.pestanas.remove(de);
        self.pestanas.insert(a, p);
        let ahora = ids(self);
        self.activa = ahora
            .iter()
            .position(|id| *id == antes[self.activa])
            .unwrap_or(0);
        if !cx.reduce_motion() {
            self.desplazos.recolocar(&antes, &ahora);
        }
        self.guardar_orden();
        cx.notify();
    }

    pub fn guardar_orden(&mut self) {
        let ids: Vec<String> = self.pestanas.iter().map(|p| p.id.clone()).collect();
        self.persistir(|e| ordenar(e, &ids));
    }

    pub fn mover_activa(&mut self, n: i32, cx: &mut Context<Self>) {
        if let Some(a) = self.activa.checked_add_signed(n as isize) {
            self.mover_pestana(self.activa, a, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use deck_store::{PestanaGuardada, Workspace};

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn lo_guardado_sigue_el_orden_de_la_barra() {
        let mut e = EstadoDeck::default();
        for id in ["a", "b", "c", "ajena"] {
            e.pestanas.push(PestanaGuardada {
                id: id.into(),
                ..Default::default()
            });
            e.workspaces.push(Workspace {
                nombre: format!("w{id}"),
                pestanas: vec![id.into()],
                ..Default::default()
            });
        }
        ordenar(&mut e, &ids(&["c", "a", "b"]));
        let p: Vec<_> = e.pestanas.iter().map(|p| p.id.as_str()).collect();
        let w: Vec<_> = e.workspaces.iter().map(|w| w.nombre.as_str()).collect();
        assert_eq!(p, ["c", "a", "b", "ajena"]);
        assert_eq!(w, ["wc", "wa", "wb", "wajena"]);
    }

    #[test]
    fn las_demas_parten_de_donde_estaban() {
        let mut d = Desplazos::default();
        d.recolocar(&ids(&["a", "b", "c"]), &ids(&["b", "c", "a"]));
        assert!(d.de("a") < -1.5 && d.de("b") > 0.5 && d.de("c") > 0.5);
        assert_eq!(d.de("otra"), 0.);
        assert!(d.avanzar());
    }
}
