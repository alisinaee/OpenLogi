//! The designer's draft layout, its selection and its undo history. Pure data:
//! no GPUI and no I/O, so every rule here is unit-tested directly.

use std::mem;

use openlogi_core::switcher_layout::{LayoutError, SwitcherLayout, SwitcherPage, validate_pages};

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

/// Every page of the switcher as the designer holds it: the layouts, the names
/// of the pages after the first, and the page being edited.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PageSet {
    /// One layout per page, the first page first.
    layouts: Vec<SwitcherLayout>,
    /// The name of each page; the first is always empty.
    names: Vec<String>,
    /// The page being edited.
    current: usize,
}

/// The pages the designer edits, with one undo and redo history for the whole
/// list, so undo also brings back a removed page.
#[derive(Clone, Debug)]
pub struct DesignerModel {
    pages: PageSet,
    history: Vec<PageSet>,
    future: Vec<PageSet>,
    selection: Selection,
}

impl DesignerModel {
    /// A model editing `draft` as its only page, with nothing selected and no history.
    #[cfg(test)]
    #[must_use]
    pub fn new(draft: SwitcherLayout) -> Self {
        Self::with_pages(draft, Vec::new())
    }

    /// A model editing `first` and the pages after it.
    #[must_use]
    pub fn with_pages(first: SwitcherLayout, extra: Vec<SwitcherPage>) -> Self {
        let mut layouts = vec![first];
        let mut names = vec![String::new()];
        for (index, page) in extra.into_iter().enumerate() {
            let name = if page.name == "Page {number}" {
                format!("Page {}", index + 2)
            } else {
                page.name
            };
            names.push(name);
            layouts.push(page.layout);
        }
        Self {
            pages: PageSet {
                layouts,
                names,
                current: 0,
            },
            history: Vec::new(),
            future: Vec::new(),
            selection: Selection::None,
        }
    }

    /// The layout of the page being edited.
    #[must_use]
    pub fn draft(&self) -> &SwitcherLayout {
        &self.pages.layouts[self.pages.current]
    }

    /// The first page and the pages after it, as they are stored.
    #[must_use]
    pub fn stored(&self) -> (SwitcherLayout, Vec<SwitcherPage>) {
        let extra = self
            .pages
            .layouts
            .iter()
            .zip(&self.pages.names)
            .skip(1)
            .map(|(layout, name)| SwitcherPage {
                name: name.clone(),
                layout: layout.clone(),
            })
            .collect();
        (self.pages.layouts[0].clone(), extra)
    }

    /// The page names, the first being empty.
    #[must_use]
    pub fn page_names(&self) -> &[String] {
        &self.pages.names
    }

    /// How many tiles page `index` holds, 0 for an unknown page.
    #[must_use]
    pub fn tile_count(&self, index: usize) -> usize {
        self.pages.layouts.get(index).map_or(0, |layout| {
            layout.rows.iter().map(|row| row.tiles.len()).sum()
        })
    }

    /// The index of the page being edited.
    #[must_use]
    pub const fn current_page(&self) -> usize {
        self.pages.current
    }

