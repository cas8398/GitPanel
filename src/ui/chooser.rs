use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use gtk::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, FileChooserAction,
    FileChooserNative, HeaderBar, Image, Label, Orientation, PolicyType, ResponseType,
    ScrolledWindow, Separator,
};

use crate::git::repository::Repository;

const APP_ICON: &str = "io.github.cas8398.GitPanel";

const DEFAULT_WIDTH: i32 = 440;
const DEFAULT_HEIGHT: i32 = 480;

type OpenHandler = Rc<dyn Fn(Repository)>;

type PendingDialog = Rc<RefCell<Option<FileChooserNative>>>;

/// Opens the native repository chooser.
///
/// The application-level callback receives
/// a successfully discovered Git repository.
pub fn show<F>(app: &Application, recent_repositories: &[PathBuf], on_open: F) -> ApplicationWindow
where
    F: Fn(Repository) + 'static,
{
    let handler: OpenHandler = Rc::new(on_open);

    let pending_dialog: PendingDialog = Rc::new(RefCell::new(None));

    let window = ApplicationWindow::builder()
        .application(app)
        .title("GitPanel")
        .default_width(DEFAULT_WIDTH)
        .default_height(DEFAULT_HEIGHT)
        .resizable(true)
        .build();

    // Native window header.
    let header = HeaderBar::new();

    let header_title = Label::new(Some("GitPanel"));
    header_title.add_css_class("title");

    header.set_title_widget(Some(&header_title));

    window.set_titlebar(Some(&header));

    // Main layout.
    let content = GtkBox::new(Orientation::Vertical, 0);

    // Welcome section.
    let welcome = GtkBox::new(Orientation::Vertical, 10);

    welcome.set_margin_top(28);
    welcome.set_margin_bottom(24);
    welcome.set_margin_start(24);
    welcome.set_margin_end(24);

    welcome.set_halign(Align::Center);

    let icon = Image::from_icon_name(APP_ICON);

    icon.set_pixel_size(80);

    let title = Label::new(Some("GitPanel"));

    title.add_css_class("title-1");

    let subtitle = Label::new(Some("Native Git source control"));

    subtitle.add_css_class("dim-label");

    let open_button = Button::new();

    open_button.add_css_class("suggested-action");

    open_button.set_margin_top(8);

    open_button.set_tooltip_text(Some("Choose a local Git repository"));

    let open_content = GtkBox::new(Orientation::Horizontal, 8);

    open_content.set_halign(Align::Center);

    let open_icon = Image::from_icon_name("folder-open-symbolic");

    let open_label = Label::new(Some("Open Repository"));

    open_content.append(&open_icon);
    open_content.append(&open_label);

    open_button.set_child(Some(&open_content));

    welcome.append(&icon);
    welcome.append(&title);
    welcome.append(&subtitle);
    welcome.append(&open_button);

    content.append(&welcome);

    // Repository validation feedback.
    let error_label = Label::new(None);

    error_label.set_wrap(true);
    error_label.set_xalign(0.0);

    error_label.set_margin_start(16);
    error_label.set_margin_end(16);
    error_label.set_margin_bottom(12);

    error_label.add_css_class("error");
    error_label.set_selectable(true);
    error_label.set_visible(false);

    content.append(&error_label);

    content.append(&Separator::new(Orientation::Horizontal));

    // Recently opened repositories.
    let recent_section = build_recent_section(&window, recent_repositories, &error_label, &handler);

    content.append(&recent_section);

    content.append(&Separator::new(Orientation::Horizontal));

    // Application footer.
    let footer = Label::new(Some(concat!(
        "GitPanel v",
        env!("CARGO_PKG_VERSION"),
        " · MIT License",
    )));

    footer.add_css_class("dim-label");
    footer.add_css_class("caption");

    footer.set_margin_top(10);
    footer.set_margin_bottom(10);

    content.append(&footer);

    // Open the native folder selection dialog.
    {
        let weak_window = window.downgrade();
        let weak_error = error_label.downgrade();

        let handler = Rc::clone(&handler);

        let pending_dialog = Rc::clone(&pending_dialog);

        open_button.connect_clicked(move |_| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };

            let Some(error_label) = weak_error.upgrade() else {
                return;
            };

            open_folder_dialog(&window, &error_label, &handler, &pending_dialog);
        });
    }

    // Release native dialog resources when
    // the chooser window closes.
    {
        let pending_dialog = Rc::clone(&pending_dialog);

        window.connect_close_request(move |_| {
            let dialog = pending_dialog.borrow_mut().take();

            if let Some(dialog) = dialog {
                dialog.hide();
            }

            glib::Propagation::Proceed
        });
    }

    window.set_child(Some(&content));

    window.present();

    window
}

