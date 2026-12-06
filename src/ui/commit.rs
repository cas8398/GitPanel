use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::{
    Box as GtkBox, Button, EventControllerKey, Label, Orientation, PolicyType, ScrolledWindow,
    TextBuffer, TextView, WrapMode,
};

use crate::git::status::RepositoryStatus;

type CommitHandler = Rc<dyn Fn(String)>;

#[derive(Default)]
struct CommitState {
    staged_count: Cell<usize>,
    conflict_count: Cell<usize>,
    busy: Cell<bool>,
    available: Cell<bool>,
    handler: RefCell<Option<CommitHandler>>,
}

#[derive(Clone)]
pub struct CommitPanel {
    pub widget: GtkBox,

    editor: TextView,
    buffer: TextBuffer,
    commit_button: Button,
    information_label: Label,

    state: Rc<CommitState>,
}

impl CommitPanel {
    pub fn new() -> Self {
        let widget = GtkBox::new(Orientation::Vertical, 8);

        widget.set_margin_top(10);
        widget.set_margin_bottom(10);
        widget.set_margin_start(12);
        widget.set_margin_end(12);

        // Section heading.
        let heading = Label::new(Some("Commit"));

        heading.set_xalign(0.0);
        heading.add_css_class("heading");

        // Multiline commit message editor.
        let buffer = TextBuffer::new(None);

        let editor = TextView::builder()
            .buffer(&buffer)
            .wrap_mode(WrapMode::WordChar)
            .accepts_tab(false)
            .left_margin(8)
            .right_margin(8)
            .top_margin(8)
            .bottom_margin(8)
            .hexpand(true)
            .build();

        editor.add_css_class("commit-editor");

        editor.set_tooltip_text(Some("Enter commit message. Press Ctrl+Enter to commit."));

        let scrolled = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .min_content_height(80)
            .max_content_height(140)
            .has_frame(true)
            .hexpand(true)
            .child(&editor)
            .build();

        // Commit information.
        let information_label = Label::new(Some("Loading repository status..."));

        information_label.set_xalign(0.0);
        information_label.set_wrap(true);
        information_label.add_css_class("dim-label");

        // Primary commit action.
        let commit_button = Button::with_label("Commit");

        commit_button.add_css_class("suggested-action");
        commit_button.set_hexpand(true);
        commit_button.set_sensitive(false);

        commit_button.set_tooltip_text(Some("Commit staged changes (Ctrl+Enter)"));

        widget.append(&heading);
        widget.append(&scrolled);
        widget.append(&commit_button);
        widget.append(&information_label);

        let panel = Self {
            widget,
            editor,
            buffer,
            commit_button,
            information_label,
            state: Rc::new(CommitState::default()),
        };

        panel.connect_signals();
        panel.update_controls();

        panel
    }

    /// Registers the application-level commit handler.
    pub fn connect_commit<F>(&self, handler: F)
    where
        F: Fn(String) + 'static,
    {
        *self.state.handler.borrow_mut() = Some(Rc::new(handler));

        self.update_controls();
    }

    /// Updates commit availability from repository status.
    pub fn update(&self, status: &RepositoryStatus) {
        self.state.staged_count.set(status.staged_count());

        self.state.conflict_count.set(status.conflict_count());

        self.state.available.set(true);

        self.update_controls();
    }

    /// Disables the commit form while Git is busy.
    pub fn set_busy(&self, busy: bool) {
        self.state.busy.set(busy);
        self.editor.set_editable(!busy);

        self.update_controls();
    }

    /// Marks repository status as unavailable.
    pub fn show_error(&self) {
        self.state.available.set(false);

        self.update_controls();
    }

    /// Clears the message after a successful commit.
    pub fn clear_message(&self) {
        self.buffer.set_text("");

        self.update_controls();
    }

