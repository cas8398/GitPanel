use gtk::prelude::*;
use gtk::{
    ApplicationWindow, Box as GtkBox, Button, HeaderBar, Label, Orientation, PolicyType,
    ScrolledWindow, Separator, TextBuffer, TextTag, TextView, ToggleButton, Window, WrapMode,
};

use crate::git::diff::{DiffMode, FileDiff};
use crate::git::status::FileChange;

const DEFAULT_WIDTH: i32 = 860;
const DEFAULT_HEIGHT: i32 = 600;

const MAX_HIGHLIGHT_LINES: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Added,
    Removed,
    Hunk,
    Metadata,
    Context,
}

#[derive(Default)]
struct RenderedDiff {
    text: String,
    highlights: Vec<(i32, i32, LineKind)>,
    offset: i32,
    line_count: usize,
}

impl RenderedDiff {
    fn push(&mut self, text: &str, kind: LineKind) {
        let length = text.chars().count() as i32;
        let next_offset = self.offset + length;

        if self.line_count < MAX_HIGHLIGHT_LINES && kind != LineKind::Context {
            self.highlights.push((self.offset, next_offset, kind));
        }

        self.text.push_str(text);
        self.offset = next_offset;
        self.line_count += 1;
    }
}

struct CleanDiff {
    rendered: RenderedDiff,
    additions: usize,
    deletions: usize,
}

/// Reads the latest diff preference from the
/// parent repository window.
///
/// Runtime state format:
/// (automatic_refresh, raw_diff)
fn preferred_raw_diff(parent: &ApplicationWindow) -> bool {
    parent
        .lookup_action("runtime-preferences")
        .and_then(|action| action.state())
        .and_then(|state| state.get::<(bool, bool)>())
        .map(|(_, raw_diff)| raw_diff)
        .unwrap_or(false)
}

/// Determines the initial display mode.
///
/// Raw mode is mandatory when the diff cannot
/// be represented safely in clean mode.
fn initial_raw_mode(clean_available: bool, raw_preferred: bool) -> bool {
    raw_preferred || !clean_available
}

