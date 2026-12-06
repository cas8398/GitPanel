use gtk::prelude::*;
use gtk::{
    Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, HeaderBar, Label, Orientation,
    Separator, Switch, Window,
};

use crate::config::Config;
use crate::error::Result;

const DEFAULT_WIDTH: i32 = 440;
const DEFAULT_HEIGHT: i32 = 380;

/// Contains only preferences modified by this dialog.
///
/// Repository history and window dimensions are
/// managed by the shared application configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreferencesUpdate {
    pub auto_refresh: bool,
    pub raw_diff: bool,
    pub clear_recent: bool,
}

impl PreferencesUpdate {
    /// Applies preferences without replacing unrelated
    /// configuration fields.
    pub fn apply_to(self, config: &mut Config) {
        config.auto_refresh = self.auto_refresh;
        config.raw_diff = self.raw_diff;

        if self.clear_recent {
            config.clear_recent();
        }
    }
}

/// Opens the native preferences window.
///
/// Changes are submitted only when Apply is pressed.
/// The callback is responsible for persistent storage
/// and synchronization with active repository windows.
pub fn show<F>(parent: &ApplicationWindow, config: &Config, on_apply: F) -> Window
where
    F: Fn(PreferencesUpdate) -> Result<()> + 'static,
{
    let window = Window::builder()
        .title("Preferences")
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .default_width(DEFAULT_WIDTH)
        .default_height(DEFAULT_HEIGHT)
        .resizable(true)
        .build();

    if let Some(application) = parent.application() {
        window.set_application(Some(&application));
    }

    window.add_css_class("preferences-window");

    // Native window header.
    let header = HeaderBar::new();

    let title = Label::new(Some("Preferences"));
    title.add_css_class("title");

    header.set_title_widget(Some(&title));

    window.set_titlebar(Some(&header));

    // Main preferences layout.
    let content = GtkBox::new(Orientation::Vertical, 0);

    // Repository preferences.
    let repository_section = create_section("Repository");

    let (auto_refresh_row, auto_refresh_switch) = create_switch_row(
        "Automatic refresh",
        "Monitor repository filesystem changes.",
        config.auto_refresh,
    );

    repository_section.append(&auto_refresh_row);

    content.append(&repository_section);

    content.append(&Separator::new(Orientation::Horizontal));

    // Diff viewer preferences.
    let diff_section = create_section("Diff viewer");

    let (raw_diff_row, raw_diff_switch) = create_switch_row(
        "Default raw diff",
        "Show original Git diff output instead of clean diff.",
        config.raw_diff,
    );

    diff_section.append(&raw_diff_row);

    content.append(&diff_section);

    content.append(&Separator::new(Orientation::Horizontal));

    // Privacy and repository history.
    let privacy_section = create_section("Privacy");

    let history_count = Label::new(Some(&format!(
        "{} recently opened repositories",
        config.recent_repositories().len(),
    )));

    history_count.set_xalign(0.0);
    history_count.add_css_class("dim-label");

    let clear_history = CheckButton::with_label("Clear recent repository history");

    clear_history.set_active(false);

    clear_history.set_sensitive(!config.recent_repositories().is_empty());

    let history_description = Label::new(Some(
        "Only history is removed. Repository files remain untouched.",
    ));

    history_description.set_xalign(0.0);
    history_description.set_wrap(true);

    history_description.add_css_class("dim-label");
    history_description.add_css_class("caption");

    privacy_section.append(&history_count);
    privacy_section.append(&clear_history);
    privacy_section.append(&history_description);

    content.append(&privacy_section);

    // Expand empty space before the footer.
    let spacer = GtkBox::new(Orientation::Vertical, 0);

    spacer.set_vexpand(true);

    content.append(&spacer);

    // Configuration error feedback.
    let error_label = Label::new(None);

    error_label.set_xalign(0.0);
    error_label.set_wrap(true);
    error_label.set_selectable(true);
    error_label.set_visible(false);

    error_label.set_margin_start(16);
    error_label.set_margin_end(16);
    error_label.set_margin_bottom(12);

    error_label.add_css_class("error");

    content.append(&error_label);

    content.append(&Separator::new(Orientation::Horizontal));

    // Footer and action buttons.
    let footer = GtkBox::new(Orientation::Vertical, 10);

    footer.set_margin_top(12);
    footer.set_margin_bottom(12);
    footer.set_margin_start(16);
    footer.set_margin_end(16);

    let storage_label = Label::new(Some("Preferences are stored locally."));

    storage_label.set_xalign(0.0);
    storage_label.add_css_class("dim-label");
    storage_label.add_css_class("caption");

    let actions = GtkBox::new(Orientation::Horizontal, 8);

    actions.set_halign(Align::End);

    let cancel_button = Button::with_label("Cancel");

    let apply_button = Button::with_label("Apply");

    apply_button.add_css_class("suggested-action");

    actions.append(&cancel_button);
    actions.append(&apply_button);

    footer.append(&storage_label);
    footer.append(&actions);

    content.append(&footer);

    // Cancel discards all pending modifications.
    {
        let weak_window = window.downgrade();

        cancel_button.connect_clicked(move |_| {
            if let Some(window) = weak_window.upgrade() {
                window.close();
            }
        });
    }

    // Apply submits the selected preferences.
    {
        let weak_window = window.downgrade();

        apply_button.connect_clicked(move |button| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };

            error_label.set_visible(false);

            button.set_sensitive(false);

            let update = PreferencesUpdate {
                auto_refresh: auto_refresh_switch.is_active(),

                raw_diff: raw_diff_switch.is_active(),

                clear_recent: clear_history.is_active(),
            };

            match on_apply(update) {
                Ok(()) => {
                    window.close();
                }

                Err(error) => {
                    error_label.set_label(&error.to_string());

                    error_label.set_visible(true);

                    button.set_sensitive(true);
                }
            }
        });
    }

    window.set_child(Some(&content));

    window.present();

    window
}

