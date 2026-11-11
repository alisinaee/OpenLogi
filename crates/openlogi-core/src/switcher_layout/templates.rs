//! Ready-made layouts the designer can load.

use super::{
    TileLook,
    CellSize, ClockStyle, Presentation, Row, RowKind, SwitcherLayout, Tile, TileContent,
    Visibility, Widget,
};

/// A ready-made layout the designer can load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    /// Like Cmd-Tab: one row of windows.
    Strip,
    /// Windows, recent apps and an empty favourites list.
    Launcher,
    /// Windows plus two lists, "Tools" and "Status".
    Dashboard,
}

impl Template {
    /// Every template, in menu order.
    pub const ALL: [Self; 3] = [Self::Strip, Self::Launcher, Self::Dashboard];

    /// The template's layout. Always valid.
    #[must_use]
    pub fn layout(self) -> SwitcherLayout {
        match self {
            Self::Strip => {
                let windows = Row::automatic(1, RowKind::Windows);
                layout(
                    CellSize::Xl,
                    10,
                    Visibility::Shown,
                    Visibility::Hidden,
                    vec![windows],
                )
            }
            Self::Launcher => layout(
                CellSize::L,
                10,
                Visibility::Shown,
                Visibility::Shown,
                vec![
                    Row::automatic(1, RowKind::Windows),
                    Row::automatic(2, RowKind::Recent),
                    tall(Row::list(3, "Favourites".to_owned()), 2),
                ],
            ),
            Self::Dashboard => layout(
                CellSize::L,
                12,
                Visibility::Shown,
                Visibility::Shown,
                vec![
                    Row::automatic(1, RowKind::Windows),
                    tall(Row::list(2, "Tools".to_owned()), 2),
                    status_row(),
                ],
            ),
        }
    }
}

/// The Dashboard's "Status" list: a clock and the machine's load, each 2×2.
fn status_row() -> Row {
    let mut row = tall(Row::list(3, "Status".to_owned()), 2);
    row.tiles = [
        Widget::Clock(ClockStyle::H24),
        Widget::Cpu,
        Widget::Memory,
        Widget::Storage,
    ]
    .into_iter()
    .zip(0u8..)
    .map(|(widget, slot)| Tile {
        col: slot * 2,
        line: 0,
        w: 2,
        h: 2,
        content: TileContent::Widget(widget),
        locked: false,
        look: TileLook::default(),
    })
    .collect();
    row
}

/// `row` with its height set to `height` cells.
fn tall(mut row: Row, height: u8) -> Row {
    row.height = height;
    row
}

/// A card layout with no banned apps.
fn layout(
    cell: CellSize,
    columns: u8,
    labels: Visibility,
    titles: Visibility,
    rows: Vec<Row>,
) -> SwitcherLayout {
    SwitcherLayout {
        start: super::StartOn::default(),
        full_scale: super::FullScale::default(),
        density: super::Density::default(),
        cell,
        columns,
        labels,
        titles,
        never_show: Vec::new(),
        rows,
        presentation: Presentation::Card,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_is_valid() {
        for template in Template::ALL {
            assert_eq!(template.layout().validate(), Ok(()), "{template:?}");
        }
    }

    #[test]
    fn the_strip_is_one_filled_row_of_windows() {
        let layout = Template::Strip.layout();
        assert_eq!(layout.rows.len(), 1);
        assert_eq!(layout.rows[0].kind, RowKind::Windows);
        assert!(layout.rows[0].fill);
    }
}