    /// The layouts of every page but the one being edited, in page order.
    pub fn other_layouts(&self) -> impl Iterator<Item = &SwitcherLayout> {
        let current = self.pages.current;
        self.pages
            .layouts
            .iter()
            .enumerate()
            .filter(move |(index, _)| *index != current)
            .map(|(_, layout)| layout)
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

    /// Edit page `index` instead. Not an edit: it adds no undo step.
    pub fn show_page(&mut self, index: usize) {
        if index < self.pages.layouts.len() && index != self.pages.current {
            self.pages.current = index;
            self.selection = Selection::None;
        }
    }

    /// Add a page named `name` after the others, inheriting the first page's
    /// grid and presentation settings, and show it.
    ///
    /// # Errors
    ///
    /// Returns the rule the new page list breaks; nothing changes then.
    pub fn add_page(&mut self, name: String) -> Result<(), LayoutError> {
        self.change_pages(|pages| {
            let mut next = SwitcherLayout::default_layout();
            if let Some(first) = pages.layouts.first() {
                next.cell = first.cell;
                next.columns = first.columns;
                next.labels = first.labels;
                next.titles = first.titles;
                next.presentation = first.presentation;
                next.full_scale = first.full_scale;
                next.start = first.start;
                next.never_show.clone_from(&first.never_show);
            }
            pages.layouts.push(next);
            pages.names.push(name);
            pages.current = pages.layouts.len() - 1;
        })
    }

    /// Rename the page at `index`, which is not the first.
    ///
    /// # Errors
    ///
    /// Returns the rule the new name breaks; nothing changes then.
    pub fn rename_page(&mut self, index: usize, name: String) -> Result<(), LayoutError> {
        if index == 0 || index >= self.pages.names.len() {
            return Err(LayoutError::UnknownPage);
        }
        self.change_pages(|pages| pages.names[index] = name)
    }

    /// Remove the page at `index`, which is not the first.
    ///
    /// # Errors
    ///
    /// Returns an error when there is no such page.
    pub fn remove_page(&mut self, index: usize) -> Result<(), LayoutError> {
        if index == 0 || index >= self.pages.names.len() {
            return Err(LayoutError::UnknownPage);
        }
        self.change_pages(|pages| {
            pages.layouts.remove(index);
            pages.names.remove(index);
            if index < pages.current {
                pages.current -= 1;
            }
            pages.current = pages.current.min(pages.layouts.len() - 1);
        })
    }

    /// Copy the page at `index` under `name`, right after it, and show the copy.
    ///
    /// # Errors
    ///
    /// Returns an error when there is no such page, or the rule the new page
    /// list breaks (too many pages, a bad name); nothing changes then.
    pub fn duplicate_page(&mut self, index: usize, name: String) -> Result<(), LayoutError> {
        if index >= self.pages.layouts.len() {
            return Err(LayoutError::UnknownPage);
        }
        self.change_pages(|pages| {
            let copy = pages.layouts[index].clone();
            pages.layouts.insert(index + 1, copy);
            pages.names.insert(index + 1, name);
            pages.current = index + 1;
        })
    }

    /// Move the page at `from` to position `to`. The first page stays first, so
    /// neither index may be 0. The page being shown stays shown.
    ///
    /// # Errors
    ///
    /// Returns an error when either index is not a page after the first.
    pub fn move_page(&mut self, from: usize, to: usize) -> Result<(), LayoutError> {
        let count = self.pages.layouts.len();
        if from == 0 || to == 0 || from >= count || to >= count {
            return Err(LayoutError::UnknownPage);
        }
        self.change_pages(|pages| {
            let layout = pages.layouts.remove(from);
            let name = pages.names.remove(from);
            pages.layouts.insert(to, layout);
            pages.names.insert(to, name);
            pages.current = if pages.current == from {
                to
            } else if from < pages.current && pages.current <= to {
                pages.current - 1
            } else if to <= pages.current && pages.current < from {
                pages.current + 1
            } else {
                pages.current
            };
        })
    }

    /// Replace every page with `first` and the pages after it, as one undo
    /// step, and show the first page.
    ///
    /// # Errors
    ///
    /// Returns the rule `first` or `extra` breaks; nothing changes then.
    pub fn load_pages(
        &mut self,
        first: SwitcherLayout,
        extra: Vec<SwitcherPage>,
    ) -> Result<(), LayoutError> {
        first.validate()?;
        self.change_pages(|pages| {
            pages.layouts = vec![first];
            pages.names = vec![String::new()];
            for page in extra {
                pages.names.push(page.name);
                pages.layouts.push(page.layout);
            }
            pages.current = 0;
        })
    }

    /// Run a change of the page list as one undo step, keeping it only when
    /// the result is valid.
    fn change_pages(&mut self, change: impl FnOnce(&mut PageSet)) -> Result<(), LayoutError> {
        let before = self.pages.clone();
        change(&mut self.pages);
        let (_, extra) = self.stored();
        if let Err(error) = validate_pages(&extra) {
            self.pages = before;
            return Err(error);
        }
        if self.pages != before {
            if self.pages.current != before.current {
                self.selection = Selection::None;
            }
            self.record(before);
        }
        Ok(())
    }

    /// Keep `before` as an undo step and drop the redo steps.
    fn record(&mut self, before: PageSet) {
        self.history.push(before);
        if self.history.len() > HISTORY_CAP {
            self.history.remove(0);
        }
        self.future.clear();
        self.clamp_selection();
    }

    /// Run `edit` on the current page's layout. The core's edit operations are
    /// transactional, so a rejected edit leaves the draft as it was and adds no
    /// undo step. A successful edit that changed the draft adds one undo step
    /// and clears redo.
    ///
    /// # Errors
    ///
    /// Returns the rule the edit broke.
    pub fn apply<T>(
        &mut self,
        edit: impl FnOnce(&mut SwitcherLayout) -> Result<T, LayoutError>,
    ) -> Result<T, LayoutError> {
        let before = self.pages.clone();
        let current = self.pages.current;
        let out = edit(&mut self.pages.layouts[current])?;
        if self.pages != before {
            self.record(before);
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
        let shown = self.pages.current;
        self.future.push(mem::replace(&mut self.pages, previous));
        self.reselect_after_step(shown);
        true
    }

    /// Step forward again. Returns whether there was one to redo.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.future.pop() else {
            return false;
        };
        let shown = self.pages.current;
        self.history.push(mem::replace(&mut self.pages, next));
        self.reselect_after_step(shown);
        true
    }

