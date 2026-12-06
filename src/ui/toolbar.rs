use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Button, Image, Label, Orientation};

use crate::git::status::RepositoryStatus;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ActionAvailability {
    fetch: bool,
    pull: bool,
    push: bool,
}

impl ActionAvailability {
    fn from_status(status: &RepositoryStatus) -> Self {
        Self {
            fetch: true,

            pull: !status.detached
                && status.upstream.is_some()
                && status.conflict_count() == 0
                && !status.initial,

            push: !status.detached && !status.initial,
        }
    }
}

#[derive(Default)]
struct ToolbarState {
    available: Cell<ActionAvailability>,
    busy: Cell<bool>,
    network_enabled: Cell<bool>,
}

#[derive(Clone)]
pub struct Toolbar {
    pub widget: GtkBox,

    pub refresh_button: Button,
    pub fetch_button: Button,
    pub pull_button: Button,
    pub push_button: Button,

    branch_label: Label,
    tracking_label: Label,

    state: Rc<ToolbarState>,
}

impl Toolbar {
    pub fn new() -> Self {
        let widget = GtkBox::new(Orientation::Vertical, 8);

        widget.set_margin_top(10);
        widget.set_margin_bottom(10);
        widget.set_margin_start(12);
        widget.set_margin_end(12);

        // Branch and tracking information.
        let branch_row = GtkBox::new(Orientation::Horizontal, 6);

        let branch_icon = Image::from_icon_name("vcs-branch-symbolic");

        let branch_label = Label::new(Some("Loading..."));

        branch_label.set_xalign(0.0);
        branch_label.set_hexpand(true);
        branch_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

        branch_label.add_css_class("heading");

        let tracking_label = Label::new(None);

        tracking_label.set_halign(Align::End);
        tracking_label.add_css_class("dim-label");

        let refresh_button = Button::from_icon_name("view-refresh-symbolic");

        refresh_button.set_tooltip_text(Some("Refresh repository status"));

        refresh_button.add_css_class("flat");

        branch_row.append(&branch_icon);
        branch_row.append(&branch_label);
        branch_row.append(&tracking_label);
        branch_row.append(&refresh_button);

        // Remote operation buttons.
        let actions = GtkBox::new(Orientation::Horizontal, 6);

        actions.set_homogeneous(true);

        let fetch_button =
            create_action_button("Fetch", "view-refresh-symbolic", "Fetch remote changes");

        let pull_button = create_action_button(
            "Pull",
            "go-down-symbolic",
            "Pull upstream changes (fast-forward only)",
        );

        let push_button = create_action_button("Push", "go-up-symbolic", "Push local commits");

        actions.append(&fetch_button);
        actions.append(&pull_button);
        actions.append(&push_button);

        widget.append(&branch_row);
        widget.append(&actions);

        let toolbar = Self {
            widget,
            refresh_button,
            fetch_button,
            pull_button,
            push_button,
            branch_label,
            tracking_label,
            state: Rc::new(ToolbarState::default()),
        };

        toolbar.update_controls();

        toolbar
    }

    /// Updates branch and remote action availability.
    pub fn update(&self, status: &RepositoryStatus) {
        let branch = if status.detached {
            match &status.head {
                Some(head) => {
                    let short: String = head.chars().take(7).collect();

                    format!("Detached HEAD ({short})")
                }

                None => String::from("Detached HEAD"),
            }
        } else {
            status
                .branch
                .clone()
                .unwrap_or_else(|| String::from("Unknown"))
        };

        self.branch_label.set_label(&branch);
        self.branch_label.set_tooltip_text(Some(&branch));

        let tracking = match (status.ahead, status.behind) {
            (Some(ahead), Some(behind)) => {
                format!("↓ {behind}  ↑ {ahead}")
            }

            _ if status.upstream.is_some() => String::from("↓ ?  ↑ ?"),

            _ => String::from("No upstream"),
        };

        self.tracking_label.set_label(&tracking);

        let tooltip = match &status.upstream {
            Some(upstream) => {
                format!("Tracking {upstream}")
            }

            None => String::from("No upstream branch configured"),
        };

        self.tracking_label.set_tooltip_text(Some(&tooltip));

        self.state
            .available
            .set(ActionAvailability::from_status(status));

        self.update_tooltips(status);
        self.update_controls();
    }

    /// Globally enables or disables remote operations.
    ///
    /// Individual action availability is preserved.
    pub fn set_network_enabled(&self, enabled: bool) {
        self.state.network_enabled.set(enabled);

        self.update_controls();
    }

