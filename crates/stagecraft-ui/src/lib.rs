//! StageCraft's GUI.
//!
//! [`Studio`] holds the engine and the UI state and draws the window into any
//! `egui::Ui`, so `egui_kittest` drives every screen headlessly. [`run`] opens the
//! native window with a control server in GUI mode.
//!
//! The GUI never changes the document itself: every edit is a core command through
//! [`Studio::run`]. UI state has its own small registry of `ui.*` commands
//! ([`commands`]), which the control server answers next to the core one.

pub mod app;
pub mod app_settings;
mod array_editor;
mod beamcraft;
pub mod canvas;
pub mod chrome;
pub mod command_meta;
pub mod commands;
pub mod demo;
mod designs;
mod dialog_ui;
pub mod dialogs;
pub mod dock;
mod fixturecraft;
pub mod framework;
pub mod fuzzy;
pub mod hud;
pub mod i18n;
pub mod icons;
pub mod inspector;
pub mod lengths;
pub mod library;
mod library_drag;
pub mod listview;
pub use craft_desktop as macos;
pub mod menu;
pub mod onboarding;
pub mod palette;
pub mod panels;
pub mod recovery;
mod rigging;
pub mod schema_form;
pub mod settings;
pub mod sheets;
pub mod sketch_ui;
pub mod state;
pub mod table;
pub mod theme;
mod thumbnail;
pub mod tools;
pub mod toolsets;
pub mod tutorial;
pub mod view3d;
pub mod widgets;
pub mod zoom;

pub use app::{StageApp, Studio, run};
pub use state::{ThemePref, Tool, UiState, View};