    /// After undo or redo: forget the selection when another page is now shown,
    /// else drop it only when its row or tile is gone.
    fn reselect_after_step(&mut self, shown_before: usize) {
        if self.pages.current != shown_before {
            self.selection = Selection::None;
        }
        self.clamp_selection();
    }

    /// Drop the selection when it names a row or tile the draft no longer has.
    fn clamp_selection(&mut self) {
        self.selection = match self.selection {
            Selection::Row(id) if self.draft().rows.iter().any(|row| row.id == id) => {
                Selection::Row(id)
            }
            Selection::Tile(id, index)
                if self
                    .draft()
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

#[cfg(test)]
mod tests {
    use openlogi_core::switcher_layout::{
        CellSize, FullScale, Presentation, StartOn, SwitcherLayout, SwitcherPage, Visibility,
    };

    use super::DesignerModel;

    #[test]
    fn add_page_inherits_first_page_grid_and_presentation_settings() {
        let first = SwitcherLayout {
            cell: CellSize::Xl,
            columns: 14,
            labels: Visibility::Hidden,
            titles: Visibility::Hidden,
            presentation: Presentation::FullScreen,
            full_scale: FullScale::Fill,
            start: StartOn::First,
            never_show: vec!["com.example.Secret".to_owned()],
            ..SwitcherLayout::default_layout()
        };
        let mut model = DesignerModel::with_pages(first.clone(), Vec::new());

        model.add_page("Page 2".to_owned()).expect("adds page");
        let added = model.draft();

        assert_eq!(added.cell, first.cell);
        assert_eq!(added.columns, first.columns);
        assert_eq!(added.labels, first.labels);
        assert_eq!(added.titles, first.titles);
        assert_eq!(added.presentation, first.presentation);
        assert_eq!(added.full_scale, first.full_scale);
        assert_eq!(added.start, first.start);
        assert_eq!(added.never_show, first.never_show);
        assert_eq!(added.rows, SwitcherLayout::default_layout().rows);
    }

    #[test]
    fn with_pages_normalizes_legacy_placeholder_names() {
        let extra = vec![
            SwitcherPage {
                name: "Page {number}".to_owned(),
                layout: SwitcherLayout::default_layout(),
            },
            SwitcherPage {
                name: "Work".to_owned(),
                layout: SwitcherLayout::default_layout(),
            },
            SwitcherPage {
                name: "Page {number}".to_owned(),
                layout: SwitcherLayout::default_layout(),
            },
        ];
        let model = DesignerModel::with_pages(SwitcherLayout::default_layout(), extra);
        assert_eq!(model.page_names(), ["", "Page 2", "Work", "Page 4"]);
    }
}