/// Creates a labeled preferences section.
fn create_section(title: &str) -> GtkBox {
    let section = GtkBox::new(Orientation::Vertical, 10);

    section.set_margin_top(14);
    section.set_margin_bottom(14);
    section.set_margin_start(16);
    section.set_margin_end(16);

    let heading = Label::new(Some(title));

    heading.set_xalign(0.0);
    heading.add_css_class("heading");

    section.append(&heading);

    section
}

/// Creates a native GTK switch with
/// a title and explanatory description.
fn create_switch_row(title: &str, description: &str, active: bool) -> (GtkBox, Switch) {
    let row = GtkBox::new(Orientation::Horizontal, 16);

    let information = GtkBox::new(Orientation::Vertical, 4);

    information.set_hexpand(true);

    let title_label = Label::new(Some(title));

    title_label.set_xalign(0.0);
    title_label.set_wrap(true);

    let description_label = Label::new(Some(description));

    description_label.set_xalign(0.0);
    description_label.set_wrap(true);

    description_label.add_css_class("dim-label");
    description_label.add_css_class("caption");

    information.append(&title_label);
    information.append(&description_label);

    let toggle = Switch::new();

    toggle.set_active(active);

    toggle.set_halign(Align::End);
    toggle.set_valign(Align::Center);

    toggle.set_tooltip_text(Some(description));

    row.append(&information);
    row.append(&toggle);

    (row, toggle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_auto_refresh_preference() {
        let mut config = Config::default();

        PreferencesUpdate {
            auto_refresh: false,
            raw_diff: false,
            clear_recent: false,
        }
        .apply_to(&mut config);

        assert!(!config.auto_refresh);
    }

    #[test]
    fn update_raw_diff_preference() {
        let mut config = Config::default();

        PreferencesUpdate {
            auto_refresh: true,
            raw_diff: true,
            clear_recent: false,
        }
        .apply_to(&mut config);

        assert!(config.raw_diff);
    }

    #[test]
    fn preserve_window_dimensions() {
        let mut config = Config::default();

        config.set_window_size(480, 800);

        PreferencesUpdate {
            auto_refresh: false,
            raw_diff: true,
            clear_recent: false,
        }
        .apply_to(&mut config);

        assert_eq!(config.window_width, 480);
        assert_eq!(config.window_height, 800);
    }

    #[test]
    fn preserve_recent_repositories_by_default() {
        let mut config = Config::default();

        config.record_repository("/tmp/project").unwrap();

        PreferencesUpdate {
            auto_refresh: true,
            raw_diff: false,
            clear_recent: false,
        }
        .apply_to(&mut config);

        assert_eq!(config.recent_repositories().len(), 1,);
    }

    #[test]
    fn clear_recent_repositories_when_requested() {
        let mut config = Config::default();

        config.record_repository("/tmp/project").unwrap();

        PreferencesUpdate {
            auto_refresh: true,
            raw_diff: false,
            clear_recent: true,
        }
        .apply_to(&mut config);

        assert!(config.recent_repositories().is_empty());
        assert!(config.last_repository().is_none());
    }
}