/// Opens a native, read-only diff window.
pub fn show(parent: &ApplicationWindow, change: &FileChange, mode: DiffMode, diff: &FileDiff) {
    let path = change.path.to_string_lossy();

    let filename = change
        .path
        .file_name()
        .unwrap_or_else(|| change.path.as_os_str())
        .to_string_lossy();

    let window = Window::builder()
        .title(format!("{filename} — GitPanel"))
        .transient_for(parent)
        .destroy_with_parent(true)
        .default_width(DEFAULT_WIDTH)
        .default_height(DEFAULT_HEIGHT)
        .resizable(true)
        .modal(false)
        .build();

    if let Some(application) = parent.application() {
        window.set_application(Some(&application));
    }

    // Prepare both rendering modes from
    // the same immutable Git diff snapshot.
    let clean = render_clean(&diff.text);
    let raw = render_raw(&diff.text);
    let truncated = diff.truncated;

    // Read the current runtime preference.
    let raw_preferred = preferred_raw_diff(parent);

    let show_raw = initial_raw_mode(clean.is_some(), raw_preferred);

    // Native window header.
    let header = HeaderBar::new();

    let title = Label::new(Some("Diff Viewer"));

    title.add_css_class("title");

    header.set_title_widget(Some(&title));

    window.set_titlebar(Some(&header));

    let content = GtkBox::new(Orientation::Vertical, 0);

    // File information.
    let information = GtkBox::new(Orientation::Vertical, 4);

    information.set_margin_top(12);
    information.set_margin_bottom(12);
    information.set_margin_start(12);
    information.set_margin_end(12);

    let filename_row = GtkBox::new(Orientation::Horizontal, 8);

    let filename_label = Label::new(Some(&filename));

    filename_label.set_xalign(0.0);
    filename_label.set_hexpand(true);
    filename_label.add_css_class("title-3");

    filename_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

    filename_row.append(&filename_label);

    // Addition and deletion counters.
    if let Some(clean) = clean.as_ref() {
        let added = Label::new(Some(&format!("+{}", clean.additions)));

        added.add_css_class("status-added");
        added.add_css_class("heading");

        let removed = Label::new(Some(&format!("−{}", clean.deletions)));

        removed.add_css_class("status-deleted");
        removed.add_css_class("heading");

        if truncated {
            added.set_tooltip_text(Some("Additions in the available diff output"));

            removed.set_tooltip_text(Some("Deletions in the available diff output"));
        }

        filename_row.append(&added);
        filename_row.append(&removed);
    }

    let path_label = Label::new(Some(&path));

    path_label.set_xalign(0.0);
    path_label.set_selectable(true);
    path_label.add_css_class("dim-label");

    path_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);

    path_label.set_tooltip_text(Some(&path));

    // Display mode controls.
    let mode_row = GtkBox::new(Orientation::Horizontal, 8);

    let mode_label = Label::new(Some(mode_description(mode)));

    mode_label.set_xalign(0.0);
    mode_label.set_hexpand(true);
    mode_label.add_css_class("dim-label");

    let raw_toggle = ToggleButton::with_label("Raw diff");

    // Respect the application preference.
    raw_toggle.set_active(show_raw);

    // Disable switching when clean mode
    // cannot represent this diff.
    raw_toggle.set_sensitive(clean.is_some());

    if clean.is_some() {
        raw_toggle.set_tooltip_text(Some("Switch between clean and raw Git output"));
    } else {
        raw_toggle.set_tooltip_text(Some("Raw output is required for this diff format"));
    }

    mode_row.append(&mode_label);
    mode_row.append(&raw_toggle);

    information.append(&filename_row);
    information.append(&path_label);
    information.append(&mode_row);

    content.append(&information);

    content.append(&Separator::new(Orientation::Horizontal));

    // Read-only native text viewer.
    let buffer = TextBuffer::new(None);

    let text_view = TextView::builder()
        .buffer(&buffer)
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(WrapMode::None)
        .left_margin(12)
        .right_margin(12)
        .top_margin(10)
        .bottom_margin(10)
        .hexpand(true)
        .vexpand(true)
        .build();

    text_view.add_css_class("diff-view");

    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Automatic)
        .vscrollbar_policy(PolicyType::Automatic)
        .hexpand(true)
        .vexpand(true)
        .child(&text_view)
        .build();

    content.append(&scrolled);

    content.append(&Separator::new(Orientation::Horizontal));

    // Footer.
    let footer = GtkBox::new(Orientation::Horizontal, 8);

    footer.set_margin_top(8);
    footer.set_margin_bottom(8);
    footer.set_margin_start(12);
    footer.set_margin_end(12);

    let footer_label = Label::new(None);

    footer_label.set_xalign(0.0);
    footer_label.set_hexpand(true);

    footer_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

    if truncated {
        footer_label.add_css_class("warning");
    } else {
        footer_label.add_css_class("dim-label");
    }

    let close_button = Button::with_label("Close");

    {
        let weak_window = window.downgrade();

        close_button.connect_clicked(move |_| {
            if let Some(window) = weak_window.upgrade() {
                window.close();
            }
        });
    }

    footer.append(&footer_label);
    footer.append(&close_button);

    content.append(&footer);

    // Render the preferred initial display mode.
    update_display(
        &buffer,
        &footer_label,
        clean.as_ref(),
        &raw,
        show_raw,
        truncated,
    );

    // Manual switching applies only to this
    // diff window, without changing preferences.
    {
        let weak_buffer = buffer.downgrade();
        let weak_footer = footer_label.downgrade();

        raw_toggle.connect_toggled(move |button| {
            let Some(buffer) = weak_buffer.upgrade() else {
                return;
            };

            let Some(footer) = weak_footer.upgrade() else {
                return;
            };

            update_display(
                &buffer,
                &footer,
                clean.as_ref(),
                &raw,
                button.is_active(),
                truncated,
            );
        });
    }

    window.set_child(Some(&content));

    window.present();
}

/// Updates the displayed diff mode.
fn update_display(
    buffer: &TextBuffer,
    footer: &Label,
    clean: Option<&CleanDiff>,
    raw: &RenderedDiff,
    show_raw: bool,
    truncated: bool,
) {
    let rendered = if !show_raw {
        clean.map(|clean| &clean.rendered).unwrap_or(raw)
    } else {
        raw
    };

    if rendered.text.is_empty() {
        buffer.set_text("No differences to display.");
    } else {
        apply_rendered_diff(buffer, rendered);
    }

    let mut description = match (show_raw, clean) {
        (false, Some(clean)) => {
            format!(
                "{} additions · {} deletions",
                clean.additions, clean.deletions,
            )
        }

        _ => String::from("Raw unified diff"),
    };

    if truncated {
        description.push_str(" · Display limit reached");
    }

    if rendered.line_count > MAX_HIGHLIGHT_LINES {
        description.push_str(" · Partial highlighting");
    }

    footer.set_label(&description);
    footer.set_tooltip_text(Some(&description));
}

