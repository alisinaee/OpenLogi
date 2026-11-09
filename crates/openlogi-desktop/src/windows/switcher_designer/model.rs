//! The designer's draft layout, its selection and its undo history. Pure data:
//! no GPUI and no I/O, so every rule here is unit-tested directly.

use std::mem;

use openlogi_core::switcher_layout::{LayoutError, SwitcherLayout};

/// Most undo steps kept.
pub const HISTORY_CAP: usize = 200;

/// What the designer has selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    /// Nothing.
    None,
    /// A row, by id.
    Row(u16),
    /// A tile, by its row's id and its index in that row's own tiles.
    Tile(u16, usize),
}

/// The draft layout the designer edits, with its undo and redo steps.
#[derive(Clone, Debug)]
pub struct DesignerModel {
    draft: SwitcherLayout,
    history: Vec<SwitcherLayout>,
    future: Vec<SwitcherLayout>,
    selection: Selection,
}

impl DesignerModel {
    /// A model editing `draft`, with nothing selected and no history.
    #[must_use]
    pub const fn new(draft: SwitcherLayout) -> Self {
        Self {
            draft,
            history: Vec::new(),
            future: Vec::new(),
            selection: Selection::None,
        }
    }

    /// The layout being edited.
    #[must_use]
    pub const fn draft(&self) -> &SwitcherLayout {
        &self.draft
    }

    /// The current selection.
    #[must_use]
    pub const fn selection(&self) -> Selection {
        self.selection
    }

    /// Select `selection`.
    pub const fn select(&mut self, selection: Selection) {
        self.selection = selection;
    }

    /// Run `edit` on the draft. The core's edit operations are transactional,
    /// so a rejected edit leaves the draft as it was and adds no undo step. A
    /// successful edit that changed the draft adds one undo step and clears redo.
    ///
    /// # Errors
    ///
    /// Returns the rule the edit broke.
    pub fn apply<T>(
        &mut self,
        edit: impl FnOnce(&mut SwitcherLayout) -> Result<T, LayoutError>,
    ) -> Result<T, LayoutError> {
        let before = self.draft.clone();
        let out = edit(&mut self.draft)?;
        if self.draft != before {
            self.history.push(before);
            if self.history.len() > HISTORY_CAP {
                self.history.remove(0);
            }
            self.future.clear();
            self.clamp_selection();
        }
        Ok(out)
    }

    /// Whether an edit can be undone.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Whether an undone edit can be redone.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Step back one edit. Returns whether there was one to undo.
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.history.pop() else {
            return false;
        };
        self.future.push(mem::replace(&mut self.draft, previous));
        self.clamp_selection();
        true
    }

    /// Step forward again. Returns whether there was one to redo.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.future.pop() else {
            return false;
        };
        self.history.push(mem::replace(&mut self.draft, next));
        self.clamp_selection();
        true
    }

    /// Drop the selection when it names a row or tile the draft no longer has.
    fn clamp_selection(&mut self) {
        self.selection = match self.selection {
            Selection::Row(id) if self.draft.rows.iter().any(|row| row.id == id) => {
                Selection::Row(id)
            }
            Selection::Tile(id, index)
                if self
                    .draft
                    .rows
                    .iter()
                    .any(|row| row.id == id && index < row.tiles.len()) =>
            {
                Selection::Tile(id, index)
            }
            _ => Selection::None,
        };
    }
}
