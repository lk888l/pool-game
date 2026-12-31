//! Mouse and keyboard editor for the active training table.
pub mod table_picker;

use bevy::{prelude::*, text::FontWeight, ui::RelativeCursorPosition, window::PrimaryWindow};
use billiards_domain::{BallFriction, ShotCommand};
use billiards_game::{Session, SessionPhase};

use crate::{
    controls::preview_speeds,
    hud::Language,
    settings::{
        CueKind, CueProfile, Draft, LightingQuality, Settings, SideSpinMode, StrokePowerMode,
        TipHardness,
    },
};

enum Field {
    Scalar(fn(&Draft) -> f32, fn(&mut Draft, f32)),
    RailSpeed(usize),
    BallSpeed(usize),
    BallGrip,
    CueSpeed(CueKind),
    Shaft,
    Bend,
    Volume,
}

// Generate both accessors from one field path. Rendering a slider only
// needs shared access to Settings, even when the editor is open.
macro_rules! scalar {
    ($($field:tt)+) => {
        Field::Scalar(|d| d.$($field)+, |d, value| d.$($field)+ = value)
    };
}

struct Slider {
    label: [&'static str; 2],
    min: f32,
    max: f32,
    step: f32,
    field: Field,
}

impl Slider {
    fn value(&self, d: &Draft) -> f32 {
        match self.field {
            Field::Scalar(read, _) => read(d),
            Field::RailSpeed(i) => d.cloth.impact_range_mps[i],
            Field::BallSpeed(i) => d.cloth.ball_impact_range()[i],
            Field::BallGrip if d.cloth.ball_friction == BallFriction::Frictionless => 0.0,
            Field::BallGrip => d.cloth.ball_friction_scale,
            Field::CueSpeed(cue) => d.cue_speeds_mps.limit(cue, d.cloth.max_speed_mps),
            Field::Shaft => d.cue_profiles.get(d.cue).hardness as f32,
            Field::Bend => d.cue_profiles.get(d.cue).snooker_bend_mm(),
            Field::Volume => d.aim.strike_volume,
        }
    }

    fn change(&self, d: &mut Draft, value: f32) {
        let rounded = if value >= self.max {
            self.max
        } else {
            ((value / self.step).round() * self.step).clamp(self.min, self.max)
        };
        match self.field {
            Field::Scalar(_, write) => write(d, rounded),
            Field::RailSpeed(i) | Field::BallSpeed(i) => {
                let c = &mut d.cloth;
                // Split the shared interval of a legacy profile on first edit.
                let ball_range = c.ball_impact_range_mps.get_or_insert(c.impact_range_mps);
                let range = if matches!(self.field, Field::BallSpeed(_)) {
                    ball_range
                } else {
                    &mut c.impact_range_mps
                };
                range[i] = rounded;
                if range[1] <= range[0] {
                    range[1] = range[0] + 0.1;
                }
            }
            Field::BallGrip => {
                d.cloth.ball_friction = BallFriction::Alciatore;
                d.cloth.ball_friction_scale = rounded;
            }
            Field::CueSpeed(cue) => {
                d.cue_speeds_mps.set(cue, rounded);
                return;
            }
            Field::Shaft => {
                d.cue_profiles.edit(d.cue).hardness = rounded as u8;
                return;
            }
            Field::Bend => {
                d.cue_profiles.edit(d.cue).bend_mm = Some((rounded * 10.).round() / 10.);
                return;
            }
            Field::Volume => {
                d.aim.strike_volume = rounded;
                return;
            }
        }
        // Preserve valid ordering even for custom catalogs with wider bounds.
        let c = &mut d.cloth;
        c.rail_restitution_drop = c.rail_restitution_drop.min(c.rail_restitution);
        c.ball_restitution_drop = c.ball_restitution_drop.min(c.ball_restitution);
    }

    fn fraction(&self, value: f32) -> f32 {
        if self.min == self.max {
            return 1.;
        }
        ((value - self.min) / (self.max - self.min)).clamp(0., 1.)
    }
}

const PAGES: [&[Slider]; 3] = [
    &[
        Slider {
            label: ["库边回弹", "Rail rebound"],
            min: 0.40,
            max: 0.95,
            step: 0.005,
            field: scalar!(cloth.rail_restitution),
        },
        Slider {
            label: ["重碰库降幅", "Hard rail loss"],
            min: 0.,
            max: 0.35,
            step: 0.005,
            field: scalar!(cloth.rail_restitution_drop),
        },
        Slider {
            label: ["库布摩擦", "Rail friction"],
            min: 0.,
            max: 0.30,
            step: 0.005,
            field: scalar!(cloth.rail_friction),
        },
        Slider {
            label: ["球球回弹", "Ball rebound"],
            min: 0.8,
            max: 1.,
            step: 0.005,
            field: scalar!(cloth.ball_restitution),
        },
        Slider {
            label: ["重碰球降幅", "Hard ball loss"],
            min: 0.,
            max: 0.15,
            step: 0.005,
            field: scalar!(cloth.ball_restitution_drop),
        },
        Slider {
            label: ["球间摩擦倍率", "Ball grip"],
            min: 0.,
            max: 2.,
            step: 0.02,
            field: Field::BallGrip,
        },
    ],
    &[
        Slider {
            label: ["滑动摩擦", "Slide friction"],
            min: 0.08,
            max: 0.4,
            step: 0.005,
            field: scalar!(cloth.slide_friction),
        },
        Slider {
            label: ["滚动阻力", "Roll drag"],
            min: 0.005,
            max: 0.03,
            step: 0.0005,
            field: scalar!(cloth.roll_friction),
        },
        Slider {
            label: ["侧旋衰减 rad/s²", "Spin rad/s²"],
            min: 0.1,
            max: 30.,
            step: 0.1,
            field: scalar!(cloth.spin_decel_rad_s2),
        },
        Slider {
            label: ["碰库前后旋衰减", "Roll loss at rail"],
            min: 0.10,
            max: 2.00,
            step: 0.05,
            field: scalar!(cloth.rail_roll_loss_scale),
        },
        Slider {
            label: ["库边降弹起点", "Rail start m/s"],
            min: 0.,
            max: 2.,
            step: 0.05,
            field: Field::RailSpeed(0),
        },
        Slider {
            label: ["库边降弹终点", "Rail end m/s"],
            min: 2.5,
            max: 6.5,
            step: 0.05,
            field: Field::RailSpeed(1),
        },
        Slider {
            label: ["球球降弹起点", "Ball start m/s"],
            min: 0.,
            max: 2.,
            step: 0.05,
            field: Field::BallSpeed(0),
        },
        Slider {
            label: ["球球降弹终点", "Ball end m/s"],
            min: 2.5,
            max: 12.,
            step: 0.05,
            field: Field::BallSpeed(1),
        },
    ],
    &[
        Slider {
            label: ["横向 mrad/px", "Yaw mrad/px"],
            min: 0.1,
            max: 3.,
            step: 0.01,
            field: scalar!(aim.yaw_mrad),
        },
        Slider {
            label: ["纵向 mrad/px", "Pitch mrad/px"],
            min: 0.1,
            max: 3.,
            step: 0.01,
            field: scalar!(aim.pitch_mrad),
        },
        Slider {
            label: ["精瞄倍率", "Fine aim"],
            min: 0.02,
            max: 1.,
            step: 0.01,
            field: scalar!(aim.fine_scale),
        },
        Slider {
            label: ["平滑时间 ms", "Smoothing ms"],
            min: 0.,
            max: 60.,
            step: 1.,
            field: scalar!(aim.smoothing_ms),
        },
        Slider {
            label: ["运杆行程倍率", "Cue travel"],
            min: 0.25,
            max: 2.,
            step: 0.01,
            field: scalar!(aim.stroke_scale),
        },
        Slider {
            label: ["出杆偏移倍率", "Squirt scale"],
            min: 0.0,
            max: ShotCommand::MAX_SQUIRT_SCALE,
            step: 0.05,
            field: scalar!(aim.squirt_scale),
        },
    ],
];

const MOUSE_PAGE: usize = 2;
const POWER_ROW: usize = PAGES[MOUSE_PAGE].len();
// Preserve the shortcut from the first slider to side spin via ArrowUp.
const SIDE_SPIN_ROW: usize = POWER_ROW + 1;
const CUE_PAGE: usize = PAGES.len();
const FEEL_PAGE: usize = CUE_PAGE + 1;
const LIGHTING_PAGE: usize = FEEL_PAGE + 1;
const FEEL_SLIDERS: &[Slider] = &[
    Slider {
        label: ["杆身硬弹", "Stiff / flex"],
        min: CueProfile::MIN as f32,
        max: CueProfile::MAX as f32,
        step: 1.,
        field: Field::Shaft,
    },
    Slider {
        label: ["压杆幅度", "Cue bend"],
        min: 0.,
        max: CueProfile::MAX_BEND_MM,
        step: 0.1,
        field: Field::Bend,
    },
];

fn feel_sliders(cue: CueKind) -> &'static [Slider] {
    if cue == CueKind::Snooker {
        FEEL_SLIDERS
    } else {
        &FEEL_SLIDERS[..1]
    }
}

