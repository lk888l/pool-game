//! Inline in the overview footer so picking a rack never opens a modal.
use super::{Controls, Language, Replay, Settings, ink};
use bevy::{prelude::*, text::FontWeight, ui::RelativeCursorPosition};
use billiards_game::{Rack, Session, SessionPhase};

#[derive(Component)]
pub struct RackButton(pub Rack);

#[derive(Component)]
pub struct RackMenu {
    practice: bool,
}

pub(super) fn spawn(
    p: &mut ChildSpawnerCommands,
    lang: &Language,
    font: impl Fn(f32, FontWeight) -> TextFont,
) {
    for practice in [false, true] {
        spawn_page(p, lang, &font, practice);
    }
}

fn spawn_page(
    p: &mut ChildSpawnerCommands,
    lang: &Language,
    font: &impl Fn(f32, FontWeight) -> TextFont,
    practice: bool,
) {
    let (title, toggle) = if practice {
        (
            lang.text("练球球形", "Practice"),
            lang.text("P  普通摆球", "P  Opening racks"),
        )
    } else {
        (
            lang.text("一键摆球", "Rack"),
            lang.text("P  练球球形", "P  Practice"),
        )
    };
    p.spawn((
        RackMenu { practice },
        Node {
            display: Display::None,
            align_items: AlignItems::Center,
            column_gap: px(6),
            flex_wrap: FlexWrap::Wrap,
            row_gap: px(4),
            ..default()
        },
    ))
    .with_children(|menu| {
        menu.spawn((
            Text::new(title),
            font(13., FontWeight::MEDIUM),
            TextColor(ink(222, 184, 114)),
            Node {
                margin: UiRect::right(px(5)),
                ..default()
            },
        ));
        for rack in Rack::ALL
            .into_iter()
            .filter(|r| r.is_practice() == practice)
        {
            let name = match rack {
                Rack::ChineseEight => lang.text("中式 8 球", "Chinese 8"),
                Rack::Nine => lang.text("9 球", "9-ball"),
                Rack::Six => lang.text("6 球", "6-ball"),
                Rack::Four => lang.text("4 球", "4-ball"),
                Rack::SnakeHorizontal => lang.text("1  横向蛇彩", "1  Horizontal snake"),
                Rack::SnakeVertical => lang.text("2  纵向蛇彩", "2  Vertical snake"),
            };
            menu.spawn((
                RackButton(rack),
                RelativeCursorPosition::default(),
                Node {
                    height: px(36),
                    padding: UiRect::horizontal(px(11)),
                    column_gap: px(7),
                    align_items: AlignItems::Center,
                    border: UiRect::all(px(1)),
                    border_radius: BorderRadius::all(px(5)),
                    ..default()
                },
                BorderColor::all(Color::NONE),
                BackgroundColor::default(),
            ))
            .with_children(|button| {
                // Five markers keep a long line readable in the 24 px diagram.
                let rows: &[&[u8]] = match rack {
                    Rack::SnakeHorizontal => &[&[1], &[4], &[8], &[12], &[15]],
                    Rack::SnakeVertical => &[&[1, 4, 8, 12, 15]],
                    _ => rack.rows(),
                };
                let dy = if practice || rows.len() == 5 { 5. } else { 6. };
                let dx = if practice { dy } else { dy * 0.866 };
                let size = dy - 1.;
                button
                    .spawn(Node {
                        width: px(24),
                        height: px(26),
                        ..default()
                    })
                    .with_children(|icon| {
                        for (i, row) in rows.iter().enumerate() {
                            for (j, &number) in row.iter().enumerate() {
                                let x = i as f32 - (rows.len() - 1) as f32 * 0.5;
                                let y = j as f32 - (row.len() - 1) as f32 * 0.5;
                                icon.spawn((
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: px(12. + x * dx - size * 0.5),
                                        top: px(13. + y * dy - size * 0.5),
                                        width: px(size),
                                        height: px(size),
                                        border_radius: BorderRadius::MAX,
                                        ..default()
                                    },
                                    BackgroundColor(if rack == Rack::ChineseEight && number == 8 {
                                        ink(12, 14, 15)
                                    } else if rack != Rack::ChineseEight && number == 1 {
                                        ink(255, 199, 81)
                                    } else {
                                        ink(224, 235, 229)
                                    }),
                                ));
                            }
                        }
                    });
                button.spawn((
                    Text::new(name),
                    font(14., FontWeight::MEDIUM),
                    TextColor(ink(242, 241, 232)),
                ));
            });
        }
        menu.spawn((
            Text::new(toggle),
            font(13., FontWeight::MEDIUM),
            TextColor(ink(122, 198, 158)),
            Node {
                margin: UiRect::left(px(6)),
                ..default()
            },
        ));
    });
}

pub fn update_racks(
    session: Res<Session>,
    controls: Res<Controls>,
    settings: Res<Settings>,
    replay: Res<Replay>,
    mut menus: Query<(&RackMenu, &mut Node)>,
    mut buttons: Query<(
        &RackButton,
        &RelativeCursorPosition,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
) {
    let show = session.current_rack().is_some()
        && session.phase() == SessionPhase::Ready
        && controls.overhead()
        && controls.engaged
        && !controls.help
        && controls.placement.is_none()
        && replay.player.is_none()
        && settings.draft.is_none();
    for (menu, mut node) in &mut menus {
        let display = if show && menu.practice == controls.practice_racks {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
    if !show {
        return;
    }
    for (button, cursor, mut bg, mut border) in &mut buttons {
        let active = session.current_rack() == Some(button.0);
        let color = if cursor.cursor_over() {
            ink(53, 103, 91)
        } else if active {
            ink(25, 81, 68)
        } else {
            ink(36, 44, 49)
        };
        bg.set_if_neq(BackgroundColor(color));
        border.set_if_neq(BorderColor::all(if active {
            ink(122, 198, 158)
        } else {
            Color::NONE
        }));
    }
}
