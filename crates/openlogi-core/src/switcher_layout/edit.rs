//! Edit operations on a layout. Each one works on a copy, validates it and only
//! then replaces the layout, so a rejected edit changes nothing.

use super::{
    CellSize, ClipboardSectionMode, Fill, FullScale, LayoutError, MAX_CLIPBOARD_ROWS,
    MAX_CUSTOM_HEIGHT, MAX_CUSTOM_WIDTH, MAX_NAME_CHARS, MAX_ROW_HEIGHT, MAX_WINDOW_SCALE,
    MIN_CUSTOM_HEIGHT, MIN_CUSTOM_WIDTH, MIN_WINDOW_SCALE, Membership, PageScrollSettings,
    Presentation, Row, RowAlign, RowKind, StartOn, SwitcherLayout, Tile, TileContent, TileTint,
    Visibility, WindowsMode, tiles_overlap,
};

impl SwitcherLayout {
    /// Run `edit` on a copy, validate the copy, and keep it only if both succeed.
    fn transact<T>(
        &mut self,
        edit: impl FnOnce(&mut Self) -> Result<T, LayoutError>,
    ) -> Result<T, LayoutError> {
        let mut next = self.clone();
        let out = edit(&mut next)?;
        next.validate()?;
        *self = next;
        Ok(out)
    }

    /// Set the cell size.
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_cell(&mut self, cell: CellSize) -> Result<(), LayoutError> {
        self.transact(|layout| {
            layout.cell = cell;
            Ok(())
        })
    }