fn sliders(page: usize, cue: CueKind, cues: &[Slider]) -> &[Slider] {
    match page {
        CUE_PAGE => cues,
        FEEL_PAGE => feel_sliders(cue),
        LIGHTING_PAGE => &[],
        _ => PAGES[page],
    }
}

fn cue_sliders(cloth_limit: f32) -> [Slider; CueKind::PLAYABLE.len() + 1] {
    std::array::from_fn(|i| match CueKind::PLAYABLE.get(i) {
        Some(&cue) => Slider {
            label: [cue.name(true), cue.name(false)],
            min: 0.1_f32.min(cloth_limit),
            max: cloth_limit,
            step: 0.1,
            field: Field::CueSpeed(cue),
        },
        None => Slider {
            label: ["击球音量", "Strike volume"],
            min: 0.,
            max: 1.,
            step: 0.05,
            field: Field::Volume,
        },
    })
}

#[derive(Component, Clone, Copy, PartialEq)]
pub enum Action {
    OpenTables,
    Table(table_picker::Choice),
    Page(usize),
    Cue(CueKind),
    SideSpin(SideSpinMode),
    StrokePower(StrokePowerMode),
    Lighting(LightingQuality),
    Tip(TipHardness),
    ResetCue,
    Slide(usize),
    Calibrate,
    Reset,
    Cancel,
    Apply,
}

#[derive(Component)]
pub enum Part {
    TableEntry,
    Root,
    Row(usize),
    MouseChoice,
    Lighting,
    Feel,
    Calibration,
    Fill(usize),
}

#[derive(Component)]
pub enum Caption {
    Label(usize),
    Value(usize),
    MouseChoice(usize),
    Reference,
    Tip,
    Preview(usize),
    PreviewNote,
    Summary,
}

const MINT: Color = Color::srgb(0.47, 0.88, 0.72);
const PAPER: Color = Color::srgb(0.94, 0.95, 0.92);
const GOLD: Color = Color::srgb(0.94, 0.79, 0.53);
const MUTED: Color = Color::srgb(0.69, 0.74, 0.75);
const BASE: Color = Color::srgb(0.13, 0.16, 0.18);
const ACTIVE: Color = Color::srgb(0.11, 0.37, 0.31);

