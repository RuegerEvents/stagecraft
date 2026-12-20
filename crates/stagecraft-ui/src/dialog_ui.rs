//! Shared chrome for StageCraft editors and confirmation sheets.
//! Editors apply changes live. A modal's close button always means Cancel.
use crate::{i18n::t, theme, widgets};
use egui::{RichText, Ui, vec2};

pub fn frame(ctx: &egui::Context) -> egui::Frame {
    let c = theme::tokens(ctx.theme() == egui::Theme::Dark);
    egui::Frame::NONE
        .fill(c.pal_bg)
        .stroke(egui::Stroke::new(1.0, c.pal_border))
        .corner_radius(10.)
        .inner_margin(egui::Margin::same(16))
        .shadow(egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: c.shadow })
}

/// Reserve the close target before laying out a potentially long document name.
pub fn header(ui: &mut Ui, title: &str, icon: &'static str, close_name: &str) -> bool {
    let c = theme::of(ui);
    let mut close = false;
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(16., 16.), egui::Sense::hover());
        crate::icons::paint(ui, r, icon, 16., c.accent);
        ui.add_space(2.);
        let width = (ui.available_width() - 26.).max(20.);
        ui.allocate_ui(vec2(width, 20.), |ui| {
            ui.add(egui::Label::new(RichText::new(title).font(theme::bold(14.)).color(c.text)).truncate())
                .on_hover_text(title);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            close = widgets::icon_button(ui, widgets::Icon::Close, close_name).clicked();
        });
    });
    ui.add_space(8.);
    close
}

pub fn primary(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    let c = theme::of(ui);
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).color(c.on_accent).strong())
            .fill(c.accent)
            .corner_radius(5.)
            .min_size(vec2(64., 24.)),
    )
}

fn footer(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    ui.add_space(10.);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), body);
}

pub fn actions(ui: &mut Ui, label: &str, enabled: bool, destructive: bool) -> bool {
    let mut confirmed = false;
    footer(ui, |ui| {
        confirmed = if destructive {
            ui.add_enabled(
                enabled,
                egui::Button::new(RichText::new(label).color(ui.visuals().error_fg_color).strong())
                    .min_size(vec2(64., 24.)),
            )
            .clicked()
        } else {
            primary(ui, label, enabled).clicked()
        };
        if ui.add_sized([72., 24.], egui::Button::new(t("design.cancel"))).clicked() {
            ui.close();
        }
    });
    confirmed
}

/// Equal alternatives get equally prominent, full-width actions.
pub fn choice(ui: &mut Ui, label: &str) -> bool {
    ui.add_sized([ui.available_width(), 28.], egui::Button::new(label)).clicked()
}
pub fn cancel(ui: &mut Ui) {
    footer(ui, |ui| {
        if ui.add_sized([72., 24.], egui::Button::new(t("design.cancel"))).clicked() {
            ui.close();
        }
    });
}

pub fn modal(ctx: &egui::Context, id: &str, title: &str, icon: &'static str, body: impl FnOnce(&mut Ui)) -> bool {
    let c = theme::tokens(ctx.theme() == egui::Theme::Dark);
    egui::Modal::new(egui::Id::unique(id))
        .frame(frame(ctx))
        .backdrop_color(c.shadow.gamma_multiply(0.35))
        .show(ctx, |ui| {
            ui.set_width(360_f32.min((ctx.content_rect().width() - 48.).max(160.)));
            if header(ui, title, icon, &format!("Close {title}")) {
                ui.close();
            }
            body(ui);
        })
        .should_close()
}

/// Non-blocking, movable editor. Keep the existing accessible Done and X names.
pub fn floating(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    icon: &'static str,
    name: &str,
    width: f32,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let width = width.min((ctx.content_rect().width() - 48.).max(160.));
    let mut open = true;
    egui::Window::new(title)
        .id(egui::Id::unique(id))
        .title_bar(false)
        .frame(frame(ctx))
        .resizable(false)
        .default_pos(ctx.content_rect().center() - vec2(width / 2. + 16., 290.))
        .pivot(egui::Align2::LEFT_TOP)
        .show(ctx, |ui| {
            ui.set_width(width);
            if header(ui, title, icon, &format!("Close {name} window")) {
                open = false;
            }
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 145.).max(100.))
                .auto_shrink([false, true])
                .show(ui, body);
            footer(ui, |ui| {
                let r = primary(ui, t("settings.done"), true);
                widgets::name(&r, egui::Role::Button, format!("Close {name}"));
                if r.clicked() {
                    open = false;
                }
            });
        });
    open
}

/// The plan also consumes Escape. Give the frontmost live editor first refusal,
/// leaving focused fields, popups and modal dialogs to handle their own Escape.
pub fn escape(ctx: &egui::Context, state: &mut crate::state::UiState) {
    if !ctx.input(|i| i.key_pressed(egui::Key::Escape))
        || state.palette.open
        || ctx.text_edit_focused()
        || egui::Popup::is_any_open(ctx)
        || ctx.memory(|m| m.top_modal_layer().is_some())
    {
        return;
    }
    let windows = [
        ("array_editor", state.library.designs.array_editor.is_some()),
        ("project_settings", state.project_settings),
        ("app_settings", state.app_settings),
        ("shortcuts", state.shortcuts_window),
        ("viewport_editor", state.view == crate::state::View::Sheets && state.sheets.editor),
    ];
    let front = ctx.memory(|m| {
        m.layer_ids()
            .filter_map(|layer| {
                windows.iter().find(|(id, visible)| *visible && layer.id == egui::Id::unique(id)).map(|(id, _)| *id)
            })
            .last()
    });
    if let Some(id) = front
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        match id {
            "array_editor" => state.library.designs.array_editor = None,
            "project_settings" => state.project_settings = false,
            "app_settings" => state.app_settings = false,
            "shortcuts" => state.shortcuts_window = false,
            "viewport_editor" => state.sheets.editor = false,
            _ => unreachable!(),
        }
    }
}
