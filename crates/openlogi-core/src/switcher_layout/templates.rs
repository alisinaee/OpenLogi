//! Ready-made layouts the designer can load.

use super::{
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
    /// Bento Command Center: Windows, live telemetry & media widgets, and a quick-launch dock.
    CommandCenter,
    /// Ultra-clean minimal dock: Windows and Pinned apps without section titles.
    MinimalDock,
}

impl Template {
    /// Every template, in menu order.
    pub const ALL: [Self; 5] = [
        Self::Strip,
        Self::Launcher,
        Self::Dashboard,
        Self::CommandCenter,
        Self::MinimalDock,
    ];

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
            Self::CommandCenter => layout(
                CellSize::L,
                10,
                Visibility::Shown,
                Visibility::Shown,
                vec![
                    command_bento_row(),
                    Row::automatic(2, RowKind::Windows),
                    Row::list(3, "Quick Launch".to_owned()),
                ],
            ),
            Self::MinimalDock => layout(
                CellSize::L,
                8,
                Visibility::Shown,
                Visibility::Hidden,
                vec![
                    Row::automatic(1, RowKind::Windows),
                    Row::list(2, "Pinned".to_owned()),
                ],
            ),
        }
    }
}

/// The Command Center's 2-line Bento dashboard: Clock (2×1), Network (2×1),
/// CPU/Memory/Storage/Battery (1×1 each), and Now Playing (2×2) + Keyboard (2×1).
fn command_bento_row() -> Row {
    let mut row = tall(Row::list(1, "Command Center".to_owned()), 2);
    row.tiles = vec![
        Tile {
            col: 0,
            line: 0,
            w: 2,
            h: 1,
            content: TileContent::Widget(Widget::Clock(ClockStyle::H24)),
            locked: false,
            tint: None,
        },
        Tile {
            col: 0,
            line: 1,
            w: 2,
            h: 1,
            content: TileContent::Widget(Widget::Network),
            locked: false,
            tint: None,
        },
        Tile {
            col: 2,
            line: 0,
            w: 2,
            h: 2,
            content: TileContent::Widget(Widget::NowPlaying),
            locked: false,
            tint: None,
        },
        Tile {
            col: 4,
            line: 0,
            w: 2,
            h: 1,
            content: TileContent::Widget(Widget::Cpu),
            locked: false,
            tint: None,
        },
        Tile {
            col: 4,
            line: 1,
            w: 2,
            h: 1,
            content: TileContent::Widget(Widget::Memory),
            locked: false,
            tint: None,
        },
        Tile {
            col: 6,
            line: 0,
            w: 2,
            h: 1,
            content: TileContent::Widget(Widget::Storage),
            locked: false,
            tint: None,
        },
        Tile {
            col: 6,
            line: 1,
            w: 2,
            h: 1,
            content: TileContent::Widget(Widget::DeviceBattery),
            locked: false,
            tint: None,
        },
        Tile {
            col: 8,
            line: 0,
            w: 2,
            h: 2,
            content: TileContent::Widget(Widget::KeyboardLayout),
            locked: false,
            tint: None,
        },
    ];
    row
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
        tint: None,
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
        custom_width: None,
        custom_height: None,
        window_scale: super::DEFAULT_WINDOW_SCALE,
        page_scroll: super::PageScrollSettings::default(),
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