    /// Connects local widget events.
    fn connect_signals(&self) {
        // Update button sensitivity as the user types.
        {
            let state = Rc::clone(&self.state);

            let button = self.commit_button.downgrade();
            let label = self.information_label.downgrade();

            self.buffer.connect_changed(move |buffer| {
                let Some(button) = button.upgrade() else {
                    return;
                };

                let Some(label) = label.upgrade() else {
                    return;
                };

                update_controls(&state, buffer, &button, &label);
            });
        }

        // Commit button.
        {
            let state = Rc::clone(&self.state);
            let buffer = self.buffer.downgrade();

            self.commit_button.connect_clicked(move |_| {
                if let Some(buffer) = buffer.upgrade() {
                    submit_commit(&state, &buffer);
                }
            });
        }

        // Ctrl+Enter keyboard shortcut.
        {
            let controller = EventControllerKey::new();

            let state = Rc::clone(&self.state);
            let buffer = self.buffer.downgrade();

            controller.connect_key_pressed(move |_, key, _, modifiers| {
                let is_enter = key == gdk::Key::Return || key == gdk::Key::KP_Enter;

                let is_control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);

                if is_enter && is_control {
                    if let Some(buffer) = buffer.upgrade() {
                        submit_commit(&state, &buffer);
                    }

                    return glib::Propagation::Stop;
                }

                glib::Propagation::Proceed
            });

            self.editor.add_controller(controller);
        }
    }

    fn update_controls(&self) {
        update_controls(
            &self.state,
            &self.buffer,
            &self.commit_button,
            &self.information_label,
        );
    }
}

/// Reads the complete multiline commit message.
fn buffer_message(buffer: &TextBuffer) -> String {
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), true)
        .to_string()
}

/// Determines whether a commit can be submitted.
fn can_commit(
    available: bool,
    busy: bool,
    staged_count: usize,
    conflict_count: usize,
    message: &str,
) -> bool {
    available
        && !busy
        && staged_count > 0
        && conflict_count == 0
        && !message.trim().is_empty()
        && !message.contains('\0')
}

/// Synchronizes commit controls with current state.
fn update_controls(state: &CommitState, buffer: &TextBuffer, button: &Button, label: &Label) {
    let message = buffer_message(buffer);

    let available = state.available.get();
    let busy = state.busy.get();
    let staged = state.staged_count.get();
    let conflicts = state.conflict_count.get();

    let enabled = can_commit(available, busy, staged, conflicts, &message)
        && state.handler.borrow().is_some();

    button.set_sensitive(enabled);

    let information = if busy {
        String::from("Git operation in progress...")
    } else if !available {
        String::from("Repository status unavailable")
    } else if conflicts > 0 {
        String::from("Resolve merge conflicts first")
    } else if staged == 0 {
        String::from("Stage files before committing")
    } else if message.trim().is_empty() {
        format!("{staged} staged · Enter a commit message")
    } else {
        format!("{staged} staged · Ctrl+Enter")
    };

    label.set_label(&information);
}

/// Dispatches a validated commit request.
fn submit_commit(state: &CommitState, buffer: &TextBuffer) {
    let message = buffer_message(buffer);

    if !can_commit(
        state.available.get(),
        state.busy.get(),
        state.staged_count.get(),
        state.conflict_count.get(),
        &message,
    ) {
        return;
    }

    let handler = state.handler.borrow().clone();

    if let Some(handler) = handler {
        handler(message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allow_valid_commit() {
        assert!(can_commit(true, false, 2, 0, "feat: add commit panel",));
    }

    #[test]
    fn reject_empty_message() {
        assert!(!can_commit(true, false, 2, 0, "",));
    }

    #[test]
    fn reject_whitespace_message() {
        assert!(!can_commit(true, false, 2, 0, "  \n\t",));
    }

    #[test]
    fn reject_without_staged_changes() {
        assert!(!can_commit(true, false, 0, 0, "Update docs",));
    }

    #[test]
    fn reject_while_busy() {
        assert!(!can_commit(true, true, 2, 0, "Update docs",));
    }

    #[test]
    fn reject_merge_conflicts() {
        assert!(!can_commit(true, false, 2, 1, "Update docs",));
    }

    #[test]
    fn reject_unavailable_repository() {
        assert!(!can_commit(false, false, 2, 0, "Update docs",));
    }

    #[test]
    fn accept_multiline_message() {
        assert!(can_commit(
            true,
            false,
            2,
            0,
            "Update documentation\n\nAdd installation guide.",
        ));
    }

    #[test]
    fn reject_null_character() {
        assert!(!can_commit(true, false, 2, 0, "Invalid\0message",));
    }
}
