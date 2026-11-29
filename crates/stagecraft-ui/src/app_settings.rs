//! Settings (StageCraft > Settings…, ⌘,): the app's own preferences, saved per user, next to
//! the document's Project Settings (⌥⌘,, `settings.rs`): appearance, the tool palette, the
//! launch offer of the tutorial, the recent files and the folder of user catalogues.
//! `ui.app_settings` opens and closes it. Help > Keyboard Shortcuts (`ui.shortcuts`) lists
//! every command with a key, from `command_meta::META`.

use egui::{RichText, Ui};
use serde_json::json;

use crate::app::Studio;
use crate::command_meta::{Group, META};
use crate::i18n::{t, tf};
use crate::onboarding::TutorialOffer;
use crate::settings::{escape, floating};
use crate::state::{ThemePref, ToolColumns};
use crate::theme;
use crate::widgets::{self, button};

/// Where user catalogues (truss profiles, platform systems, supports) are read from.
pub fn catalogue_dir() -> std::path::PathBuf {
    stagecraft_control::discovery::base_dir().join("catalog")
}

pub fn show(ctx: &egui::Context, s: &mut Studio) {
    if !s.ui.app_settings {
        return;
    }
    let open = floating(ctx, "app_settings", t("prefs.title"), "settings-2", "Settings", 380.0, |ui| body(ui, s));
    if !open || (escape(ctx) && !s.ui.palette.open) {
        s.ui.app_settings = false;
    }
}

fn body(ui: &mut Ui, s: &mut Studio) {
    let c = theme::of(ui);
    widgets::section(ui, t("prefs.appearance"));
    egui::Grid::new("prefs_appearance").num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
        widgets::prop_label(ui, t("menu.theme"));
        let themes =
            [(ThemePref::System, "theme.system"), (ThemePref::Light, "theme.light"), (ThemePref::Dark, "theme.dark")];
        let current = themes.iter().find(|(th, _)| *th == s.ui.theme).map_or("theme.system", |(_, k)| k);
        let r =
            widgets::combo_w(ui.available_width() - 8.0, "prefs_theme").selected_text(t(current)).show_ui(ui, |ui| {
                for (th, key) in themes {
                    if ui.selectable_label(s.ui.theme == th, t(key)).clicked() {
                        let _ = s.run("ui.set_theme", json!({ "theme": th }));
                    }
                }
            });
        widgets::name(&r.response, egui::Role::ComboBox, "Settings theme");
        ui.end_row();

        widgets::prop_label(ui, t("prefs.tool_columns"));
        let columns = [
            (ToolColumns::Auto, "cmd.tool_columns.auto"),
            (ToolColumns::Two, "cmd.tool_columns.two"),
            (ToolColumns::One, "cmd.tool_columns.one"),
        ];
        let current = columns.iter().find(|(col, _)| *col == s.ui.tool_columns).map_or(columns[0].1, |(_, k)| k);
        let r =
            widgets::combo_w(ui.available_width() - 8.0, "prefs_columns").selected_text(t(current)).show_ui(ui, |ui| {
                for (col, key) in columns {
                    if ui.selectable_label(s.ui.tool_columns == col, t(key)).clicked() {
                        let _ = s.run("ui.tool_columns", json!({ "columns": col }));
                    }
                }
            });
        widgets::name(&r.response, egui::Role::ComboBox, "Settings tool palette");
        ui.end_row();
    });

    widgets::section(ui, t("prefs.launch"));
    let mut offer = s.prefs.get().onboarding.tutorial != TutorialOffer::Never;
    let r = ui.checkbox(&mut offer, t("prefs.offer_tutorial"));
    widgets::name(&r, egui::Role::CheckBox, "Settings offer tutorial");
    if r.changed() {
        let answer = if offer { TutorialOffer::Ask } else { TutorialOffer::Never };
        s.prefs.update(|p| p.onboarding.tutorial = answer);
    }

    widgets::section(ui, t("prefs.files"));
    ui.horizontal(|ui| {
        let n = s.ui.recent_files.len();
        ui.label(RichText::new(tf("prefs.recent_count", &[("n", &n)])).color(c.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if n > 0 && button(ui, t("menu.clear_recent"), "Settings clear recent files").clicked() {
                let _ = s.run("ui.clear_recent", json!({}));
            }
        });
    });
    let dir = catalogue_dir();
    ui.label(RichText::new(t("prefs.catalogues")).color(c.text));
    ui.horizontal(|ui| {
        ui.label(RichText::new(dir.display().to_string()).small().color(c.text2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if button(ui, t("prefs.show_folder"), "Settings show catalogue folder").clicked()
                && let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| reveal(&dir))
            {
                s.ui.error(e.to_string());
            }
        });
    });
}

/// Open a folder in the Finder (Explorer, the file manager).
fn reveal(dir: &std::path::Path) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener).arg(dir).spawn().map(drop)
}

/// The keys of every command that has one, by group: (group, [(title, key)]).
pub fn shortcut_list() -> Vec<(Group, Vec<(&'static str, &'static str)>)> {
    Group::ALL
        .iter()
        .map(|&g| {
            let mut rows: Vec<(&'static str, &'static str)> =
                META.iter().filter(|m| m.group == g).filter_map(|m| m.shortcut.map(|k| (m.title(), k))).collect();
            rows.dedup();
            (g, rows)
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

pub fn show_shortcuts(ctx: &egui::Context, s: &mut Studio) {
    if !s.ui.shortcuts_window {
        return;
    }
    let open = floating(ctx, "shortcuts", t("shortcuts.title"), "terminal", "Keyboard Shortcuts", 360.0, |ui| {
        let c = theme::of(ui);
        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            for (group, rows) in shortcut_list() {
                widgets::section(ui, group.title());
                egui::Grid::new(("shortcuts", group.key())).num_columns(2).spacing([12.0, 3.0]).show(ui, |ui| {
                    for (title, key) in rows {
                        ui.label(RichText::new(title).color(c.text));
                        ui.label(RichText::new(key).font(theme::body()).color(c.text2));
                        ui.end_row();
                    }
                });
            }
        });
    });
    if !open || (escape(ctx) && !s.ui.palette.open) {
        s.ui.shortcuts_window = false;
    }
}