    /// Set the overlay's width in columns.
    ///
    /// # Errors
    ///
    /// Fails when the count is out of range or a tile would fall outside.
    pub fn set_columns(&mut self, columns: u8) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let cut = layout.rows.iter().any(|row| {
                row.tiles.iter().any(|tile| {
                    is_fixed(row, tile)
                        && u32::from(tile.col) + u32::from(tile.w) > u32::from(columns)
                })
            });
            if cut {
                return Err(LayoutError::Locked);
            }
            layout.columns = columns;
            Ok(())
        })
    }

    /// Show or hide tile labels.
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_labels(&mut self, labels: Visibility) -> Result<(), LayoutError> {
        self.transact(|layout| {
            layout.labels = labels;
            Ok(())
        })
    }

    /// Show or hide row titles.
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_titles(&mut self, titles: Visibility) -> Result<(), LayoutError> {
        self.transact(|layout| {
            layout.titles = titles;
            Ok(())
        })
    }

    /// Set how the overlay sits on the screen.
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_presentation(&mut self, presentation: Presentation) -> Result<(), LayoutError> {
        self.transact(|layout| {
            layout.presentation = presentation;
            Ok(())
        })
    }

    /// Set how a full-screen card is scaled.
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_full_scale(&mut self, full_scale: FullScale) -> Result<(), LayoutError> {
        self.transact(|layout| {
            layout.full_scale = full_scale;
            Ok(())
        })
    }

    /// Set where the pointer starts when the switcher opens.
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_start_on(&mut self, start: StartOn) -> Result<(), LayoutError> {
        self.transact(|layout| {
            layout.start = start;
            Ok(())
        })
    }

    /// Set the optional minimum overlay card width and height in logical px.
    /// `None` lets that axis fit the grid tightly. Out-of-bounds values clamp
    /// into the supported window size range.
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_custom_size(
        &mut self,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            layout.custom_width = width.map(|w| w.clamp(MIN_CUSTOM_WIDTH, MAX_CUSTOM_WIDTH));
            layout.custom_height = height.map(|h| h.clamp(MIN_CUSTOM_HEIGHT, MAX_CUSTOM_HEIGHT));
            Ok(())
        })
    }

    /// Set the overlay window zoom scale in percent (`MIN_WINDOW_SCALE..=MAX_WINDOW_SCALE`).
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_window_scale(&mut self, scale: u8) -> Result<(), LayoutError> {
        self.transact(|layout| {
            layout.window_scale = scale.clamp(MIN_WINDOW_SCALE, MAX_WINDOW_SCALE);
            Ok(())
        })
    }

    /// Set the page-scroll switching configuration, clamping `threshold_px` into range.
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_page_scroll(
        &mut self,
        mut page_scroll: PageScrollSettings,
    ) -> Result<(), LayoutError> {
        page_scroll.threshold_px = page_scroll.clamped_threshold_px();
        self.transact(|layout| {
            layout.page_scroll = page_scroll;
            Ok(())
        })
    }

    /// Set or clear the custom colour/gradient tint on tile `index` of row `row_id`.
    ///
    /// # Errors
    ///
    /// Fails when the row or tile is unknown.
    pub fn set_tile_tint(
        &mut self,
        row_id: u16,
        index: usize,
        tint: Option<TileTint>,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            tile_mut(layout, row_id, index)?.tint = tint;
            Ok(())
        })
    }

    /// Configure a [`RowKind::Clipboard`] row's item count (`1..=MAX_CLIPBOARD_ROWS`).
    pub fn set_clipboard_rows(&mut self, id: u16, rows: u8) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let row = row_mut(layout, id)?;
            row.clipboard_rows = rows.clamp(1, MAX_CLIPBOARD_ROWS);
            Ok(())
        })
    }

    /// Configure a [`RowKind::Clipboard`] row's layout mode (`List` or `Grid`).
    pub fn set_clipboard_mode(
        &mut self,
        id: u16,
        mode: ClipboardSectionMode,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            row_mut(layout, id)?.clipboard_mode = mode;
            Ok(())
        })
    }

    /// Toggle whether a [`RowKind::Clipboard`] row shows only pinned items.
    pub fn set_clipboard_pinned_only(
        &mut self,
        id: u16,
        pinned_only: bool,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            row_mut(layout, id)?.clipboard_pinned_only = pinned_only;
            Ok(())
        })
    }

    /// Toggle whether a [`RowKind::Clipboard`] row reveals item previews.
    pub fn set_clipboard_show_contents(
        &mut self,
        id: u16,
        show_contents: bool,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            row_mut(layout, id)?.clipboard_show_contents = show_contents;
            Ok(())
        })
    }

    /// Append a row of `kind` and return its new id. A list is named "List N"
    /// and an automatic row fills its free cells.
    ///
    /// # Errors
    ///
    /// Fails when the layout is full of rows or lists, or the automatic kind is already present.
    pub fn add_row(&mut self, kind: RowKind) -> Result<u16, LayoutError> {
        self.transact(|layout| {
            let id = layout
                .rows
                .iter()
                .map(|row| row.id)
                .max()
                .map_or(1, |max| max.saturating_add(1));
            let row = if kind == RowKind::List {
                let number = layout
                    .rows
                    .iter()
                    .filter(|row| row.kind == RowKind::List)
                    .count()
                    + 1;
                Row::list(id, format!("List {number}"))
            } else {
                Row::automatic(id, kind)
            };
            layout.rows.push(row);
            Ok(id)
        })
    }

    /// Remove a row and everything in it.
    ///
    /// # Errors
    ///
    /// Fails when no row has `id`.
    pub fn remove_row(&mut self, id: u16) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let index = row_index(layout, id)?;
            layout.rows.remove(index);
            Ok(())
        })
    }

    /// Move a row to position `to_index`, counted after it is taken out.
    /// Positions past the end put the row last.
    ///
    /// # Errors
    ///
    /// Fails when no row has `id`.
    pub fn move_row(&mut self, id: u16, to_index: usize) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let index = row_index(layout, id)?;
            let row = layout.rows.remove(index);
            let to = to_index.min(layout.rows.len());
            layout.rows.insert(to, row);
            Ok(())
        })
    }

    /// Show or hide a row.
    ///
    /// # Errors
    ///
    /// Fails when no row has `id`.
    pub fn set_row_enabled(&mut self, id: u16, visibility: Visibility) -> Result<(), LayoutError> {
        self.transact(|layout| {
            row_mut(layout, id)?.enabled = visibility == Visibility::Shown;
            Ok(())
        })
    }

    /// Rename a list row. The name is trimmed and must be 1 to 32 characters.
    ///
    /// # Errors
    ///
    /// Fails when the row is not a list, or the name is empty or too long.
    pub fn rename_row(&mut self, id: u16, name: &str) -> Result<(), LayoutError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return Err(LayoutError::NameLength);
        }
        self.transact(|layout| {
            let row = row_mut(layout, id)?;
            if row.kind != RowKind::List {
                return Err(LayoutError::NotList);
            }
            name.clone_into(&mut row.name);
            Ok(())
        })
    }

    /// Tie a list row to apps: it shows only while one of `apps` is in front.
    /// An empty list shows the row always.
    ///
    /// # Errors
    ///
    /// Fails when no row has `id` or the row is not a list.
    pub fn set_row_when(&mut self, id: u16, apps: Vec<String>) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let row = row_mut(layout, id)?;
            if row.kind != RowKind::List {
                return Err(LayoutError::NotList);
            }
            row.when = apps;
            Ok(())
        })
    }

    /// Set a row's height in cells.
    ///
    /// # Errors
    ///
    /// Fails when the height is out of range or a tile would be cut off.
    pub fn set_row_height(&mut self, id: u16, height: u8) -> Result<(), LayoutError> {
        self.transact(|layout| {
            row_mut(layout, id)?.height = height;
            Ok(())
        })
    }

    /// Choose whether an automatic row fills its free cells.
    ///
    /// # Errors
    ///
    /// Fails when no row has `id` or the row is a list.
    pub fn set_row_fill(&mut self, id: u16, fill: Fill) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let row = row_mut(layout, id)?;
            if !row.kind.is_automatic() {
                return Err(LayoutError::NotAutomatic);
            }
            row.fill = fill == Fill::Rest;
            Ok(())
        })
    }

    /// Set how a `Windows` row lists the open windows.
    ///
    /// # Errors
    ///
    /// Fails when no row has `id` or the row is not a `Windows` row.
    pub fn set_row_windows(&mut self, id: u16, windows: WindowsMode) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let row = row_mut(layout, id)?;
            if row.kind != RowKind::Windows {
                return Err(LayoutError::NotAutomatic);
            }
            row.windows = windows;
            Ok(())
        })
    }

    /// Set where an automatic row's tiles sit across the row when it has room.
    ///
    /// # Errors
    ///
    /// Fails when no row has `id` or the row is a list.
    pub fn set_row_align(&mut self, id: u16, align: RowAlign) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let row = row_mut(layout, id)?;
            if !row.kind.is_automatic() {
                return Err(LayoutError::NotAutomatic);
            }
            row.align = align;
            Ok(())
        })
    }

    /// Place a new tile of `content` at `(col, line)` with the given size.
    ///
    /// # Errors
    ///
    /// Fails when the row is unknown or the tile does not fit as its content requires.
    pub fn place(
        &mut self,
        row_id: u16,
        (col, line): (u8, u8),
        (w, h): (u8, u8),
        content: TileContent,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            row_mut(layout, row_id)?.tiles.push(Tile {
                col,
                line,
                w,
                h,
                content,
                locked: false,
                tint: None,
            });
            Ok(())
        })
    }

    /// Place a tile at the content's default size in the first cell of a row
    /// where it fits, reading left to right and top to bottom, and return that
    /// cell. A tile taller than the row grows the row to fit it.
    ///
    /// # Errors
    ///
    /// Fails when the row is unknown, is full, or the content does not fit it.
    pub fn place_first_free(
        &mut self,
        row_id: u16,
        content: TileContent,
    ) -> Result<(u8, u8), LayoutError> {
        self.transact(|layout| {
            let columns = layout.columns;
            let row = row_mut(layout, row_id)?;
            let (w, h) = content.default_span();
            let lines = row.height.max(h);
            let cell = (0..lines)
                .flat_map(|line| (0..columns).map(move |col| (col, line)))
                .find(|&(col, line)| {
                    let candidate = Tile {
                        col,
                        line,
                        w,
                        h,
                        content: TileContent::Slot,
                        locked: false,
                        tint: None,
                    };
                    u32::from(col) + u32::from(w) <= u32::from(columns)
                        && line + h <= lines
                        && !row.tiles.iter().any(|tile| tiles_overlap(tile, &candidate))
                })
                .ok_or(LayoutError::NoFreeCell)?;
            row.height = lines;
            row.tiles.push(Tile {
                col: cell.0,
                line: cell.1,
                w,
                h,
                content,
                locked: false,
                tint: None,
            });
            Ok(cell)
        })
    }

    /// Move the tile at `index` of `from_row` to `(col, line)` of `to_row`.
    /// The tile keeps its size and content; the target row must accept it.
    ///
    /// # Errors
    ///
    /// Fails when a row or the tile index is unknown, or the target rejects the tile.
    pub fn move_tile(
        &mut self,
        from_row: u16,
        index: usize,
        to_row: u16,
        (col, line): (u8, u8),
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let source = row_index(layout, from_row)?;
            let from = &layout.rows[source];
            let moving = from.tiles.get(index).ok_or(LayoutError::UnknownTile)?;
            if is_fixed(from, moving) {
                return Err(LayoutError::Locked);
            }
            let mut tile = layout.rows[source].tiles.remove(index);
            let vacated = (tile.col, tile.line);
            tile.col = col;
            tile.line = line;
            let columns = layout.columns;
            let row = row_mut(layout, to_row)?;
            // Within a row, neighbours close the gap the tile leaves behind.
            if from_row == to_row {
                shift_into_gap(row, &tile, vacated);
            }
            row.tiles.push(tile);
            let anchor = row.tiles.len() - 1;
            // The moved tile takes its place and pushes whatever it lands on.
            reflow(row, columns, anchor)
        })
    }

    /// Drop a tile at the content's default size into the first free cell at
    /// or after `(col, line)` of row `row_id`, in reading order. No other tile
    /// moves. When the rest of the row is full the row gains one line, up to
    /// the tallest row allowed.
    ///
    /// # Errors
    ///
    /// Fails when the row is unknown, the target cell holds a locked tile, or
    /// no free cell is left ([`LayoutError::NoFreeCell`]).
    pub fn drop_tile(
        &mut self,
        row_id: u16,
        (col, line): (u8, u8),
        content: TileContent,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let columns = layout.columns;
            let row = row_mut(layout, row_id)?;
            let (w, h) = content.default_span();
            let col = col.min(columns.saturating_sub(w));
            let probe = Tile {
                col,
                line,
                w,
                h,
                content: TileContent::Slot,
                locked: false,
                tint: None,
            };
            if row
                .tiles
                .iter()
                .any(|tile| is_fixed(row, tile) && tiles_overlap(tile, &probe))
            {
                return Err(LayoutError::Locked);
            }
            let find = |row: &Row| first_free_from(row, columns, (col, line), (w, h));
            let cell = match find(row) {
                Some(cell) => cell,
                None if row.height < MAX_ROW_HEIGHT => {
                    row.height += 1;
                    find(row).ok_or(LayoutError::NoFreeCell)?
                }
                None => return Err(LayoutError::NoFreeCell),
            };
            row.tiles.push(Tile {
                col: cell.0,
                line: cell.1,
                w,
                h,
                content,
                locked: false,
                tint: None,
            });
            Ok(())
        })
    }

    /// Resize the tile at `index` of row `row_id`.
    ///
    /// # Errors
    ///
    /// Fails when the row or tile is unknown, or the new size does not fit.
    pub fn resize_tile(
        &mut self,
        row_id: u16,
        index: usize,
        w: u8,
        h: u8,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let columns = layout.columns;
            let row = row_mut(layout, row_id)?;
            let locked = row.locked;
            let tile = row.tiles.get_mut(index).ok_or(LayoutError::UnknownTile)?;
            if locked || tile.locked {
                return Err(LayoutError::Locked);
            }
            tile.w = w;
            tile.h = h;
            reflow(row, columns, index)
        })
    }

    /// Remove the tile at `index` of row `row_id`.
    ///
    /// # Errors
    ///
    /// Fails when the row or tile is unknown.
    pub fn remove_tile(&mut self, row_id: u16, index: usize) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let row = row_mut(layout, row_id)?;
            let tile = row.tiles.get(index).ok_or(LayoutError::UnknownTile)?;
            if is_fixed(row, tile) {
                return Err(LayoutError::Locked);
            }
            row.tiles.remove(index);
            Ok(())
        })
    }

    /// Replace what the tile at `index` of row `row_id` holds.
    ///
    /// # Errors
    ///
    /// Fails when the row or tile is unknown, or the row does not accept the content.
    pub fn set_tile_content(
        &mut self,
        row_id: u16,
        index: usize,
        content: TileContent,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            tile_mut(layout, row_id, index)?.content = content;
            Ok(())
        })
    }

    /// Lock or unlock the tile at `index` of row `row_id`.
    ///
    /// # Errors
    ///
    /// Fails when the row or tile is unknown.
    pub fn set_tile_locked(
        &mut self,
        row_id: u16,
        index: usize,
        locked: bool,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            tile_mut(layout, row_id, index)?.locked = locked;
            Ok(())
        })
    }

    /// Lock or unlock a row. Every tile of a locked row stays fixed.
    ///
    /// # Errors
    ///
    /// Fails when no row has `id`.
    pub fn set_row_locked(&mut self, id: u16, locked: bool) -> Result<(), LayoutError> {
        self.transact(|layout| {
            row_mut(layout, id)?.locked = locked;
            Ok(())
        })
    }

    /// Add an empty line to a row at `at_line`, `0..=height`. Tiles on or
    /// below it move down one line, and a tile that spans it grows by one.
    ///
    /// # Errors
    ///
    /// Fails when the row is unknown, `at_line` is past the end, the row is
    /// already as tall as allowed, or a tile the change would shift is locked.
    pub fn insert_line(&mut self, row_id: u16, at_line: u8) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let row = row_mut(layout, row_id)?;
            if at_line > row.height {
                return Err(LayoutError::UnknownLine);
            }
            if row.height >= MAX_ROW_HEIGHT {
                return Err(LayoutError::RowHeight);
            }
            let row_locked = row.locked;
            for tile in &mut row.tiles {
                if tile.line >= at_line {
                    if row_locked || tile.locked {
                        return Err(LayoutError::Locked);
                    }
                    tile.line += 1;
                } else if tile.line + tile.h > at_line {
                    if row_locked || tile.locked {
                        return Err(LayoutError::Locked);
                    }
                    tile.h += 1;
                }
            }
            row.height += 1;
            Ok(())
        })
    }

    /// Remove an empty line from a row. Tiles below it move up one line.
    ///
    /// # Errors
    ///
    /// Fails when the row is unknown, `line` is outside it, a tile covers the
    /// line, the row would drop below one line, or a tile that would move is locked.
    pub fn remove_line(&mut self, row_id: u16, line: u8) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let row = row_mut(layout, row_id)?;
            if line >= row.height {
                return Err(LayoutError::UnknownLine);
            }
            if row
                .tiles
                .iter()
                .any(|tile| tile.line <= line && line < tile.line + tile.h)
            {
                return Err(LayoutError::LineNotEmpty);
            }
            if row.height <= 1 {
                return Err(LayoutError::RowHeight);
            }
            let row_locked = row.locked;
            for tile in &mut row.tiles {
                if tile.line > line {
                    if row_locked || tile.locked {
                        return Err(LayoutError::Locked);
                    }
                    tile.line -= 1;
                }
            }
            row.height -= 1;
            Ok(())
        })
    }

    /// Add or remove `app` from an automatic row's block list.
    ///
    /// # Errors
    ///
    /// Fails when no row has `id` or the row is a list.
    pub fn set_blocked(
        &mut self,
        row_id: u16,
        app: &str,
        membership: Membership,
    ) -> Result<(), LayoutError> {
        self.transact(|layout| {
            let row = row_mut(layout, row_id)?;
            if !row.kind.is_automatic() {
                return Err(LayoutError::NotAutomatic);
            }
            set_member(&mut row.block, app, membership);
            Ok(())
        })
    }

    /// Add or remove `app` from the global never-show list.
    ///
    /// # Errors
    ///
    /// Never fails today; returns `Result` so every edit reads the same.
    pub fn set_never_show(&mut self, app: &str, membership: Membership) -> Result<(), LayoutError> {
        self.transact(|layout| {
            set_member(&mut layout.never_show, app, membership);
            Ok(())
        })
    }
}

