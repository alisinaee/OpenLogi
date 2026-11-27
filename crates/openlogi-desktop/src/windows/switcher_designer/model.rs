//! The designer's draft layout, its selection and its undo history. Pure data:
//! no GPUI and no I/O, so every rule here is unit-tested directly.

use std::mem;

use openlogi_core::switcher_layout::{
    Appearance, LayoutError, MAX_NAME_CHARS, SwitcherLayout, SwitcherPage, validate_pages,
};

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

impl PageSet {
    /// Give every page the switcher-wide settings of the page at `index`.
    fn share_from(&mut self, index: usize) {
        let from = self.layouts[index].clone();
        for layout in &mut self.layouts {
            layout.adopt_shared(&from);
        }
    }
}

/// One undoable state of the designer: every page plus the shared appearance.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    pages: PageSet,
    appearance: Appearance,
}

/// The pages and appearance the designer edits, with one unified undo and redo
/// history so ⌘Z steps back through layout, page, and Look changes in order.
#[derive(Clone, Debug)]
pub struct DesignerModel {
    state: Snapshot,
    history: Vec<Snapshot>,
    future: Vec<Snapshot>,
    selection: Selection,
}

impl DesignerModel {
    /// A model editing `draft` as its only page, with nothing selected and no history.
    #[cfg(test)]
    #[must_use]
    pub fn new(draft: SwitcherLayout) -> Self {
        Self::with_pages(draft, Vec::new())
    }

    /// A model editing `first` and the pages after it, with default appearance.
    #[cfg(test)]
    #[must_use]
    pub fn with_pages(first: SwitcherLayout, extra: Vec<SwitcherPage>) -> Self {
        Self::with_pages_and_appearance(first, extra, Appearance::default())
    }

    /// A model editing `first`, `extra`, and `appearance`.
    #[must_use]
    pub fn with_pages_and_appearance(
        first: SwitcherLayout,
        extra: Vec<SwitcherPage>,
        appearance: Appearance,
    ) -> Self {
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
        let mut set = PageSet {
            layouts,
            names,
            current: 0,
        };
        set.share_from(0);
        Self {
            state: Snapshot {
                pages: set,
                appearance,
            },
            history: Vec::new(),
            future: Vec::new(),
            selection: Selection::None,
        }
    }

    /// The layout of the page being edited.
    #[must_use]
    pub fn draft(&self) -> &SwitcherLayout {
        &self.state.pages.layouts[self.state.pages.current]
    }

    /// The switcher's shared appearance.
    #[must_use]
    pub const fn appearance(&self) -> &Appearance {
        &self.state.appearance
    }

    /// Update the switcher's appearance as one step of the shared undo history.
    /// Returns whether the appearance changed.
    pub fn set_appearance(&mut self, next: Appearance) -> bool {
        if next == self.state.appearance {
            return false;
        }
        let before = self.state.clone();
        self.state.appearance = next;
        self.record(before);
        true
    }

    /// The first page and the pages after it, as they are stored.
    #[must_use]
    pub fn stored(&self) -> (SwitcherLayout, Vec<SwitcherPage>) {
        let extra = self
            .state
            .pages
            .layouts
            .iter()
            .zip(&self.state.pages.names)
            .skip(1)
            .map(|(layout, name)| SwitcherPage {
                name: name.clone(),
                layout: layout.clone(),
            })
            .collect();
        (self.state.pages.layouts[0].clone(), extra)
    }

    /// The page names, the first being empty.
    #[must_use]
    pub fn page_names(&self) -> &[String] {
        &self.state.pages.names
    }

    /// `wanted` as a page name no page has yet: cut to the longest name allowed,
    /// with a number after it when it is taken.
    #[must_use]
    pub fn unique_name(&self, wanted: &str) -> String {
        let cut = |suffix: &str| -> String {
            let room = MAX_NAME_CHARS.saturating_sub(suffix.chars().count());
            wanted.chars().take(room).chain(suffix.chars()).collect()
        };
        let max_suffix = self.state.pages.names.len() + 2;
        std::iter::once(String::new())
            .chain((2..=max_suffix).map(|number: usize| format!(" {number}")))
            .map(|suffix| cut(&suffix))
            .find(|name| !self.state.pages.names.contains(name))
            .unwrap_or_default()
    }

    /// How many tiles page `index` holds, 0 for an unknown page.
    #[must_use]
    pub fn tile_count(&self, index: usize) -> usize {
        self.state.pages.layouts.get(index).map_or(0, |layout| {
            layout.rows.iter().map(|row| row.tiles.len()).sum()
        })
    }