    /// Sets toolbar sensitivity during Git operations.
    pub fn set_busy(&self, busy: bool) {
        self.state.busy.set(busy);

        self.update_controls();
    }

    /// Displays a repository status error.
    pub fn show_error(&self) {
        self.branch_label.set_label("Unavailable");
        self.tracking_label.set_label("");

        self.branch_label.set_tooltip_text(None);
        self.tracking_label.set_tooltip_text(None);

        self.state.available.set(ActionAvailability::default());

        self.update_controls();
    }

    /// Synchronizes button sensitivity.
    fn update_controls(&self) {
        let busy = self.state.busy.get();

        let network_enabled = self.state.network_enabled.get();

        let available = self.state.available.get();

        let enabled = !busy && network_enabled;

        self.refresh_button.set_sensitive(!busy);

        self.fetch_button.set_sensitive(enabled && available.fetch);

        self.pull_button.set_sensitive(enabled && available.pull);

        self.push_button.set_sensitive(enabled && available.push);
    }

    /// Explains why certain operations are unavailable.
    fn update_tooltips(&self, status: &RepositoryStatus) {
        let pull_tooltip = if status.detached {
            "Cannot pull while HEAD is detached"
        } else if status.initial {
            "Repository has no commits yet"
        } else if status.conflict_count() > 0 {
            "Resolve merge conflicts before pulling"
        } else if status.upstream.is_none() {
            "No upstream branch configured"
        } else {
            "Pull upstream changes (fast-forward only)"
        };

        self.pull_button.set_tooltip_text(Some(pull_tooltip));

        let push_tooltip = if status.detached {
            "Cannot push while HEAD is detached"
        } else if status.initial {
            "Create the first commit before pushing"
        } else if status.upstream.is_none() {
            "Push using configured Git remote settings"
        } else {
            "Push local commits"
        };

        self.push_button.set_tooltip_text(Some(push_tooltip));
    }
}

/// Creates a native action button with icon and label.
fn create_action_button(label: &str, icon_name: &str, tooltip: &str) -> Button {
    let button = Button::new();

    let content = GtkBox::new(Orientation::Horizontal, 4);

    content.set_halign(Align::Center);

    let icon = Image::from_icon_name(icon_name);
    let label = Label::new(Some(label));

    content.append(&icon);
    content.append(&label);

    button.set_child(Some(&content));
    button.set_tooltip_text(Some(tooltip));
    button.set_sensitive(false);

    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_repository_actions() {
        let status = RepositoryStatus {
            branch: Some("main".into()),
            upstream: Some("origin/main".into()),
            ..Default::default()
        };

        let available = ActionAvailability::from_status(&status);

        assert!(available.fetch);
        assert!(available.pull);
        assert!(available.push);
    }

    #[test]
    fn detached_head_actions() {
        let status = RepositoryStatus {
            detached: true,
            ..Default::default()
        };

        let available = ActionAvailability::from_status(&status);

        assert!(available.fetch);
        assert!(!available.pull);
        assert!(!available.push);
    }

    #[test]
    fn repository_without_upstream() {
        let status = RepositoryStatus {
            branch: Some("main".into()),
            ..Default::default()
        };

        let available = ActionAvailability::from_status(&status);

        assert!(available.fetch);
        assert!(!available.pull);
        assert!(available.push);
    }

    #[test]
    fn initial_repository_actions() {
        let status = RepositoryStatus {
            initial: true,
            branch: Some("main".into()),
            ..Default::default()
        };

        let available = ActionAvailability::from_status(&status);

        assert!(available.fetch);
        assert!(!available.pull);
        assert!(!available.push);
    }

    #[test]
    fn merge_conflict_blocks_pull() {
        use std::path::PathBuf;

        use crate::git::status::{ChangeKind, FileChange};

        let status = RepositoryStatus {
            branch: Some("main".into()),
            upstream: Some("origin/main".into()),

            changes: vec![FileChange {
                path: PathBuf::from("README.md"),
                original_path: None,
                kind: ChangeKind::Unmerged,
                index_status: 'U',
                worktree_status: 'U',
            }],

            ..Default::default()
        };

        let available = ActionAvailability::from_status(&status);

        assert!(available.fetch);
        assert!(!available.pull);
    }

    #[test]
    fn unavailable_repository_actions() {
        let available = ActionAvailability::default();

        assert!(!available.fetch);
        assert!(!available.pull);
        assert!(!available.push);
    }
}