/// Renders a standard unified diff without
/// unnecessary Git metadata.
///
/// Combined diffs and metadata-only changes
/// fall back to the original Git output.
fn render_clean(text: &str) -> Option<CleanDiff> {
    let mut rendered = RenderedDiff::default();

    let mut additions = 0;
    let mut deletions = 0;

    let mut old_line: usize = 0;
    let mut new_line: usize = 0;

    let mut hunk_count = 0;
    let mut file_count = 0;

    let mut in_hunk = false;

    rendered.push("    Old     New  Content\n\n", LineKind::Metadata);

    for line in text.split_inclusive('\n') {
        // Combined conflict diffs require raw mode.
        if line.starts_with("diff --cc ")
            || line.starts_with("diff --combined ")
            || line.starts_with("@@@")
        {
            return None;
        }

        // Preserve multi-file output in raw mode.
        if line.starts_with("diff --git ") {
            file_count += 1;

            if file_count > 1 {
                return None;
            }

            in_hunk = false;

            continue;
        }

        // Parse hunk line numbers.
        if line.starts_with("@@ ") {
            let (old_start, new_start) = parse_hunk_header(line)?;

            old_line = old_start;
            new_line = new_start;

            if hunk_count > 0 {
                rendered.push("\n                 ⋯\n\n", LineKind::Hunk);
            }

            hunk_count += 1;
            in_hunk = true;

            continue;
        }

        // Skip metadata before the first hunk.
        if !in_hunk {
            continue;
        }

        match line.as_bytes().first().copied() {
            Some(b'+') => {
                rendered.push(&numbered_line(None, Some(new_line), line), LineKind::Added);

                new_line = new_line.checked_add(1)?;
                additions += 1;
            }

            Some(b'-') => {
                rendered.push(
                    &numbered_line(Some(old_line), None, line),
                    LineKind::Removed,
                );

                old_line = old_line.checked_add(1)?;
                deletions += 1;
            }

            Some(b' ') => {
                rendered.push(
                    &numbered_line(Some(old_line), Some(new_line), line),
                    LineKind::Context,
                );

                old_line = old_line.checked_add(1)?;
                new_line = new_line.checked_add(1)?;
            }

            Some(b'\\') if line.starts_with("\\ No newline") => {
                rendered.push(&format!("                 {line}"), LineKind::Metadata);
            }

            // Unknown format: preserve raw output.
            _ => return None,
        }
    }

    // Binary, rename-only, mode-only, empty,
    // and metadata-only diffs use raw mode.
    if hunk_count == 0 {
        return None;
    }

    Some(CleanDiff {
        rendered,
        additions,
        deletions,
    })
}

/// Extracts old and new starting line numbers.
///
/// Example: @@ -10,4 +12,6 @@
fn parse_hunk_header(line: &str) -> Option<(usize, usize)> {
    let mut parts = line.split_whitespace();

    if parts.next()? != "@@" {
        return None;
    }

    let old = parse_range_start(parts.next()?, '-')?;

    let new = parse_range_start(parts.next()?, '+')?;

    if parts.next()? != "@@" {
        return None;
    }

    Some((old, new))
}

fn parse_range_start(range: &str, prefix: char) -> Option<usize> {
    let range = range.strip_prefix(prefix)?;

    let start = range.split(',').next()?;

    start.parse::<usize>().ok()
}

/// Formats one line with old and new line numbers.
fn numbered_line(old: Option<usize>, new: Option<usize>, line: &str) -> String {
    let old = old.map(|number| number.to_string()).unwrap_or_default();

    let new = new.map(|number| number.to_string()).unwrap_or_default();

    format!("{old:>7} {new:>7}  {line}")
}

/// Preserves the original Git diff output.
fn render_raw(text: &str) -> RenderedDiff {
    let mut rendered = RenderedDiff::default();

    let mut prefix_width = 0;

    for line in text.split_inclusive('\n') {
        let kind = classify_line(line, &mut prefix_width);

        rendered.push(line, kind);
    }

    rendered
}

