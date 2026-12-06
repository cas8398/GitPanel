use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{
    Align, Box as GtkBox, Button, Expander, Image, Label, ListBox, ListBoxRow, Orientation,
    PolicyType, ScrolledWindow, SelectionMode,
};

use crate::git::status::{FileChange, RepositoryStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeSection {
    Staged,
    Unstaged,
    Conflicts,
}

#[derive(Debug, Clone)]
pub enum ChangeAction {
    Stage(FileChange),
    Unstage(FileChange),
    StageAll,
    UnstageAll,
    OpenDiff {
        change: FileChange,
        section: ChangeSection,
    },
}

type ActionHandler = Rc<dyn Fn(ChangeAction)>;

#[derive(Clone, Default)]
struct ActionDispatcher {
    handler: Rc<RefCell<Option<ActionHandler>>>,
    enabled: Rc<Cell<bool>>,
}

impl ActionDispatcher {
    fn emit(&self, action: ChangeAction) {
        if !self.enabled.get() {
            return;
        }

        let handler = self.handler.borrow().clone();

        if let Some(handler) = handler {
            handler(action);
        }
    }

    fn set_handler<F>(&self, handler: F)
    where
        F: Fn(ChangeAction) + 'static,
    {
        *self.handler.borrow_mut() = Some(Rc::new(handler));
    }
}

#[derive(Clone)]
struct Section {
    widget: GtkBox,
    expander: Expander,
    list: ListBox,
    action_button: Option<Button>,
}

impl Section {
    fn new(title: &str, action_icon: Option<&str>, action_tooltip: Option<&str>) -> Self {
        let widget = GtkBox::new(Orientation::Horizontal, 0);

        let expander = Expander::new(Some(title));

        expander.set_expanded(true);
        expander.set_hexpand(true);
        expander.set_valign(Align::Start);

        let list = ListBox::new();

        list.set_selection_mode(SelectionMode::None);
        list.add_css_class("changes-list");

        expander.set_child(Some(&list));

        widget.append(&expander);

        let action_button = action_icon.map(|icon| {
            let button = Button::from_icon_name(icon);

            button.add_css_class("flat");
            button.set_valign(Align::Start);
            button.set_tooltip_text(action_tooltip);
            button.set_sensitive(false);

            widget.append(&button);

            button
        });

        Self {
            widget,
            expander,
            list,
            action_button,
        }
    }

    fn clear(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
    }

    fn update_title(&self, title: &str, count: usize) {
        self.expander.set_label(Some(&format!("{title} ({count})")));
    }

    fn append(&self, row: &ListBoxRow) {
        self.list.append(row);
    }

    fn set_action_enabled(&self, enabled: bool) {
        if let Some(button) = &self.action_button {
            button.set_sensitive(enabled);
        }
    }
}

#[derive(Clone)]
pub struct ChangesPanel {
    pub widget: ScrolledWindow,

    staged: Section,
    unstaged: Section,
    conflicts: Section,

    empty_label: Label,
    dispatcher: ActionDispatcher,

    staged_count: Rc<Cell<usize>>,
    unstaged_count: Rc<Cell<usize>>,
    conflict_count: Rc<Cell<usize>>,
}

impl ChangesPanel {
    pub fn new() -> Self {
        let widget = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .build();

        let content = GtkBox::new(Orientation::Vertical, 8);

        content.set_margin_top(8);
        content.set_margin_bottom(8);
        content.set_margin_start(8);
        content.set_margin_end(8);

        let dispatcher = ActionDispatcher::default();

        let staged = Section::new(
            "Staged Changes",
            Some("list-remove-symbolic"),
            Some("Unstage all files"),
        );

        let unstaged = Section::new(
            "Changes",
            Some("list-add-symbolic"),
            Some("Stage all files"),
        );

        let conflicts = Section::new("Merge Conflicts", None, None);

        conflicts.widget.set_visible(false);

        let empty_label = Label::new(Some("No changes in working tree"));

        empty_label.add_css_class("dim-label");
        empty_label.set_margin_top(24);
        empty_label.set_margin_bottom(24);
        empty_label.set_wrap(true);
        empty_label.set_visible(false);

        content.append(&staged.widget);
        content.append(&unstaged.widget);
        content.append(&conflicts.widget);
        content.append(&empty_label);

        widget.set_child(Some(&content));

        // Bulk unstaging.
        if let Some(button) = &staged.action_button {
            let dispatcher = dispatcher.clone();

            button.connect_clicked(move |_| {
                dispatcher.emit(ChangeAction::UnstageAll);
            });
        }

        // Bulk staging.
        if let Some(button) = &unstaged.action_button {
            let dispatcher = dispatcher.clone();

            button.connect_clicked(move |_| {
                dispatcher.emit(ChangeAction::StageAll);
            });
        }

        Self {
            widget,
            staged,
            unstaged,
            conflicts,
            empty_label,
            dispatcher,
            staged_count: Rc::new(Cell::new(0)),
            unstaged_count: Rc::new(Cell::new(0)),
            conflict_count: Rc::new(Cell::new(0)),
        }
    }

    /// Registers the application-level action handler.
    pub fn connect_action<F>(&self, handler: F)
    where
        F: Fn(ChangeAction) + 'static,
    {
        self.dispatcher.set_handler(handler);
    }

    /// Enables or disables change interactions.
    pub fn set_actions_enabled(&self, enabled: bool) {
        self.dispatcher.enabled.set(enabled);

        self.staged.list.set_sensitive(enabled);
        self.unstaged.list.set_sensitive(enabled);
        self.conflicts.list.set_sensitive(enabled);

        self.update_action_buttons();
    }

    fn update_action_buttons(&self) {
        let enabled = self.dispatcher.enabled.get();
        let no_conflicts = self.conflict_count.get() == 0;

        self.staged
            .set_action_enabled(enabled && no_conflicts && self.staged_count.get() > 0);

        self.unstaged
            .set_action_enabled(enabled && no_conflicts && self.unstaged_count.get() > 0);
    }

    /// Updates all changed file sections.
    pub fn update(&self, status: &RepositoryStatus) {
        self.staged.clear();
        self.unstaged.clear();
        self.conflicts.clear();

        for change in &status.changes {
            if change.is_conflicted() {
                self.conflicts.append(&build_row(
                    change,
                    ChangeSection::Conflicts,
                    &self.dispatcher,
                ));

                continue;
            }

            if change.is_staged() {
                self.staged
                    .append(&build_row(change, ChangeSection::Staged, &self.dispatcher));
            }

            if change.is_unstaged() {
                self.unstaged.append(&build_row(
                    change,
                    ChangeSection::Unstaged,
                    &self.dispatcher,
                ));
            }
        }

        let staged_count = status.staged_count();
        let unstaged_count = status.unstaged_count();
        let conflict_count = status.conflict_count();

        self.staged_count.set(staged_count);
        self.unstaged_count.set(unstaged_count);
        self.conflict_count.set(conflict_count);

        self.staged.update_title("Staged Changes", staged_count);

        self.unstaged.update_title("Changes", unstaged_count);

        self.conflicts
            .update_title("Merge Conflicts", conflict_count);

        self.conflicts.widget.set_visible(conflict_count > 0);

        self.empty_label.set_label("No changes in working tree");

        self.empty_label.set_visible(status.is_clean());

        self.update_action_buttons();
    }

    /// Clears previously displayed repository data.
    pub fn clear(&self) {
        self.staged.clear();
        self.unstaged.clear();
        self.conflicts.clear();

        self.staged_count.set(0);
        self.unstaged_count.set(0);
        self.conflict_count.set(0);

        self.staged.update_title("Staged Changes", 0);
        self.unstaged.update_title("Changes", 0);
        self.conflicts.update_title("Merge Conflicts", 0);

        self.conflicts.widget.set_visible(false);
        self.empty_label.set_visible(false);

        self.update_action_buttons();
    }

    /// Displays an error instead of stale status data.
    pub fn show_error(&self) {
        self.set_actions_enabled(false);
        self.clear();

        self.empty_label
            .set_label("Unable to read repository changes");

        self.empty_label.set_visible(true);
    }
}

fn build_row(
    change: &FileChange,
    section: ChangeSection,
    dispatcher: &ActionDispatcher,
) -> ListBoxRow {
    let row = ListBoxRow::new();

    row.set_activatable(false);
    row.set_selectable(false);
    row.add_css_class("change-row");

    let content = GtkBox::new(Orientation::Horizontal, 4);

    content.set_margin_top(2);
    content.set_margin_bottom(2);
    content.set_margin_start(4);
    content.set_margin_end(4);

    // Clickable file information.
    let file_button = Button::new();

    file_button.add_css_class("flat");
    file_button.add_css_class("file-button");
    file_button.set_hexpand(true);

    let file_content = GtkBox::new(Orientation::Horizontal, 6);

    let icon = Image::from_icon_name("text-x-generic-symbolic");

    icon.set_valign(Align::Center);

    let details = GtkBox::new(Orientation::Vertical, 2);

    details.set_hexpand(true);

    let name = change
        .path
        .file_name()
        .unwrap_or_else(|| change.path.as_os_str())
        .to_string_lossy();

    let filename = Label::new(Some(&name));

    filename.set_xalign(0.0);
    filename.set_ellipsize(gtk::pango::EllipsizeMode::End);

    details.append(&filename);

    if let Some(parent) = change.path.parent()
        && parent != Path::new("")
    {
        let directory = Label::new(Some(&parent.to_string_lossy()));

        directory.set_xalign(0.0);
        directory.set_ellipsize(gtk::pango::EllipsizeMode::Middle);

        directory.add_css_class("dim-label");
        directory.add_css_class("caption");

        details.append(&directory);
    }

    let status = match section {
        ChangeSection::Staged => change.index_status,
        ChangeSection::Unstaged => change.worktree_status,
        ChangeSection::Conflicts => 'U',
    };

    let status_label = Label::new(Some(&status.to_string()));

    status_label.set_width_chars(2);
    status_label.set_valign(Align::Center);
    status_label.add_css_class("file-status");
    status_label.add_css_class(status_class(status));

    status_label.set_tooltip_text(Some(status_description(status)));

    file_content.append(&icon);
    file_content.append(&details);
    file_content.append(&status_label);

    file_button.set_child(Some(&file_content));

    let tooltip = match &change.original_path {
        Some(original) => format!("{} → {}", original.display(), change.path.display(),),

        None => change.path.display().to_string(),
    };

    file_button.set_tooltip_text(Some(&tooltip));

    // Open diff action.
    {
        let dispatcher = dispatcher.clone();
        let change = change.clone();

        file_button.connect_clicked(move |_| {
            dispatcher.emit(ChangeAction::OpenDiff {
                change: change.clone(),
                section,
            });
        });
    }

    content.append(&file_button);

    // Individual stage and unstage actions.
    let action = match section {
        ChangeSection::Staged => Some((
            "list-remove-symbolic",
            "Unstage file",
            ChangeAction::Unstage(change.clone()),
        )),

        ChangeSection::Unstaged => Some((
            "list-add-symbolic",
            "Stage file",
            ChangeAction::Stage(change.clone()),
        )),

        ChangeSection::Conflicts => None,
    };

    if let Some((icon, tooltip, action)) = action {
        let button = Button::from_icon_name(icon);

        button.set_tooltip_text(Some(tooltip));
        button.add_css_class("flat");
        button.set_valign(Align::Center);

        let dispatcher = dispatcher.clone();

        button.connect_clicked(move |_| {
            dispatcher.emit(action.clone());
        });

        content.append(&button);
    }

    row.set_child(Some(&content));

    row
}

fn status_class(status: char) -> &'static str {
    match status {
        'A' | '?' => "status-added",
        'M' | 'T' => "status-modified",
        'D' => "status-deleted",
        'R' | 'C' => "status-renamed",
        'U' => "status-conflict",
        _ => "status-unknown",
    }
}

