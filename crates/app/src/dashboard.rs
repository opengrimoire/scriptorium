//! Not written yet.
use crate::store::Store;
use gpui::{Context, Entity, IntoElement, Render, Window, div};
/// The view.
pub struct DashboardView {
    _store: Entity<Store>,
}
impl DashboardView {
    pub fn new(store: Entity<Store>, _: &mut Context<Self>) -> Self {
        Self { _store: store }
    }
}
impl Render for DashboardView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