/// Applies rendered text and diff highlighting.
fn apply_rendered_diff(buffer: &TextBuffer, rendered: &RenderedDiff) {
    let added = get_or_create_tag(buffer, "diff-added", "#166534", "#dcfce7");

    let removed = get_or_create_tag(buffer, "diff-removed", "#991b1b", "#fee2e2");

    let hunk = get_or_create_tag(buffer, "diff-hunk", "#1e40af", "#dbeafe");

    let metadata = get_or_create_tag(buffer, "diff-metadata", "#475569", "#e2e8f0");

    buffer.set_text(&rendered.text);

    for &(start, end, kind) in &rendered.highlights {
        let tag = match kind {
            LineKind::Added => &added,
            LineKind::Removed => &removed,
            LineKind::Hunk => &hunk,
            LineKind::Metadata => &metadata,
            LineKind::Context => continue,
        };

        let start = buffer.iter_at_offset(start);
        let end = buffer.iter_at_offset(end);

        buffer.apply_tag(tag, &start, &end);
    }

    buffer.place_cursor(&buffer.start_iter());
}

/// Reuses existing text tags when switching modes.
fn get_or_create_tag(
    buffer: &TextBuffer,
    name: &str,
    foreground: &str,
    background: &str,
) -> TextTag {
    let table = buffer.tag_table();

    if let Some(tag) = table.lookup(name) {
        return tag;
    }

    let tag = TextTag::builder()
        .name(name)
        .foreground(foreground)
        .background(background)
        .build();

    table.add(&tag);

    tag
}

/// Classifies standard and combined raw diff lines.
fn classify_line(line: &str, prefix_width: &mut usize) -> LineKind {
    if line.starts_with("diff ") {
        *prefix_width = 0;

        return LineKind::Metadata;
    }

    if line.starts_with("@@") {
        let markers = line.bytes().take_while(|byte| *byte == b'@').count();

        *prefix_width = markers.saturating_sub(1);

        return LineKind::Hunk;
    }

    if *prefix_width == 0 {
        return LineKind::Metadata;
    }

    if line.starts_with("\\ No newline") {
        return LineKind::Metadata;
    }

    let bytes = line.as_bytes();

    let Some(prefix) = bytes.get(..*prefix_width) else {
        return LineKind::Context;
    };

    if !prefix
        .iter()
        .all(|byte| matches!(*byte, b' ' | b'+' | b'-'))
    {
        return LineKind::Context;
    }

    let added = prefix.contains(&b'+');
    let removed = prefix.contains(&b'-');

    match (added, removed) {
        (true, false) => LineKind::Added,
        (false, true) => LineKind::Removed,
        _ => LineKind::Context,
    }
}