/// Whether `tile` must stay where it is: it is locked, or so is its `row`.
fn is_fixed(row: &Row, tile: &Tile) -> bool {
    row.locked || tile.locked
}

/// The first cell at or after `from` (`(col, line)`), in reading order, where
/// a `(w, h)` tile fits among the row's tiles inside its current height.
fn first_free_from(
    row: &Row,
    columns: u8,
    (from_col, from_line): (u8, u8),
    (w, h): (u8, u8),
) -> Option<(u8, u8)> {
    (0..row.height)
        .flat_map(|line| (0..columns).map(move |col| (col, line)))
        .filter(|&(col, line)| (line, col) >= (from_line, from_col))
        .find(|&(col, line)| {
            let candidate = Tile {
                col,
                line,
                w,
                h,
                content: TileContent::Slot,
                locked: false,
                tint: None,
            };
            u32::from(col) + u32::from(w) <= u32::from(columns)
                && u32::from(line) + u32::from(h) <= u32::from(row.height)
                && !row.tiles.iter().any(|tile| tiles_overlap(tile, &candidate))
        })
}

/// The position of row `id`.
fn row_index(layout: &SwitcherLayout, id: u16) -> Result<usize, LayoutError> {
    layout
        .rows
        .iter()
        .position(|row| row.id == id)
        .ok_or(LayoutError::UnknownRow)
}