/// Builds the recent repository section.
fn build_recent_section(
    window: &ApplicationWindow,
    repositories: &[PathBuf],
    error_label: &Label,
    handler: &OpenHandler,
) -> GtkBox {
    let section = GtkBox::new(Orientation::Vertical, 8);

    section.set_margin_top(12);
    section.set_margin_bottom(12);
    section.set_margin_start(16);
    section.set_margin_end(16);

    section.set_vexpand(true);

    let heading = Label::new(Some("Recent repositories"));

    heading.set_xalign(0.0);
    heading.add_css_class("heading");

    section.append(&heading);

    if repositories.is_empty() {
        let empty = Label::new(Some(
            "No recently opened repositories.\n\
             Open a local Git repository to get started.",
        ));

        empty.set_wrap(true);
        empty.set_xalign(0.0);
        empty.add_css_class("dim-label");

        empty.set_margin_top(12);
        empty.set_margin_bottom(12);

        section.append(&empty);

        return section;
    }

    let list = GtkBox::new(Orientation::Vertical, 2);

    for path in repositories {
        let row = build_recent_row(window, path, error_label, handler);

        list.append(&row);
    }

    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .min_content_height(120)
        .child(&list)
        .build();

    section.append(&scrolled);

    section
}

/// Creates a recent repository button.
fn build_recent_row(
    window: &ApplicationWindow,
    path: &Path,
    error_label: &Label,
    handler: &OpenHandler,
) -> Button {
    let button = Button::new();

    button.add_css_class("flat");
    button.set_hexpand(true);

    let row = GtkBox::new(Orientation::Horizontal, 10);

    row.set_margin_top(5);
    row.set_margin_bottom(5);

    let icon = Image::from_icon_name("folder-symbolic");

    icon.set_pixel_size(24);

    let information = GtkBox::new(Orientation::Vertical, 2);

    information.set_hexpand(true);

    let name = repository_name(path);

    let name_label = Label::new(Some(&name));

    name_label.set_xalign(0.0);
    name_label.add_css_class("heading");

    name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let display_path = path.to_string_lossy();

    let path_label = Label::new(Some(&display_path));

    path_label.set_xalign(0.0);
    path_label.add_css_class("dim-label");
    path_label.add_css_class("caption");

    path_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);

    information.append(&name_label);
    information.append(&path_label);

    let arrow = Image::from_icon_name("go-next-symbolic");

    row.append(&icon);
    row.append(&information);
    row.append(&arrow);

    button.set_child(Some(&row));

    button.set_tooltip_text(Some(&display_path));

    // Validate the repository when selected.
    {
        let path = path.to_path_buf();

        let weak_window = window.downgrade();
        let weak_error = error_label.downgrade();

        let handler = Rc::clone(handler);

        button.connect_clicked(move |_| {
            let Some(window) = weak_window.upgrade() else {
                return;
            };

            let Some(error_label) = weak_error.upgrade() else {
                return;
            };

            submit_repository(&window, &path, &error_label, &handler);
        });
    }

    button
}

/// Opens a native directory selection dialog.
///
/// FileChooserNative is used instead of FileDialog
/// to preserve compatibility with older GTK4 runtimes.
fn open_folder_dialog(
    window: &ApplicationWindow,
    error_label: &Label,
    handler: &OpenHandler,
    pending_dialog: &PendingDialog,
) {
    // Prevent duplicate folder dialogs.
    if pending_dialog.borrow().is_some() {
        return;
    }

    error_label.set_visible(false);

    let dialog = FileChooserNative::new(
        Some("Open Git Repository"),
        Some(window),
        FileChooserAction::SelectFolder,
        Some("Open"),
        Some("Cancel"),
    );

    dialog.set_modal(true);

    let weak_window = window.downgrade();
    let weak_error = error_label.downgrade();

    let weak_pending = Rc::downgrade(pending_dialog);

    let handler = Rc::clone(handler);

    dialog.connect_response(move |dialog, response| {
        // Read the selected path before releasing
        // the native dialog.
        let selected_path = if response == ResponseType::Accept {
            dialog.file().and_then(|file| file.path())
        } else {
            None
        };

        if let Some(pending) = weak_pending.upgrade() {
            pending.borrow_mut().take();
        }

        dialog.hide();

        if response != ResponseType::Accept {
            return;
        }

        let Some(window) = weak_window.upgrade() else {
            return;
        };

        let Some(error_label) = weak_error.upgrade() else {
            return;
        };

        let Some(path) = selected_path else {
            show_error(&error_label, "Please select a local directory.");

            return;
        };

        submit_repository(&window, &path, &error_label, &handler);
    });

    // Keep the native dialog alive until response.
    *pending_dialog.borrow_mut() = Some(dialog.clone());

    dialog.show();
}

/// Discovers a Git repository and forwards it
/// to the application-level window manager.
fn submit_repository(
    window: &ApplicationWindow,
    path: &Path,
    error_label: &Label,
    handler: &OpenHandler,
) {
    error_label.set_visible(false);

    match Repository::discover(path) {
        Ok(repository) => {
            handler(repository);

            window.close();
        }

        Err(error) => {
            show_error(error_label, &error.to_string());
        }
    }
}

/// Displays a recoverable repository error.
fn show_error(label: &Label, message: &str) {
    label.set_label(message);
    label.set_visible(true);
}

/// Returns a readable repository name.
fn repository_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_directory_name() {
        assert_eq!(
            repository_name(Path::new("/home/user/gitpanel"),),
            "gitpanel",
        );
    }

    #[test]
    fn repository_name_with_spaces() {
        assert_eq!(repository_name(Path::new("/tmp/my project"),), "my project",);
    }

    #[test]
    fn root_directory_name() {
        assert_eq!(repository_name(Path::new("/")), "/",);
    }
}