pub fn spawn(commands: &mut Commands, lang: &Language, font: impl Fn(f32, FontWeight) -> TextFont) {
    let line = |h| Node {
        height: px(h),
        width: percent(100),
        column_gap: px(6),
        align_items: AlignItems::Center,
        ..default()
    };
    let button = |action, name: String| {
        let color = match action {
            Action::OpenTables => MINT,
            Action::Reset => GOLD,
            _ => PAPER,
        };
        (
            action,
            RelativeCursorPosition::default(),
            Node {
                flex_grow: 1.,
                flex_basis: px(0),
                height: percent(100),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(px(5)),
                ..default()
            },
            BackgroundColor(BASE),
            children![(
                Text::new(name),
                font(13., FontWeight::MEDIUM),
                TextColor(color)
            )],
        )
    };
    commands
        .spawn((
            Part::Root,
            GlobalZIndex(20),
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                right: px(20),
                top: px(20),
                width: px(474),
                padding: UiRect::all(px(20)),
                row_gap: px(10),
                flex_direction: FlexDirection::Column,
                border_radius: BorderRadius::all(px(10)),
                border: UiRect::all(px(1)),
                ..default()
            },
            BorderColor::all(Color::srgba(0.62, 0.76, 0.72, 0.38)),
            BackgroundColor(Color::srgb(0.055, 0.074, 0.085)),
        ))
        .with_children(|p| {
            p.spawn(line(34.)).with_children(|p| {
                p.spawn((
                    Node {
                        width: px(290),
                        ..default()
                    },
                    Text::new(lang.text("训练设置", "Training settings")),
                    font(21., FontWeight::SEMIBOLD),
                    TextColor(PAPER),
                ));
                p.spawn((
                    Part::TableEntry,
                    button(
                        Action::OpenTables,
                        lang.text("球桌配置   T", "Tables   T").to_owned(),
                    ),
                ));
            });
            p.spawn(line(37.)).with_children(|p| {
                for cue in CueKind::PLAYABLE {
                    p.spawn(button(
                        Action::Cue(cue),
                        format!("{}\n{:.1} mm", cue.name(lang.chinese), cue.tip_mm()),
                    ));
                }
            });
            p.spawn(line(33.)).with_children(|p| {
                for (i, label) in [
                    lang.text("碰撞", "Impact"),
                    lang.text("台面与球速", "Cloth"),
                    lang.text("鼠标与出杆", "Mouse"),
                    lang.text("球杆参数", "Cues"),
                    lang.text("球杆打感", "Cue feel"),
                    lang.text("画面", "Graphics"),
                ]
                .into_iter()
                .enumerate()
                {
                    p.spawn(button(Action::Page(i), label.to_owned()));
                }
            });
            p.spawn((
                Caption::Summary,
                Text::default(),
                font(13., FontWeight::NORMAL),
                TextColor(MINT),
            ));
            for i in 0..PAGES.iter().map(|p| p.len()).max().unwrap() {
                p.spawn((Part::Row(i), line(32.))).with_children(|p| {
                    p.spawn((
                        Caption::Label(i),
                        Node {
                            width: px(114),
                            ..default()
                        },
                        Text::default(),
                        font(14., FontWeight::MEDIUM),
                        TextColor(PAPER),
                    ));
                    p.spawn((
                        Action::Slide(i),
                        RelativeCursorPosition::default(),
                        Node {
                            flex_grow: 1.,
                            height: percent(100),
                            align_items: AlignItems::Center,
                            ..default()
                        },
                    ))
                    .with_children(|p| {
                        p.spawn((
                            Node {
                                width: percent(100),
                                height: px(5),
                                border_radius: BorderRadius::all(px(3)),
                                ..default()
                            },
                            BackgroundColor(BASE),
                        ))
                        .with_children(|p| {
                            p.spawn((
                                Part::Fill(i),
                                Node {
                                    height: percent(100),
                                    border_radius: BorderRadius::all(px(3)),
                                    ..default()
                                },
                                BackgroundColor(MINT),
                            ))
                            .with_children(|p| {
                                p.spawn((
                                    Node {
                                        position_type: PositionType::Absolute,
                                        right: px(-6),
                                        top: px(-4),
                                        width: px(13),
                                        height: px(13),
                                        border_radius: BorderRadius::all(px(7)),
                                        ..default()
                                    },
                                    BackgroundColor(PAPER),
                                ));
                            });
                        });
                    });
                    p.spawn((
                        Caption::Value(i),
                        Node {
                            width: px(61),
                            margin: UiRect::left(px(9)),
                            ..default()
                        },
                        Text::default(),
                        font(14., FontWeight::MEDIUM),
                        TextColor(GOLD),
                    ));
                });
            }
            p.spawn((Part::Lighting, line(38.))).with_children(|p| {
                for (mode, label) in [
                    (
                        LightingQuality::Performance,
                        lang.text("流畅", "Performance"),
                    ),
                    (LightingQuality::Balanced, lang.text("均衡", "Balanced")),
                    (LightingQuality::Cinematic, lang.text("高画质", "Cinematic")),
                ] {
                    p.spawn(button(Action::Lighting(mode), label.to_owned()));
                }
            });
            for (row, title, options) in [
                (
                    POWER_ROW,
                    lang.text("击球力度模式", "Shot power"),
                    [
                        (
                            Action::StrokePower(StrokePowerMode::MouseSpeed),
                            lang.text("鼠标速度", "Mouse speed"),
                        ),
                        (
                            Action::StrokePower(StrokePowerMode::Strict),
                            lang.text("严格发力", "Strict"),
                        ),
                    ],
                ),
                (
                    SIDE_SPIN_ROW,
                    lang.text("左右加塞", "Side spin"),
                    [
                        (
                            Action::SideSpin(SideSpinMode::BridgePivot),
                            lang.text("手架旋转", "Bridge pivot"),
                        ),
                        (
                            Action::SideSpin(SideSpinMode::Parallel),
                            lang.text("平行移动", "Parallel shift"),
                        ),
                    ],
                ),
            ] {
                p.spawn((Part::MouseChoice, line(34.))).with_children(|p| {
                    p.spawn((
                        Caption::MouseChoice(row),
                        Node {
                            width: px(114),
                            ..default()
                        },
                        Text::new(title),
                        font(14., FontWeight::MEDIUM),
                        TextColor(PAPER),
                    ));
                    for (action, label) in options {
                        p.spawn(button(action, label.to_owned()));
                    }
                });
            }
            p.spawn((
                Part::Feel,
                Node {
                    display: Display::None,
                    flex_direction: FlexDirection::Column,
                    row_gap: px(10),
                    ..default()
                },
            ))
            .with_children(|p| {
                p.spawn(line(34.)).with_children(|p| {
                    p.spawn((
                        Caption::Tip,
                        Node {
                            width: px(114),
                            ..default()
                        },
                        Text::new(lang.text("皮头硬度", "Tip hardness")),
                        font(14., FontWeight::MEDIUM),
                        TextColor(PAPER),
                    ));
                    for tip in TipHardness::ALL {
                        p.spawn(button(Action::Tip(tip), tip.label(lang.chinese).to_owned()));
                    }
                });
                p.spawn(line(30.)).with_children(|p| {
                    p.spawn((
                        Node {
                            width: px(295),
                            ..default()
                        },
                        Text::new(
                            lang.text("中杆输入速度预览  (m/s)", "Centre-hit input speed  (m/s)"),
                        ),
                        font(14., FontWeight::MEDIUM),
                        TextColor(PAPER),
                    ));
                    p.spawn(button(
                        Action::ResetCue,
                        lang.text("恢复此杆打感", "Reset cue feel").to_owned(),
                    ));
                });
                p.spawn(line(72.)).with_children(|p| {
                    for (i, label) in [
                        lang.text("轻推  0.5×", "Light  0.5×"),
                        lang.text("自然  1×", "Natural  1×"),
                        lang.text("重击  2×", "Firm  2×"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        p.spawn((
                            Node {
                                flex_grow: 1.,
                                flex_basis: px(0),
                                height: percent(100),
                                flex_direction: FlexDirection::Column,
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                row_gap: px(3),
                                border_radius: BorderRadius::all(px(5)),
                                ..default()
                            },
                            BackgroundColor(BASE),
                            children![
                                (
                                    Text::new(label),
                                    font(13., FontWeight::MEDIUM),
                                    TextColor(MUTED)
                                ),
                                (
                                    Caption::Preview(i),
                                    Text::default(),
                                    font(20., FontWeight::SEMIBOLD),
                                    TextColor(MINT)
                                ),
                            ],
                        ));
                    }
                });
                p.spawn((
                    Caption::PreviewNote,
                    Text::default(),
                    font(13., FontWeight::NORMAL),
                    TextColor(MUTED),
                ));
            });
            p.spawn((Part::Calibration, line(32.))).with_children(|p| {
                p.spawn(button(
                    Action::Calibrate,
                    lang.text("三杆校准  K", "Calibrate  K").to_owned(),
                ));
                p.spawn((
                    Caption::Reference,
                    Node {
                        width: px(285),
                        padding: UiRect::left(px(10)),
                        ..default()
                    },
                    Text::default(),
                    font(13., FontWeight::MEDIUM),
                    TextColor(MINT),
                ));
            });
            p.spawn((
                Text::new(lang.text(
                    "方向键微调   ·   Tab 切页   ·   C 换杆   ·   K 三杆校准",
                    "Arrows adjust   /   Tab page   /   C cue   /   K calibrate",
                )),
                font(12., FontWeight::NORMAL),
                TextColor(MUTED),
            ));
            p.spawn(line(38.)).with_children(|p| {
                for (action, name) in [
                    (Action::Reset, lang.text("恢复全部默认", "Reset all")),
                    (Action::Cancel, lang.text("取消  Esc", "Cancel  Esc")),
                    (Action::Apply, lang.text("保存  F2", "Save  F2")),
                ] {
                    p.spawn(button(action, name.to_owned()));
                }
            });
        });
}