/// Row `id`, for editing.
fn row_mut(layout: &mut SwitcherLayout, id: u16) -> Result<&mut Row, LayoutError> {
    let index = row_index(layout, id)?;
    Ok(&mut layout.rows[index])
}

/// Tile `index` of row `id`, for editing.
fn tile_mut(layout: &mut SwitcherLayout, id: u16, index: usize) -> Result<&mut Tile, LayoutError> {
    row_mut(layout, id)?
        .tiles
        .get_mut(index)
        .ok_or(LayoutError::UnknownTile)
}

/// Put `app` in or take it out of `list`, without duplicates.
fn set_member(list: &mut Vec<String>, app: &str, membership: Membership) {
    match membership {
        Membership::Listed => {
            if !list.iter().any(|id| id == app) {
                list.push(app.to_owned());
            }
        }
        Membership::Unlisted => list.retain(|id| id != app),
    }
}

/// Make room for `moved`, which has left `vacated` in the same row, using that
/// gap. On one line, same-size neighbours shift one place toward it; otherwise a
/// same-size tile it lands on exactly swaps into it. When a tile in the way is
/// locked or of another size, nothing changes and [`reflow`] decides.
fn shift_into_gap(row: &mut Row, moved: &Tile, vacated: (u8, u8)) {
    let same_spot = |row: &Row, (col, line): (u8, u8)| {
        row.tiles.iter().position(|tile| {
            (tile.col, tile.line, tile.w, tile.h) == (col, line, moved.w, moved.h)
                && !is_fixed(row, tile)
        })
    };
    let Some(landed_on) = same_spot(row, (moved.col, moved.line)) else {
        return;
    };
    let distance = moved.col.abs_diff(vacated.0);
    if moved.line == vacated.1 && distance.is_multiple_of(moved.w) {
        let toward = |col: u8| {
            if vacated.0 < moved.col {
                col.saturating_sub(moved.w)
            } else {
                col + moved.w
            }
        };
        let mut chain: Vec<(usize, u8)> = Vec::new();
        let mut col = moved.col;
        while col != vacated.0 {
            let spot = Tile {
                col,
                ..moved.clone()
            };
            let Some(index) = same_spot(row, (col, moved.line)) else {
                if row.tiles.iter().any(|tile| tiles_overlap(tile, &spot)) {
                    return;
                }
                break;
            };
            chain.push((index, toward(col)));
            col = toward(col);
        }
        for (index, col) in chain {
            row.tiles[index].col = col;
        }
    } else {
        let overlaps_others = row.tiles.iter().enumerate().any(|(index, tile)| {
            index != landed_on
                && tiles_overlap(
                    tile,
                    &Tile {
                        col: vacated.0,
                        line: vacated.1,
                        ..moved.clone()
                    },
                )
        });
        let gap_overlaps_moved = tiles_overlap(
            moved,
            &Tile {
                col: vacated.0,
                line: vacated.1,
                ..moved.clone()
            },
        );
        if !overlaps_others && !gap_overlaps_moved {
            (row.tiles[landed_on].col, row.tiles[landed_on].line) = vacated;
        }
    }
}

