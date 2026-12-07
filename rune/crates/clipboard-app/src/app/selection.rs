//! Stable-id multi-selection, selection cascade and status reporting.

use std::collections::HashSet;

use crate::State;

impl State {
    /// Multi-select operations (F-multi). All of them key by stable row id, never by index: a
    /// virtualized row's index is only where it sat when the handler was built.
    pub(crate) fn toggle_selected_id(&mut self, id: &str) {
        if !self.selected_ids.remove(id) {
            self.selected_ids.insert(id.to_owned());
        }
    }

    pub(crate) fn clear_selected_ids(&mut self) {
        self.selected_ids.clear();
    }

    /// Read-only view of the checked ids, newest-first is intentionally NOT promised here: a
    /// HashSet has no order. The released app's paste queue order is not part of this preview.
    pub(crate) fn selected_ids(&self) -> &HashSet<String> {
        &self.selected_ids
    }

    /// F44: read-only view of the ignored-application patterns for the settings card. The list is
    /// seeded from `default_password_manager_apps()` and intentionally has no editor in the preview.
    pub(crate) fn ignored_apps(&self) -> &[String] {
        &self.ignored_apps
    }

    /// Ctrl/Cmd+A: check every currently loaded row (search/filter results included).
    pub(crate) fn select_all_ids(&mut self) {
        self.selected_ids = self
            .rows
            .iter()
            .map(|row| row.id.clone())
            .collect::<HashSet<_>>();
    }

    /// Whether the given row is checked; view.rs uses it for the row highlight.
    pub(crate) fn is_selected_id(&self, id: &str) -> bool {
        self.selected_ids.contains(id)
    }

    pub(crate) fn report(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {}
            Err(error) => self.last_action = Some(format!("error: {error}")),
        }
    }

    /// Clears the whole selection cascade in one place: the single-row index, the batch id set,
    /// the loaded detail and its overlay flag, the parsed file entries, and the image preview.
    /// Every path that drops the current selection must use this so no branch can forget one of
    /// the fields (the query-failure and single-row delete paths used to leave `selected` and
    /// `selected_ids` populated respectively).
    pub(crate) fn clear_selection_cascade(&mut self) {
        self.selected = None;
        self.selected_ids.clear();
        self.detail = None;
        self.detail_open = false;
        self.media.files.clear();
        self.clear_image_preview();
    }
}
