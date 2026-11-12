//! The designer's draft layout, its selection and its undo history. Pure data:
//! no GPUI and no I/O, so every rule here is unit-tested directly.

use std::mem;

use openlogi_core::switcher_layout::{
    Appearance, LayoutError, SwitcherLayout, SwitcherPage, page_display_names, validate_pages,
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
    /// How the switcher looks. It shares the history with the layouts, so Undo
    /// steps back through Look changes and layout edits in the order made.
    appearance: Appearance,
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
        for page in extra {
            names.push(page.name);
            layouts.push(page.layout);
        }
        // Names an old build saved badly (raw template text, repeats) are repaired
        // to the names the overlay shows for them, which the core decides.
        let names = page_display_names(&names, "", default_page_name);
        Self {
            pages: PageSet {
                layouts,
                names,
                current: 0,
                appearance: Appearance::default(),
            },
            history: Vec::new(),
            future: Vec::new(),
            selection: Selection::None,
        }
    }

    /// How the switcher looks.
    #[must_use]
    pub fn appearance(&self) -> &Appearance {
        &self.pages.appearance
    }

    /// Start from `appearance` instead of the default, with no undo step.
    #[must_use]
    pub fn with_appearance(mut self, appearance: Appearance) -> Self {
        self.pages.appearance = appearance;
        self
    }

    /// Change how the switcher looks, as one undo step. Returns whether it changed.
    pub fn change_appearance(&mut self, next: Appearance) -> bool {
        if next == self.pages.appearance {
            return false;
        }
        let before = self.pages.clone();
        self.pages.appearance = next;
        self.record(before);
        true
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

    /// The tab titles of the pages, as the overlay shows them: a template name is
    /// numbered and a repeated name gets a suffix. The first is empty (the caller
    /// localizes it).
    #[must_use]
    pub fn page_titles(&self) -> Vec<String> {
        page_display_names(&self.pages.names, "", default_page_name)
    }

    /// How many tiles page `index` holds, 0 for an unknown page.
    #[must_use]
    pub fn tile_count(&self, index: usize) -> usize {
        self.pages.layouts.get(index).map_or(0, |layout| {
            layout.rows.iter().map(|row| row.tiles.len()).sum()
        })
    }

    /// The layout of every page, the first page first. The page being edited
    /// is the stored draft, not a preview.
    #[must_use]
    pub fn layouts(&self) -> &[SwitcherLayout] {
        &self.pages.layouts
    }

    /// The index of the page being edited.
    #[must_use]
    pub const fn current_page(&self) -> usize {
        self.pages.current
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

    /// Add a page named `name` after the others, with the default layout, and show it.
    ///
    /// # Errors
    ///
    /// Returns the rule the new page list breaks; nothing changes then.
    pub fn add_page(&mut self, name: String) -> Result<(), LayoutError> {
        self.change_pages(|pages| {
            pages.layouts.push(SwitcherLayout::default_layout());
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

/// The name a page gets when it has none: "Page N".
#[must_use]
pub fn default_page_name(number: usize) -> String {
    tr!("switcher_designer.page_default_name", number => number).to_string()
}

/// The first "Page N" (N from 1) that no name in `names` already uses.
/// Compared without case, as page names are.
#[must_use]
pub fn first_free_page_name(names: &[String], page_name: impl Fn(usize) -> String) -> String {
    // With N names in use, one of the N + 1 candidates is always free.
    (1..=names.len() + 1)
        .map(page_name)
        .find(|candidate| !is_taken(candidate, names))
        .unwrap_or_default()
}

/// A copy's name: "X copy", then "X copy 2", "X copy 3", … The first one no
/// page in `names` already has.
#[must_use]
pub fn unique_copy_name(base: &str, names: &[String], copy: impl Fn(&str) -> String) -> String {
    let first = copy(base);
    if !is_taken(&first, names) {
        return first;
    }
    (2..=names.len() + 2)
        .map(|index| format!("{first} {index}"))
        .find(|candidate| !is_taken(candidate, names))
        .unwrap_or_default()
}

fn is_taken(candidate: &str, names: &[String]) -> bool {
    names
        .iter()
        .any(|name| name.eq_ignore_ascii_case(candidate))
}

#[cfg(test)]
mod name_tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_first_free_page_name_skips_the_numbers_in_use() {
        let taken = names(&["", "Page 1", "page 2", "Work"]);
        let free = first_free_page_name(&taken, |n| format!("Page {n}"));
        assert_eq!(free, "Page 3", "case does not matter");
    }

    #[test]
    fn a_copy_is_x_copy_then_x_copy_2() {
        let copy = |base: &str| format!("{base} copy");
        assert_eq!(
            unique_copy_name("Work", &names(&["Work"]), copy),
            "Work copy"
        );
        let with_one = names(&["Work", "Work copy"]);
        assert_eq!(unique_copy_name("Work", &with_one, copy), "Work copy 2");
        let with_two = names(&["Work", "Work copy", "work copy 2"]);
        assert_eq!(unique_copy_name("Work", &with_two, copy), "Work copy 3");
    }

    #[test]
    fn a_page_saved_with_the_raw_template_gets_a_real_name() {
        use openlogi_core::switcher_layout::{SwitcherLayout, SwitcherPage};
        let extra = vec![
            SwitcherPage {
                name: "Page {number}".to_owned(),
                layout: SwitcherLayout::default_layout(),
            },
            SwitcherPage {
                name: "Work".to_owned(),
                layout: SwitcherLayout::default_layout(),
            },
        ];
        let model = DesignerModel::with_pages(SwitcherLayout::default_layout(), extra);
        // The first extra page is the second tab, so it is "Page 2".
        assert_eq!(model.page_names()[1], "Page 2");
        assert_eq!(model.page_names()[2], "Work", "real names are kept");
    }

    #[test]
    fn repeated_page_names_are_suffixed_on_load_and_shown_the_same() {
        use openlogi_core::switcher_layout::{SwitcherLayout, SwitcherPage};
        let page = |name: &str| SwitcherPage {
            name: name.to_owned(),
            layout: SwitcherLayout::default_layout(),
        };
        let extra = vec![page("Work copy"), page("Work copy"), page("Work copy")];
        let model = DesignerModel::with_pages(SwitcherLayout::default_layout(), extra);
        assert_eq!(model.page_names(), ["", "Work copy", "Work copy 2", "Work copy 3"]);
        assert_eq!(model.page_titles(), model.page_names());
    }
}