pub fn input(
    mut settings: ResMut<Settings>,
    mut session: ResMut<Session>,
    replay: Res<crate::replay::Replay>,
    (keys, buttons): (Res<ButtonInput<KeyCode>>, Res<ButtonInput<MouseButton>>),
    window: Single<&Window, With<PrimaryWindow>>,
    actions: Query<(&Action, &RelativeCursorPosition)>,
    mut tables: table_picker::PickerInput,
) {
    if settings.consumed {
        settings.consumed = false;
    }
    if !window.focused || replay.player.is_some() {
        settings.calibration = None;
        if let Some(d) = &mut settings.draft {
            d.dragging = None;
        }
        return;
    }
    let toggle = keys.just_pressed(KeyCode::F2);
    if settings.draft.is_none() {
        if toggle && session.phase() != SessionPhase::InMotion {
            settings.apply_to(&mut session);
            settings.open(&session);
        }
        return;
    }
    settings.consumed = true;
    if settings.calibration.is_some() {
        if keys.just_pressed(KeyCode::Escape) {
            settings.calibration = None;
        }
        return;
    }
    let clicked = buttons
        .just_pressed(MouseButton::Left)
        .then(|| {
            actions
                .iter()
                .find(|(_, c)| c.cursor_over())
                .map(|(a, _)| *a)
        })
        .flatten();
    if tables.handle(&mut settings, &mut session, &keys, clicked) {
        return;
    }
    if keys.just_pressed(KeyCode::Escape) || clicked == Some(Action::Cancel) {
        settings.draft = None;
        return;
    }
    if toggle || keys.just_pressed(KeyCode::Enter) || clicked == Some(Action::Apply) {
        settings.accept(&mut session);
        return;
    }
    let d = settings.draft.as_mut().unwrap();
    if keys.just_pressed(KeyCode::KeyK) || clicked == Some(Action::Calibrate) {
        d.dragging = None;
        d.page = CUE_PAGE;
        d.row = d.cue.playable_index().unwrap();
        settings.calibration = Some(default());
        return;
    }
    let previous_cue = d.cue;
    if clicked == Some(Action::Reset) || keys.just_pressed(KeyCode::Home) {
        d.table_style = None;
        d.cloth = session.original_cloth();
        d.aim = default();
        d.calibrated = false;
        d.cue = default();
        d.cue_speeds_mps = default();
        d.cue_profiles = default();
        d.lighting = default();
        d.dragging = None;
    }
    if let Some(Action::Cue(kind)) = clicked {
        d.cue = kind;
    } else if keys.just_pressed(KeyCode::KeyC) {
        d.cue = d.cue.next();
    }
    let next_page = match clicked {
        Some(Action::Page(page)) => Some(page),
        _ if keys.just_pressed(KeyCode::Tab) => Some((d.page + 1) % (LIGHTING_PAGE + 1)),
        _ => None,
    };
    if let Some(page) = next_page {
        d.page = page;
        d.row = 0;
        d.dragging = None;
    }
    let cues = cue_sliders(d.cloth.max_speed_mps);
    let page = sliders(d.page, d.cue, &cues);
    if d.cue != previous_cue {
        d.dragging = None;
        if d.page == FEEL_PAGE {
            // Preserve the tip selection when the snooker-only row comes or goes.
            d.row = if d.row == feel_sliders(previous_cue).len() {
                page.len()
            } else {
                0
            };
        }
    }
    if d.page == CUE_PAGE && (next_page.is_some() || d.cue != previous_cue) {
        d.row = d.cue.playable_index().unwrap();
    }
    if d.page == MOUSE_PAGE {
        match clicked {
            Some(Action::SideSpin(mode)) => {
                d.row = SIDE_SPIN_ROW;
                d.dragging = None;
                d.aim.side_spin_mode = mode;
            }
            Some(Action::StrokePower(mode)) => {
                d.row = POWER_ROW;
                d.dragging = None;
                d.aim.stroke_power_mode = mode;
            }
            _ => {}
        }
    }
    if d.page == FEEL_PAGE {
        match clicked {
            Some(Action::Tip(tip)) => {
                d.row = page.len();
                d.dragging = None;
                d.cue_profiles.edit(d.cue).tip = tip;
            }
            Some(Action::ResetCue) => {
                d.dragging = None;
                *d.cue_profiles.edit(d.cue) = d.cue.default_profile();
            }
            _ => {}
        }
        if buttons.just_pressed(MouseButton::Right)
            && let Some((Action::Slide(i), _)) = actions.iter().find(|(_, c)| c.cursor_over())
            && page.get(*i).is_some_and(|s| matches!(s.field, Field::Bend))
        {
            d.row = *i;
            d.dragging = None;
            d.cue_profiles.edit(d.cue).bend_mm = None;
        }
    }
    if d.page == LIGHTING_PAGE {
        let change = keys.just_pressed(KeyCode::ArrowRight) as i32
            - keys.just_pressed(KeyCode::ArrowLeft) as i32;
        if let Some(Action::Lighting(quality)) = clicked {
            d.lighting = quality;
        } else if change != 0 {
            let last = LightingQuality::ALL.len() as i32 - 1;
            d.lighting = LightingQuality::ALL[(d.lighting as i32 + change).clamp(0, last) as usize];
        }
        return;
    }
    let rows = match d.page {
        MOUSE_PAGE => SIDE_SPIN_ROW + 1,
        FEEL_PAGE => page.len() + 1,
        _ => page.len(),
    };
    if keys.just_pressed(KeyCode::ArrowDown) {
        d.row = (d.row + 1) % rows;
    } else if keys.just_pressed(KeyCode::ArrowUp) {
        d.row = (d.row + rows - 1) % rows;
    }
    let change = keys.just_pressed(KeyCode::ArrowRight) as i32
        - keys.just_pressed(KeyCode::ArrowLeft) as i32;
    if change != 0 {
        if let Some(slider) = page.get(d.row) {
            let next = slider.value(d) + change as f32 * slider.step;
            slider.change(d, next);
        } else if d.page == MOUSE_PAGE && d.row == POWER_ROW {
            d.aim.stroke_power_mode = if change < 0 {
                StrokePowerMode::MouseSpeed
            } else {
                StrokePowerMode::Strict
            };
        } else if d.page == MOUSE_PAGE {
            d.aim.side_spin_mode = if change < 0 {
                SideSpinMode::BridgePivot
            } else {
                SideSpinMode::Parallel
            };
        } else {
            let profile = d.cue_profiles.edit(d.cue);
            let index = (profile.tip as i32 + change).clamp(0, TipHardness::ALL.len() as i32 - 1);
            profile.tip = TipHardness::ALL[index as usize];
        }
    }
    if let Some(Action::Slide(i)) = clicked
        && i < page.len()
    {
        d.dragging = Some(i);
        d.row = i;
    }
    if !buttons.pressed(MouseButton::Left) {
        d.dragging = None;
    }
    if let Some(i) = d.dragging
        && i < page.len()
        && let Some((_, cursor)) = actions.iter().find(|(a, _)| **a == Action::Slide(i))
        && let Some(pos) = cursor.normalized
    {
        let slider = &page[i];
        slider.change(d, slider.min + (pos.x + 0.5) * (slider.max - slider.min));
    }
}

