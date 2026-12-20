//! Typed library payloads. Register drag on the existing response so a click
//! keeps its normal action and a drop outside the plan creates nothing.
use egui::{Response, Sense};

pub(crate) enum Item {
    Array(&'static str),
    Prop(&'static str),
    Assembly(String),
    Truss(String),
    Fixture(String),
}

pub(crate) fn source(r: &Response, item: Item) {
    r.interact(Sense::drag()).dnd_set_drag_payload(item);
}
