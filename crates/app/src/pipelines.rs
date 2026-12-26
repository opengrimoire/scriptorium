//! Not written yet.
use crate::store::Store;
use gpui::{Context, Entity, IntoElement, Render, Window, div};
/// The view.
pub struct PipelinesView {
    _store: Entity<Store>,
}
impl PipelinesView {
    pub fn new(store: Entity<Store>, _: &mut Context<Self>) -> Self {
        Self { _store: store }
    }
}
impl Render for PipelinesView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