pub fn refresh(
    settings: Res<Settings>,
    lang: Res<Language>,
    mut parts: Query<(&Part, &mut Node)>,
    mut captions: Query<(&Caption, &mut Text, &mut TextColor)>,
    mut actions: Query<(&Action, &RelativeCursorPosition, &mut BackgroundColor)>,
    (window, mut scale): (Single<&Window, With<PrimaryWindow>>, ResMut<UiScale>),
    (picker, catalog, session): (
        Res<table_picker::Picker>,
        Res<crate::tables::TableCatalog>,
        Res<Session>,
    ),
) {
    let fit = if picker.open() {
        table_picker::scale(&window)
    } else {
        (window.height() / 670.)
            .min(window.width() / 500.)
            .clamp(0.5, 1.)
    };
    if scale.0 != fit {
        scale.0 = fit;
    }
    let calibrating = settings.calibration.is_some();
    let Some(d) = settings.draft.as_ref().filter(|_| !picker.open()) else {
        for (part, mut node) in &mut parts {
            if matches!(part, Part::Root) && node.display != Display::None {
                node.display = Display::None;
            }
        }
        return;
    };
    let cues = cue_sliders(d.cloth.max_speed_mps);
    let page = sliders(d.page, d.cue, &cues);
    let profile = d.cue_profiles.get(d.cue);
    let limit = d.cue_speeds_mps.limit(d.cue, d.cloth.max_speed_mps);
    let speeds = preview_speeds(d.cue, profile, limit);
    let strict = d.aim.stroke_power_mode == StrokePowerMode::Strict;
    for (part, mut node) in &mut parts {
        let show = match *part {
            Part::Root => !calibrating,
            Part::TableEntry => catalog.selectable(&session.setup().table.id).is_some(),
            Part::Calibration => d.page == CUE_PAGE,
            Part::MouseChoice => d.page == MOUSE_PAGE,
            Part::Feel => d.page == FEEL_PAGE,
            Part::Lighting => d.page == LIGHTING_PAGE,
            Part::Row(i) => i < page.len(),
            Part::Fill(i) => {
                if let Some(slider) = page.get(i) {
                    let width = percent(100. * slider.fraction(slider.value(d)));
                    if node.width != width {
                        node.width = width;
                    }
                }
                continue;
            }
        };
        let display = if show { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
    for (action, cursor, mut color) in &mut actions {
        if matches!(action, Action::Slide(_)) {
            continue;
        }
        let active = match *action {
            Action::Page(i) => d.page == i,
            Action::Cue(kind) => d.cue == kind,
            Action::SideSpin(mode) => d.aim.side_spin_mode == mode,
            Action::StrokePower(mode) => d.aim.stroke_power_mode == mode,
            Action::Lighting(quality) => d.lighting == quality,
            Action::Tip(tip) => profile.tip == tip,
            Action::Apply => true,
            _ => false,
        };
        color.set_if_neq(BackgroundColor(if cursor.cursor_over() {
            Color::srgb(0.23, 0.43, 0.39)
        } else if active {
            ACTIVE
        } else {
            BASE
        }));
    }
    for (caption, mut text, mut color) in &mut captions {
        let value = match *caption {
            Caption::Label(i) if i < page.len() => {
                color.set_if_neq(TextColor(if d.row == i { MINT } else { PAPER }));
                if matches!(page[i].field, Field::Bend) && profile.bend_mm.is_none() {
                    lang.text("压杆幅度 · 自动", "Cue bend · auto").to_owned()
                } else {
                    page[i].label[usize::from(!lang.chinese)].to_owned()
                }
            }
            Caption::Value(i) if i < page.len() && matches!(page[i].field, Field::Volume) => {
                format!("{:.0}%", 100. * d.aim.strike_volume)
            }
            Caption::Value(i) if i < page.len() && matches!(page[i].field, Field::Shaft) => {
                profile.ratio_label(lang.chinese)
            }
            Caption::Value(i) if i < page.len() && matches!(page[i].field, Field::Bend) => {
                format!("{:.1} mm", page[i].value(d))
            }
            Caption::Value(i) if i < page.len() => {
                let precision = if page[i].step < 0.001 {
                    4
                } else if page[i].step < 0.01 {
                    3
                } else {
                    2
                };
                format!("{:.*}", precision, page[i].value(d))
            }
            Caption::Reference if d.page == CUE_PAGE => format!(
                "{}  {:.0} ct/s  =  {:.3} m/s",
                if strict {
                    lang.text("满拉自然前推", "Full draw 1×")
                } else {
                    lang.text("自然前推", "Natural push")
                },
                d.aim.natural_cps,
                speeds[1]
            ),
            Caption::Summary if d.page == LIGHTING_PAGE => match d.lighting {
                LightingQuality::Performance => lang.text(
                    "原生分辨率 · 一次倒影，保留球底与台呢的反光。",
                    "Native resolution. One reflection with cloth bounce.",
                ),
                LightingQuality::Balanced => lang.text(
                    "原生分辨率 · 近景两次反射，远景自动简化。",
                    "Native resolution. Two reflections in close-ups.",
                ),
                LightingQuality::Cinematic => lang.text(
                    "原生分辨率 · 近景三次反射，增加间接光采样。",
                    "Native resolution. Three reflections and finer lighting.",
                ),
            }
            .to_owned(),
            Caption::Summary if d.page == FEEL_PAGE => profile.description(d.cue, lang.chinese),
            Caption::MouseChoice(row) if d.page == MOUSE_PAGE => {
                color.set_if_neq(TextColor(if d.row == row { MINT } else { PAPER }));
                continue;
            }
            Caption::Tip if d.page == FEEL_PAGE => {
                color.set_if_neq(TextColor(if d.row == page.len() { MINT } else { PAPER }));
                continue;
            }
            Caption::Preview(i) if d.page == FEEL_PAGE => format!("{:.3}", speeds[i]),
            Caption::PreviewNote if d.page == FEEL_PAGE => {
                let note = match (d.cue, strict) {
                    (CueKind::Break, false) => lang.text(
                        "开球杆按后拉至少 40 cm 计算，打一次后自动换斯诺克小头杆。",
                        "40 cm draw or more. One break, then the Snooker cue.",
                    ),
                    (CueKind::Break, true) => lang.text(
                        "按满拉杆预览。开球后自动换斯诺克小头杆。",
                        "Full draw. One break, then the Snooker cue.",
                    ),
                    (CueKind::Snooker, _) => lang.text(
                        "预览按 S 充分后拉计算。0 只关闭压杆，右键恢复自动。T 定速。",
                        "Full S stroke. 0 disables preload only. Right-click for auto. T is fixed.",
                    ),
                    (_, true) => lang.text(
                        "按满拉杆预览。后拉一半，速度上限减半。T 定速。",
                        "Full draw shown. Half draw halves the limit. T is fixed.",
                    ),
                    (_, false) => lang.text(
                        "按住 S 用相同手速试打。T 为定速试杆。",
                        "Use S to compare strokes at the same hand speed. T is fixed.",
                    ),
                };
                format!(
                    "{}  {:.0} ct/s    ·    {}  {limit:.2} m/s\n{note}",
                    lang.text("自然手速", "Natural push"),
                    d.aim.natural_cps,
                    if strict {
                        lang.text("严格发力 · 满拉上限", "Strict · Full draw limit")
                    } else {
                        lang.text("中杆上限", "Speed limit")
                    }
                )
            }
            Caption::Summary if d.page == CUE_PAGE => format!(
                "{} (m/s)   ·   {} {:.2} m/s",
                lang.text("中杆输入速度上限", "Centre-hit speed limits"),
                lang.text("台呢上限", "Cloth limit"),
                d.cloth.max_speed_mps
            ),
            Caption::Summary if d.page == 0 => format!(
                "{}  {:.3}   /   {}  {:.3}",
                lang.text("重碰库回弹", "Hard rail"),
                d.cloth.rail_restitution - d.cloth.rail_restitution_drop,
                lang.text("重碰球回弹", "Hard ball"),
                d.cloth.ball_restitution - d.cloth.ball_restitution_drop
            ),
            Caption::Summary if d.page == 1 && d.row == 3 => lang
                .text(
                    "调低倍率，碰库后能保留更多前旋或后旋。",
                    "Lower to keep more topspin or backspin after a rail hit.",
                )
                .to_owned(),
            Caption::Summary if d.page == 1 => lang
                .text(
                    "滚动阻力越大，走位越短。降弹按法向速度（m/s）计算。",
                    "More drag shortens roll. Loss uses normal speed.",
                )
                .to_owned(),
            Caption::Summary if d.page == MOUSE_PAGE && d.row == 4 && strict => lang
                .text(
                    "行程倍率改变后拉距离和力度上限，手速校准保持不变。",
                    "Cue travel changes the draw limit. Hand calibration stays fixed.",
                )
                .to_owned(),
            Caption::Summary if d.page == MOUSE_PAGE && d.row == 4 => lang
                .text(
                    "只改变球杆行程。按 K 校准自然前推的力度。",
                    "Travel only. Press K to calibrate shot power.",
                )
                .to_owned(),
            Caption::Summary if d.page == MOUSE_PAGE && d.row == 5 => lang
                .text(
                    "只调母球相对杆轴的初偏。设为 0 仍有回弯和碰球抛掷。",
                    "Scales deflection from the cue. Swerve and throw still apply.",
                )
                .to_owned(),
            Caption::Summary if d.page == MOUSE_PAGE && d.row == SIDE_SPIN_ROW => {
                match d.aim.side_spin_mode {
                    SideSpinMode::BridgePivot => lang.text(
                        "左右加塞时，球杆绕母球球心后方 25 cm 的手架转动。",
                        "The cue pivots 25 cm behind the cue ball centre.",
                    ),
                    SideSpinMode::Parallel => lang.text(
                        "左右加塞时，整支球杆平移，杆轴与瞄准线平行。",
                        "The cue shifts sideways, parallel to the aim line.",
                    ),
                }
                .to_owned()
            }
            Caption::Summary if d.page == MOUSE_PAGE && d.row == POWER_ROW => if strict {
                lang.text(
                    "后拉一半最多打出一半力度。拉满后慢推也能轻击。",
                    "Half draw caps power at 50%. Push slowly for a softer shot.",
                )
            } else {
                lang.text(
                    "按触球前的鼠标速度控制力度。按 K 校准自然前推。",
                    "Push speed controls power. Press K to calibrate.",
                )
            }
            .to_owned(),
            Caption::Summary => lang
                .text(
                    "Shift 或右键锁定俯仰精瞄。平滑设为 0 可关闭。",
                    "Shift or RMB locks pitch. Set smoothing to 0 to disable.",
                )
                .to_owned(),
            _ => continue,
        };
        if text.0 != value {
            text.0 = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{Controls, ControlsPlugin};
    use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
    use billiards_domain::Catalog;
    use billiards_game::GamePlugin;

    fn click(app: &mut App, action: Action, x: f32) {
        click_with(app, action, x, MouseButton::Left);
    }

    fn click_with(app: &mut App, action: Action, x: f32, button: MouseButton) {
        let target = app
            .world_mut()
            .spawn((
                action,
                RelativeCursorPosition {
                    cursor_over: true,
                    normalized: Some(Vec2::new(x, 0.0)),
                },
            ))
            .id();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(button);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .reset_all();
        app.world_mut().despawn(target);
    }

    #[test]
    fn slider_limits_remain_valid_for_saved_settings_and_old_frictionless_tables() {
        let mut draft = Draft {
            lighting: default(),
            table_style: None,
            calibrated: false,
            cue: CueKind::Snooker,
            cue_speeds_mps: default(),
            cue_profiles: default(),
            cloth: ron::from_str(include_str!("../../../assets/cloths/chinese-cloth.ron")).unwrap(),
            aim: default(),
            page: 0,
            row: 0,
            dragging: None,
        };
        draft.cloth.ball_friction = BallFriction::Frictionless;
        let grip = PAGES[0].last().unwrap();
        assert_eq!(grip.value(&draft), 0.);
        grip.change(&mut draft, 0.5);
        assert_eq!(draft.cloth.ball_friction, BallFriction::Alciatore);
        assert_eq!(grip.value(&draft), 0.5);
        let spin = &PAGES[1][2];
        spin.change(&mut draft, 0.);
        assert_eq!(draft.cloth.spin_decel_rad_s2, 0.1);
        let next = spin.value(&draft) + spin.step;
        spin.change(&mut draft, next);
        assert_eq!(draft.cloth.spin_decel_rad_s2, 0.2);
        draft.cloth.ball_impact_range_mps = None;
        let shared = draft.cloth.impact_range_mps;
        PAGES[1][5].change(&mut draft, 5.);
        assert_eq!(draft.cloth.ball_impact_range(), shared);
        PAGES[1][7].change(&mut draft, 9.);
        assert_eq!(draft.cloth.impact_range_mps[1], 5.);
        assert_eq!(draft.cloth.ball_impact_range()[1], 9.);
        let cues = cue_sliders(draft.cloth.max_speed_mps);
        for high in [true, false] {
            for slider in PAGES.into_iter().flatten().chain(&cues) {
                let endpoint = if high { slider.max } else { slider.min };
                slider.change(&mut draft, endpoint);
                assert!((slider.value(&draft) - endpoint).abs() < 1e-5);
                draft.cloth.validate().unwrap();
            }
        }
    }

    #[test]
    fn cue_sliders_edit_independent_limits_without_overwriting_them_on_a_slower_table() {
        let mut d = Draft {
            lighting: default(),
            table_style: None,
            calibrated: false,
            cue: CueKind::American,
            cue_speeds_mps: default(),
            cue_profiles: default(),
            cloth: ron::from_str(include_str!("../../../assets/cloths/chinese-cloth.ron")).unwrap(),
            aim: default(),
            page: CUE_PAGE,
            row: 0,
            dragging: None,
        };
        let limits = [5.0, 8.0, 10.0, 5.5];
        for (slider, speed) in cue_sliders(d.cloth.max_speed_mps).iter().zip(limits) {
            slider.change(&mut d, speed);
        }
        assert_eq!(d.cue, CueKind::American);
        for cap in [4.25, 12.] {
            d.cloth.max_speed_mps = cap;
            for (cue, speed) in CueKind::PLAYABLE.into_iter().zip(limits) {
                assert_eq!(d.cue_speeds_mps.limit(cue, cap), speed.min(cap));
            }
        }
    }

    mod tables;

    fn editor(path: &std::path::Path) -> App {
        let catalog = Catalog::load(crate::bundled_file("catalog.ron")).unwrap();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, GamePlugin::new(catalog)))
            .add_plugins(crate::replay::ReplayPlugin)
            .add_plugins(ControlsPlugin)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<AccumulatedMouseScroll>()
            .insert_resource(Settings::load(path));
        app.world_mut().spawn((
            Window {
                focused: true,
                ..default()
            },
            PrimaryWindow,
        ));
        app.finish();
        app.cleanup();
        app
    }

    fn key(app: &mut App, k: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(k);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
    }

    #[test]
    fn stroke_power_buttons_and_keys_edit_only_the_draft_until_saved() {
        use KeyCode::*;
        use StrokePowerMode::*;
        let path = std::env::temp_dir().join(format!("pool-power-{}.ron", std::process::id()));
        let mut app = editor(&path);
        let draft = |app: &App| {
            let settings = app.world().resource::<Settings>();
            settings.draft.as_ref().unwrap().aim.stroke_power_mode
        };
        key(&mut app, F2);
        click(&mut app, Action::Page(MOUSE_PAGE), 0.);
        assert_eq!(draft(&app), MouseSpeed);
        key(&mut app, ArrowUp); // Side spin
        key(&mut app, ArrowUp);
        key(&mut app, ArrowRight);
        assert_eq!(draft(&app), Strict);
        assert_eq!(
            app.world().resource::<Settings>().side_spin_mode(),
            SideSpinMode::Parallel
        );
        key(&mut app, ArrowLeft);
        assert_eq!(draft(&app), MouseSpeed);
        click(&mut app, Action::StrokePower(Strict), 0.);
        assert_eq!(draft(&app), Strict);
        key(&mut app, Escape);
        assert_eq!(
            app.world().resource::<Settings>().aim().stroke_power_mode,
            MouseSpeed
        );

        key(&mut app, F2);
        click(&mut app, Action::Page(MOUSE_PAGE), 0.);
        click(&mut app, Action::StrokePower(Strict), 0.);
        key(&mut app, F2);
        assert_eq!(Settings::load(&path).aim().stroke_power_mode, Strict);
        key(&mut app, F2);
        key(&mut app, Home);
        assert_eq!(draft(&app), MouseSpeed);
        key(&mut app, Enter);
        assert_eq!(Settings::load(&path).aim().stroke_power_mode, MouseSpeed);
        std::fs::remove_file(path.with_extension("player.ron")).unwrap();
    }

    #[test]
    fn preview_cancel_drag_save_and_reset() {
        let path = std::env::temp_dir().join(format!("pool-panel-{}.ron", std::process::id()));
        let mut app = editor(&path);
        let read = |app: &App| {
            app.world()
                .resource::<Session>()
                .setup()
                .cloth
                .rail_restitution
        };
        let original = read(&app);
        key(&mut app, KeyCode::F2);
        key(&mut app, KeyCode::KeyC);
        assert_eq!(app.world().resource::<Settings>().cue(), CueKind::American);
        key(&mut app, KeyCode::Escape);
        assert_eq!(app.world().resource::<Settings>().cue(), CueKind::Snooker);
        assert!(app.world().resource::<Controls>().engaged);
        key(&mut app, KeyCode::F2);
        click(&mut app, Action::Slide(0), -0.1);
        assert_eq!(read(&app), original);
        key(&mut app, KeyCode::ArrowRight);
        {
            let mut settings = app.world_mut().resource_mut::<Settings>();
            PAGES[1][2].change(settings.draft.as_mut().unwrap(), 0.1);
        }
        key(&mut app, KeyCode::Tab);
        for _ in 0..3 {
            key(&mut app, KeyCode::ArrowDown);
        }
        key(&mut app, KeyCode::ArrowLeft);
        key(&mut app, KeyCode::Tab);
        let mode = |app: &App| app.world().resource::<Settings>().side_spin_mode();
        assert_eq!(mode(&app), SideSpinMode::Parallel);
        key(&mut app, KeyCode::ArrowUp);
        key(&mut app, KeyCode::ArrowLeft);
        assert_eq!(mode(&app), SideSpinMode::BridgePivot);
        key(&mut app, KeyCode::ArrowRight);
        assert_eq!(mode(&app), SideSpinMode::Parallel);
        click(&mut app, Action::SideSpin(SideSpinMode::BridgePivot), 0.);
        assert_eq!(mode(&app), SideSpinMode::BridgePivot);
        key(&mut app, KeyCode::ArrowUp); // Shot power
        key(&mut app, KeyCode::ArrowUp);
        key(&mut app, KeyCode::ArrowRight); // Squirt remains independent
        key(&mut app, KeyCode::Tab);
        key(&mut app, KeyCode::ArrowLeft); // Selected snooker cue
        key(&mut app, KeyCode::ArrowUp);
        key(&mut app, KeyCode::ArrowLeft); // Volume
        key(&mut app, KeyCode::ArrowUp);
        key(&mut app, KeyCode::ArrowUp); // Pass the jump cue
        key(&mut app, KeyCode::ArrowLeft); // Break cue
        key(&mut app, KeyCode::Tab); // Cue feel
        let profile = |app: &App| app.world().resource::<Settings>().profile();
        assert_eq!(profile(&app), CueKind::Snooker.default_profile());
        assert_eq!(profile(&app).snooker_bend_mm(), 4.5);
        click(&mut app, Action::Slide(0), -0.17);
        assert_eq!(profile(&app).snooker_bend_mm(), 5.5);
        click(&mut app, Action::Slide(1), 0.);
        key(&mut app, KeyCode::ArrowRight);
        click(&mut app, Action::Tip(TipHardness::Soft), 0.);
        let custom = CueProfile {
            hardness: 5,
            tip: TipHardness::Soft,
            bend_mm: Some(3.1),
        };
        assert_eq!(profile(&app), custom);
        key(&mut app, KeyCode::KeyC);
        assert_eq!(profile(&app), CueKind::American.default_profile());
        key(&mut app, KeyCode::KeyC);
        assert_eq!(profile(&app), CueKind::Break.default_profile());
        key(&mut app, KeyCode::ArrowLeft);
        assert_eq!(profile(&app).tip, TipHardness::Medium);
        key(&mut app, KeyCode::ArrowUp);
        key(&mut app, KeyCode::ArrowLeft);
        assert_eq!(profile(&app).hardness, 8);
        click(&mut app, Action::ResetCue, 0.);
        assert_eq!(profile(&app), CueKind::Break.default_profile());
        click(&mut app, Action::Cue(CueKind::Snooker), 0.);
        assert_eq!(profile(&app), custom);
        key(&mut app, KeyCode::Tab); // Lighting
        let lighting = |app: &App| app.world().resource::<Settings>().lighting();
        assert_eq!(lighting(&app), LightingQuality::Balanced);
        key(&mut app, KeyCode::ArrowLeft);
        assert_eq!(lighting(&app), LightingQuality::Performance);
        click(&mut app, Action::Lighting(LightingQuality::Cinematic), 0.);
        assert_eq!(lighting(&app), LightingQuality::Cinematic);
        key(&mut app, KeyCode::Tab);
        assert_eq!(
            app.world()
                .resource::<Settings>()
                .draft
                .as_ref()
                .unwrap()
                .page,
            0
        );
        key(&mut app, KeyCode::F2);
        assert!((read(&app) - 0.625).abs() < 1e-6);
        let mut saved = Settings::load(&path);
        assert_eq!(saved.cue(), CueKind::Snooker);
        assert_eq!(saved.side_spin_mode(), SideSpinMode::BridgePivot);
        assert_eq!(saved.lighting(), LightingQuality::Cinematic);
        assert_eq!(saved.profile(), custom);
        assert!((saved.aim().strike_volume - 0.60).abs() < 1e-6);
        assert!((saved.speed_limit(12.) - 6.4).abs() < 1e-6);
        saved.break_shortcut(false);
        assert_eq!(saved.profile(), CueKind::Break.default_profile());
        assert!((saved.speed_limit(12.) - 11.9).abs() < 1e-6);
        saved.break_shortcut(false);
        assert_eq!(saved.profile(), custom);
        assert!((saved.aim().squirt_scale - 1.05).abs() < 1e-6);
        app.insert_resource(saved);
        app.world_mut().resource_mut::<Session>().reset();
        app.update();
        assert!((read(&app) - 0.625).abs() < 1e-6);
        let cloth = &app.world().resource::<Session>().setup().cloth;
        assert_eq!(cloth.spin_decel_rad_s2, 0.1);
        assert!((cloth.rail_roll_loss_scale - 0.95).abs() < 1e-6);
        key(&mut app, KeyCode::F2);
        click(&mut app, Action::Page(FEEL_PAGE), 0.);
        key(&mut app, KeyCode::ArrowRight);
        assert_eq!(profile(&app).bend_mm, Some(3.1));
        click_with(&mut app, Action::Slide(1), 0., MouseButton::Right);
        assert_eq!(profile(&app), CueProfile::new(6, TipHardness::Soft));
        assert_eq!(profile(&app).snooker_bend_mm(), 4.5);
        click(&mut app, Action::Slide(1), -0.5);
        assert_eq!(profile(&app).bend_mm, Some(0.));
        click(&mut app, Action::Slide(1), 0.5);
        assert_eq!(profile(&app).bend_mm, Some(6.));
        click(&mut app, Action::ResetCue, 0.);
        assert_eq!(profile(&app), CueKind::Snooker.default_profile());
        key(&mut app, KeyCode::KeyC);
        key(&mut app, KeyCode::ArrowRight);
        assert_eq!(profile(&app), CueProfile::new(7, TipHardness::Medium));
        key(&mut app, KeyCode::Home);
        assert_eq!(mode(&app), SideSpinMode::Parallel);
        assert_eq!(lighting(&app), LightingQuality::Balanced);
        key(&mut app, KeyCode::Escape);
        assert_eq!(lighting(&app), LightingQuality::Cinematic);
        assert_eq!(mode(&app), SideSpinMode::BridgePivot);
        assert!((app.world().resource::<Settings>().speed_limit(12.) - 6.4).abs() < 1e-6);
        assert_eq!(profile(&app), custom);
        key(&mut app, KeyCode::F2);
        key(&mut app, KeyCode::Home);
        key(&mut app, KeyCode::Enter);
        assert_eq!(read(&app), original);
        let cloth = &app.world().resource::<Session>().setup().cloth;
        assert_eq!(cloth.rail_roll_loss_scale, 1.0);
        let mut reset = Settings::load(&path);
        assert_eq!(reset.cue(), CueKind::Snooker);
        assert_eq!(reset.aim().squirt_scale, 1.);
        assert_eq!(reset.side_spin_mode(), SideSpinMode::Parallel);
        assert_eq!(reset.lighting(), LightingQuality::Balanced);
        reset.break_shortcut(false);
        assert_eq!(reset.speed_limit(12.), 12.);
        reset.cycle_cue();
        assert_eq!(reset.cue(), CueKind::Jump);
        std::fs::remove_file(path.with_extension("player.ron")).unwrap();
    }
}