fn status_description(status: char) -> &'static str {
    match status {
        'A' => "Added",
        '?' => "Untracked",
        'M' => "Modified",
        'D' => "Deleted",
        'R' => "Renamed",
        'C' => "Copied",
        'T' => "File type changed",
        'U' => "Merge conflict",
        _ => "Unknown status",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_status_class() {
        assert_eq!(status_class('A'), "status-added");
        assert_eq!(status_class('?'), "status-added");
    }

    #[test]
    fn modified_status_class() {
        assert_eq!(status_class('M'), "status-modified");
    }

    #[test]
    fn deleted_status_class() {
        assert_eq!(status_class('D'), "status-deleted");
    }

    #[test]
    fn conflict_status_class() {
        assert_eq!(status_class('U'), "status-conflict");
    }

    #[test]
    fn status_descriptions() {
        assert_eq!(status_description('?'), "Untracked");
        assert_eq!(status_description('R'), "Renamed");
        assert_eq!(status_description('M'), "Modified");
    }

    #[test]
    fn dispatcher_disabled_by_default() {
        let dispatcher = ActionDispatcher::default();

        assert!(!dispatcher.enabled.get());
    }

    #[test]
    fn dispatcher_emits_enabled_actions() {
        let dispatcher = ActionDispatcher::default();
        let called = Rc::new(Cell::new(false));

        let result = Rc::clone(&called);

        dispatcher.set_handler(move |action| {
            if matches!(action, ChangeAction::StageAll) {
                result.set(true);
            }
        });

        dispatcher.enabled.set(true);
        dispatcher.emit(ChangeAction::StageAll);

        assert!(called.get());
    }

    #[test]
    fn dispatcher_blocks_disabled_actions() {
        let dispatcher = ActionDispatcher::default();
        let called = Rc::new(Cell::new(false));

        let result = Rc::clone(&called);

        dispatcher.set_handler(move |_| {
            result.set(true);
        });

        dispatcher.emit(ChangeAction::StageAll);

        assert!(!called.get());
    }
}