    /// The index of the page being edited.
    #[must_use]
    pub const fn current_page(&self) -> usize {
        self.state.pages.current
    }

    /// The layouts of every page but the one being edited, in page order.
    pub fn other_layouts(&self) -> impl Iterator<Item = &SwitcherLayout> {
        let current = self.state.pages.current;
        self.state
            .pages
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
        if index < self.state.pages.layouts.len() && index != self.state.pages.current {
            self.state.pages.current = index;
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
                next.adopt_shared(first);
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
        if index == 0 || index >= self.state.pages.names.len() {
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
        if index == 0 || index >= self.state.pages.names.len() {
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
        if index >= self.state.pages.layouts.len() {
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
        let count = self.state.pages.layouts.len();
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
            pages.share_from(0);
        })
    }

    /// Run a change of the page list as one undo step, keeping it only when
    /// the result is valid.
    fn change_pages(&mut self, change: impl FnOnce(&mut PageSet)) -> Result<(), LayoutError> {
        let before = self.state.clone();
        change(&mut self.state.pages);
        let (_, extra) = self.stored();
        if let Err(error) = validate_pages(&extra) {
            self.state = before;
            return Err(error);
        }
        if self.state != before {
            if self.state.pages.current != before.pages.current {
                self.selection = Selection::None;
            }
            self.record(before);
        }
        Ok(())
    }

    /// Keep `before` as an undo step and drop the redo steps.
    fn record(&mut self, before: Snapshot) {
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
    /// and clears redo. A changed switcher-wide setting applies to every page.
    ///
    /// # Errors
    ///
    /// Returns the rule the edit broke.
    pub fn apply<T>(
        &mut self,
        edit: impl FnOnce(&mut SwitcherLayout) -> Result<T, LayoutError>,
    ) -> Result<T, LayoutError> {
        let before = self.state.clone();
        let current = self.state.pages.current;
        let out = edit(&mut self.state.pages.layouts[current])?;
        self.state.pages.share_from(current);
        if self.state != before {
            self.record(before);
        }
        Ok(out)
    }

    /// Replace the rows and grid of the page being edited with `next`'s. On a
    /// switcher of several pages the switcher-wide settings stay as they are.
    ///
    /// # Errors
    ///
    /// Returns the rule `next` breaks; nothing changes then.
    pub fn replace_layout(&mut self, mut next: SwitcherLayout) -> Result<(), LayoutError> {
        next.validate()?;
        if self.state.pages.layouts.len() > 1 {
            next.adopt_shared(self.draft());
        }
        self.apply(|layout| {
            *layout = next;
            Ok(())
        })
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
        let shown = self.state.pages.current;
        self.future.push(mem::replace(&mut self.state, previous));
        self.reselect_after_step(shown);
        true
    }

    /// Step forward again. Returns whether there was one to redo.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.future.pop() else {
            return false;
        };
        let shown = self.state.pages.current;
        self.history.push(mem::replace(&mut self.state, next));
        self.reselect_after_step(shown);
        true
    }

    /// After undo or redo: forget the selection when another page is now shown,
    /// else drop it only when its row or tile is gone.
    fn reselect_after_step(&mut self, shown_before: usize) {
        if self.state.pages.current != shown_before {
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
    fn a_switcher_wide_setting_changes_on_every_page_at_once() {
        let mut model = DesignerModel::with_pages(
            SwitcherLayout::default_layout(),
            vec![SwitcherPage {
                name: "Work".to_owned(),
                layout: SwitcherLayout {
                    presentation: Presentation::FullScreen,
                    ..SwitcherLayout::default_layout()
                },
            }],
        );
        let (_, extra) = model.stored();
        assert_eq!(extra[0].layout.presentation, Presentation::Card);

        model.show_page(1);
        model
            .apply(|layout| layout.set_presentation(Presentation::FullScreen))
            .expect("always fits");
        assert_eq!(model.stored().0.presentation, Presentation::FullScreen);

        model
            .replace_layout(SwitcherLayout::default_layout())
            .expect("valid");
        assert_eq!(model.draft().presentation, Presentation::FullScreen);
    }

    #[test]
    fn a_new_page_name_is_unique_and_short_enough() {
        let mut model = DesignerModel::new(SwitcherLayout::default_layout());
        assert_eq!(model.unique_name("Work copy"), "Work copy");
        model.add_page("Work copy".to_owned()).expect("adds page");
        assert_eq!(model.unique_name("Work copy"), "Work copy 2");
        let long = "x".repeat(40);
        model
            .add_page(model.unique_name(&long))
            .expect("the cut name is valid");
        let next = model.unique_name(&long);
        assert_eq!(next, format!("{} 2", "x".repeat(30)));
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
