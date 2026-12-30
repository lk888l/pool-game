//! Full-window presentation of the table picker. Only the visible
//! previews are requested from the asset server.
use bevy::{prelude::*, text::FontWeight, ui::RelativeCursorPosition};
use billiards_game::Session;

use super::{Choice, Failure, Picker};
use crate::{
    hud::Language,
    panel::{Action, BASE, GOLD, MINT, MUTED, PAPER},
    tables::{Style, TableCatalog, TableSet},
};

const CARDS_PER_PAGE: usize = 3;

#[derive(Component)]
pub struct Screen;

pub fn scale(window: &Window) -> f32 {
    (window.width() / 1280.)
        .min(window.height() / 740.)
        .clamp(0.1, 1.5)
}

// Rebuild the small UI tree on navigation only. Reuse the preview handles
// from the asset server and never create a second 3D camera or cabinet.
pub fn display(
    mut commands: Commands,
    picker: Res<Picker>,
    catalog: Res<TableCatalog>,
    session: Res<Session>,
    lang: Res<Language>,
    server: Res<AssetServer>,
    screen: Query<Entity, With<Screen>>,
) {
    if !picker.is_changed() {
        return;
    }
    for entity in &screen {
        commands.entity(entity).despawn();
    }
    let table = &session.setup().table;
    let (Some(index), Some(set)) = (picker.selected, catalog.selectable(&table.id)) else {
        return;
    };
    let Some(selected) = set.styles().get(index) else {
        return;
    };
    let changed = set.active().id != selected.id;
    let size = format!(
        "{:.0} × {:.0} mm",
        table.length_m * 1000.,
        table.width_m * 1000.
    );
    commands
        .spawn((
            Screen,
            GlobalZIndex(40),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgb_u8(10, 20, 22)),
            BackgroundGradient::from(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb_u8(19, 43, 42)),
                ColorStop::auto(Color::srgb_u8(12, 23, 26)),
                ColorStop::auto(Color::srgb_u8(9, 16, 20)),
            ])),
        ))
        .with_children(|root| {
            root.spawn(Node {
                width: px(1156),
                flex_direction: FlexDirection::Column,
                row_gap: px(24),
                ..default()
            })
            .with_children(|p| {
                header(p, &lang, &size, set.styles().len());
                previews(p, &lang, &server, set, index);
                let (message, color) = status(&lang, picker.error, changed);
                label(p, &lang, message, 17., color);
                footer(p, &lang, changed);
            });
        });
}

fn header(p: &mut ChildSpawnerCommands, lang: &Language, size: &str, count: usize) {
    p.spawn(row()).with_children(|header| {
        label(
            header,
            lang,
            lang.text("球桌配置", "Choose a table"),
            36.,
            PAPER,
        );
        label(header, lang, size, 17., MUTED);
        spacer(header);
        if count > CARDS_PER_PAGE {
            button(
                header,
                lang,
                Choice::Previous,
                lang.text("上一张", "Previous"),
            );
            button(header, lang, Choice::Next, lang.text("下一张", "Next"));
        } else {
            label(
                header,
                lang,
                lang.text("方向键 ← → 选择球桌", "Use left and right to select"),
                16.,
                MUTED,
            );
        }
    });
}

fn previews(
    p: &mut ChildSpawnerCommands,
    lang: &Language,
    server: &AssetServer,
    set: &TableSet,
    index: usize,
) {
    let styles = set.styles();
    // Keep the last page full, including when only two styles are installed.
    let count = styles.len().min(CARDS_PER_PAGE);
    let first = (index / count * count).min(styles.len() - count);
    p.spawn(Node {
        column_gap: px(24),
        align_items: AlignItems::Stretch,
        ..row()
    })
    .with_children(|cards| {
        for (i, style) in styles.iter().enumerate().skip(first).take(count) {
            card(
                cards,
                lang,
                server,
                style,
                i,
                index == i,
                style.id == set.active().id,
            );
        }
    });
}

fn status(lang: &Language, error: Option<Failure>, changed: bool) -> (&'static str, Color) {
    match error {
        Some(Failure::Save) => (lang.text(
            "未能保存。请检查个人设置文件的格式和写入权限。",
            "Could not save. Check the player profile and write permissions.",
        ), GOLD),
        Some(Failure::Restart) => (lang.text(
            "已保存，自动重启失败。请手动重新打开游戏。",
            "Saved. Automatic restart failed. Reopen the game manually.",
        ), GOLD),
        None if changed => (lang.text(
            "换桌在下次启动时生效。立即重启会保存全部设置，并开始新球局。",
            "The table changes on next launch. Restarting saves all settings and starts a new game.",
        ), PAPER),
        None => (lang.text(
            "已选中本局球桌。保存设置后可继续本局。",
            "This table is in use. Save settings to continue playing.",
        ), MUTED),
    }
}