fn mode_description(mode: DiffMode) -> &'static str {
    match mode {
        DiffMode::Staged => "Staged changes",
        DiffMode::Unstaged => "Working tree changes",
        DiffMode::Conflict => "Merge conflict",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_added_line() {
        let mut width = 1;

        assert_eq!(classify_line("+new line", &mut width), LineKind::Added,);
    }

    #[test]
    fn classify_removed_line() {
        let mut width = 1;

        assert_eq!(classify_line("-old line", &mut width), LineKind::Removed,);
    }

    #[test]
    fn classify_context_line() {
        let mut width = 1;

        assert_eq!(classify_line(" unchanged", &mut width), LineKind::Context,);
    }

    #[test]
    fn classify_file_header() {
        let mut width = 0;

        assert_eq!(
            classify_line("+++ b/README.md", &mut width),
            LineKind::Metadata,
        );
    }

    #[test]
    fn classify_hunk_header() {
        let mut width = 0;

        assert_eq!(classify_line("@@ -1,3 +1,4 @@", &mut width), LineKind::Hunk,);

        assert_eq!(width, 1);
    }

    #[test]
    fn classify_combined_diff() {
        let mut width = 0;

        classify_line("@@@ -1,3 -1,3 +1,4 @@@", &mut width);

        assert_eq!(width, 2);

        assert_eq!(classify_line("++new line", &mut width), LineKind::Added,);

        assert_eq!(classify_line("--old line", &mut width), LineKind::Removed,);
    }

    #[test]
    fn classify_added_content_with_plus_signs() {
        let mut width = 1;

        assert_eq!(classify_line("+++ content", &mut width), LineKind::Added,);
    }

    #[test]
    fn reset_hunk_on_new_file() {
        let mut width = 1;

        classify_line("diff --git a/file.md b/file.md", &mut width);

        assert_eq!(width, 0);
    }

    #[test]
    fn clean_new_file() {
        let text = concat!(
            "diff --git a/.gitignore b/.gitignore\n",
            "new file mode 100644\n",
            "index 0000000..ea8c4bf\n",
            "--- /dev/null\n",
            "+++ b/.gitignore\n",
            "@@ -0,0 +1 @@\n",
            "+/target\n",
        );

        let clean = render_clean(text).unwrap();

        assert_eq!(clean.additions, 1);
        assert_eq!(clean.deletions, 0);

        assert!(
            clean
                .rendered
                .text
                .contains(&numbered_line(None, Some(1), "+/target\n",),)
        );

        assert!(!clean.rendered.text.contains("index 0000000"));

        assert!(!clean.rendered.text.contains("new file mode"));
    }

    #[test]
    fn clean_modified_file() {
        let text = concat!(
            "@@ -5,2 +5,2 @@\n",
            " unchanged\n",
            "-old text\n",
            "+new text\n",
        );

        let clean = render_clean(text).unwrap();

        assert_eq!(clean.additions, 1);
        assert_eq!(clean.deletions, 1);

        assert!(
            clean
                .rendered
                .text
                .contains(&numbered_line(Some(6), None, "-old text\n",),)
        );

        assert!(
            clean
                .rendered
                .text
                .contains(&numbered_line(None, Some(6), "+new text\n",),)
        );
    }

    #[test]
    fn clean_multiple_hunks() {
        let text = concat!(
            "@@ -1 +1 @@\n",
            "-old\n",
            "+new\n",
            "@@ -40 +50 @@\n",
            "-before\n",
            "+after\n",
        );

        let clean = render_clean(text).unwrap();

        assert_eq!(clean.additions, 2);
        assert_eq!(clean.deletions, 2);

        assert!(clean.rendered.text.contains("⋯"));

        assert!(
            clean
                .rendered
                .text
                .contains(&numbered_line(Some(40), None, "-before\n",),)
        );

        assert!(
            clean
                .rendered
                .text
                .contains(&numbered_line(None, Some(50), "+after\n",),)
        );
    }

    #[test]
    fn metadata_only_uses_raw_mode() {
        let text = concat!(
            "diff --git a/file b/file\n",
            "old mode 100644\n",
            "new mode 100755\n",
        );

        assert!(render_clean(text).is_none());
    }

    #[test]
    fn combined_diff_uses_raw_mode() {
        let text = concat!(
            "diff --cc README.md\n",
            "@@@ -1,2 -1,2 +1,3 @@@\n",
            "++new text\n",
        );

        assert!(render_clean(text).is_none());
    }

    #[test]
    fn multiple_files_use_raw_mode() {
        let text = concat!(
            "diff --git a/a.md b/a.md\n",
            "@@ -1 +1 @@\n",
            "-old\n",
            "+new\n",
            "diff --git a/b.md b/b.md\n",
            "@@ -1 +1 @@\n",
            "-old\n",
            "+new\n",
        );

        assert!(render_clean(text).is_none());
    }

    #[test]
    fn preserve_missing_newline_marker() {
        let text = concat!(
            "@@ -1 +1 @@\n",
            "-old\n",
            "+new\n",
            "\\ No newline at end of file\n",
        );

        let clean = render_clean(text).unwrap();

        assert!(clean.rendered.text.contains("\\ No newline at end of file"));
    }

    #[test]
    fn reject_invalid_hunk_header() {
        assert!(parse_hunk_header("@@ invalid @@").is_none());
    }

    // Runtime preference tests.

    #[test]
    fn clean_mode_by_default() {
        assert!(!initial_raw_mode(true, false));
    }

    #[test]
    fn respect_raw_diff_preference() {
        assert!(initial_raw_mode(true, true));
    }

    #[test]
    fn force_raw_when_clean_unavailable() {
        assert!(initial_raw_mode(false, false));
        assert!(initial_raw_mode(false, true));
    }
}