/// Make room for the tile at `anchor`, which has just changed size. The anchor
/// stays put. Tiles that now overlap it, and tiles after it in reading order,
/// slide to the next free spot in reading order and may wrap to a new line. The
/// row grows to hold them, up to [`MAX_ROW_HEIGHT`](super::MAX_ROW_HEIGHT).
/// Locked tiles, and every tile of a locked row, never slide: landing on one
/// fails with [`LayoutError::Locked`].
/// Only positions change; `row.tiles` keeps its order, so indices stay valid.
fn reflow(row: &mut Row, columns: u8, anchor: usize) -> Result<(), LayoutError> {
    let span = |tile: &Tile| (tile.line, tile.col);
    let anchor_tile = row.tiles[anchor].clone();
    // Only tiles the anchor lands on move. Every other tile keeps its place.
    let mut fixed: Vec<Tile> = Vec::new();
    let mut moving: Vec<(usize, Tile)> = Vec::new();
    for (index, tile) in row.tiles.iter().enumerate() {
        if index == anchor || !tiles_overlap(tile, &anchor_tile) {
            fixed.push(tile.clone());
        } else if is_fixed(row, tile) {
            return Err(LayoutError::Locked);
        } else {
            moving.push((index, tile.clone()));
        }
    }
    moving.sort_by_key(|(index, tile)| (span(tile), *index));

    let mut placed = fixed;
    let mut positions: Vec<(usize, Tile)> = Vec::new();
    for (index, tile) in moving {
        // Search from the tile's own spot in reading order, so it slides right
        // and wraps; a spot before it is only used when nothing after it fits.
        let fits = |&(line, col): &(u8, u8)| {
            let candidate = Tile {
                col,
                line,
                ..tile.clone()
            };
            u32::from(line) + u32::from(tile.h) <= u32::from(MAX_ROW_HEIGHT)
                && u32::from(col) + u32::from(tile.w) <= u32::from(columns)
                && !placed.iter().any(|other| tiles_overlap(other, &candidate))
        };
        let all = (0..MAX_ROW_HEIGHT).flat_map(|line| (0..columns).map(move |col| (line, col)));
        let spot = all
            .clone()
            .filter(|&(line, col)| (line, col) >= (tile.line, tile.col))
            .find(fits)
            .or_else(|| all.clone().find(fits))
            .ok_or(LayoutError::NoRoom)?;
        let moved = Tile {
            line: spot.0,
            col: spot.1,
            ..tile
        };
        placed.push(moved.clone());
        positions.push((index, moved));
    }
    for (index, moved) in positions {
        row.tiles[index].line = moved.line;
        row.tiles[index].col = moved.col;
    }
    let lowest = row
        .tiles
        .iter()
        .map(|tile| tile.line + tile.h)
        .max()
        .unwrap_or(0);
    row.height = row.height.max(lowest).min(MAX_ROW_HEIGHT);
    Ok(())
}