fn footer(p: &mut ChildSpawnerCommands, lang: &Language, changed: bool) {
    p.spawn((
        Node {
            padding: UiRect::top(px(22)),
            border: UiRect::top(px(1)),
            ..row()
        },
        BorderColor::all(Color::srgb_u8(56, 76, 76)),
    ))
    .with_children(|footer| {
        button(
            footer,
            lang,
            Choice::Back,
            lang.text("返回设置   Esc", "Back   Esc"),
        );
        spacer(footer);
        if changed {
            button(
                footer,
                lang,
                Choice::Save,
                lang.text("仅保存，稍后重启   F2", "Save for next launch   F2"),
            );
            button(
                footer,
                lang,
                Choice::Confirm,
                lang.text("保存并重启游戏   Enter", "Save and restart   Enter"),
            );
        } else {
            button(
                footer,
                lang,
                Choice::Confirm,
                lang.text("保存并返回游戏   Enter", "Save and resume   Enter"),
            );
        }
    });
}

fn row() -> Node {
    Node {
        width: percent(100),
        column_gap: px(16),
        align_items: AlignItems::Center,
        ..default()
    }
}

fn spacer(p: &mut ChildSpawnerCommands) {
    p.spawn(Node {
        flex_grow: 1.,
        ..default()
    });
}

fn label(p: &mut ChildSpawnerCommands, lang: &Language, text: &str, size: f32, color: Color) {
    let weight = if size >= 20. {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::MEDIUM
    };
    p.spawn((Text::new(text), lang.font(size, weight), TextColor(color)));
}

fn button(p: &mut ChildSpawnerCommands, lang: &Language, choice: Choice, text: &str) {
    p.spawn((
        Action::Table(choice),
        RelativeCursorPosition::default(),
        Node {
            height: px(52),
            padding: UiRect::horizontal(px(24)),
            align_items: AlignItems::Center,
            border_radius: BorderRadius::all(px(7)),
            ..default()
        },
        BackgroundColor(BASE),
    ))
    .with_children(|b| {
        let ink = if choice == Choice::Confirm {
            Color::srgb_u8(10, 38, 30)
        } else {
            PAPER
        };
        label(b, lang, text, 17., ink);
    });
}

fn card(
    p: &mut ChildSpawnerCommands,
    lang: &Language,
    server: &AssetServer,
    style: &Style,
    index: usize,
    selected: bool,
    active: bool,
) {
    let locale = usize::from(!lang.chinese);
    let accent = if selected {
        MINT
    } else {
        Color::srgb_u8(66, 83, 85)
    };
    p.spawn((
        Action::Table(Choice::Select(index)),
        RelativeCursorPosition::default(),
        Node {
            flex_basis: px(0),
            flex_grow: 1.,
            min_width: px(0),
            flex_direction: FlexDirection::Column,
            border: UiRect::all(px(3)),
            border_radius: BorderRadius::all(px(12)),
            overflow: Overflow::clip(),
            ..default()
        },
        BorderColor::all(accent),
        BackgroundColor(BASE),
        BoxShadow::new(Color::BLACK.with_alpha(0.32), px(0), px(8), px(0), px(18)),
    ))
    .with_children(|card| {
        card.spawn((
            ImageNode::new(server.load(style.preview.clone())),
            Node {
                width: percent(100),
                aspect_ratio: Some(16. / 9.),
                border_radius: BorderRadius::top(px(9)),
                ..default()
            },
        ));
        card.spawn(Node {
            padding: UiRect::axes(px(18), px(20)),
            flex_direction: FlexDirection::Column,
            row_gap: px(6),
            ..default()
        })
        .with_children(|caption| {
            caption.spawn(row()).with_children(|title| {
                label(
                    title,
                    lang,
                    &style.name[locale],
                    24.,
                    if selected { MINT } else { PAPER },
                );
                spacer(title);
                title
                    .spawn((
                        Node {
                            width: px(24),
                            height: px(24),
                            border: UiRect::all(px(2)),
                            border_radius: BorderRadius::MAX,
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        BorderColor::all(if selected { MINT } else { MUTED }),
                    ))
                    .with_children(|ring| {
                        if selected {
                            ring.spawn((
                                Node {
                                    width: px(12),
                                    height: px(12),
                                    border_radius: BorderRadius::MAX,
                                    ..default()
                                },
                                BackgroundColor(MINT),
                            ));
                        }
                    });
            });
            label(caption, lang, &style.description[locale], 16., MUTED);
        });
        if active {
            card.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: px(16),
                    top: px(16),
                    padding: UiRect::axes(px(13), px(6)),
                    border_radius: BorderRadius::all(px(5)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.03, 0.07, 0.08, 0.93)),
            ))
            .with_children(|badge| label(badge, lang, lang.text("使用中", "In use"), 15., GOLD));
        }
    });
}

pub fn highlight(
    picker: Res<Picker>,
    mut buttons: Query<(&Action, &RelativeCursorPosition, &mut BackgroundColor)>,
) {
    let Some(index) = picker.selected else {
        return;
    };
    for (action, cursor, mut background) in &mut buttons {
        let Action::Table(choice) = action else {
            continue;
        };
        let color = match (*choice, cursor.cursor_over()) {
            (Choice::Confirm, true) => Color::srgb_u8(154, 239, 205),
            (Choice::Confirm, false) => MINT,
            (Choice::Select(i), _) if i == index => Color::srgb_u8(22, 60, 52),
            (_, true) => Color::srgb_u8(48, 79, 77),
            _ => BASE,
        };
        background.set_if_neq(BackgroundColor(color));
    }
}
