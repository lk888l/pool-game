mod tip;
pub mod warmup;
pub use tip::update_tip;

use crate::{ball_set, controls::Controls, panel, settings::Settings};
use bevy::{
    prelude::*,
    text::{FontCx, FontWeight},
    ui::RelativeCursorPosition,
};
use billiards_domain::{BallId, BallRole, CueTipOffset, FactKind};
use billiards_game::{Session, SessionPhase, ShotReport};
use billiards_sim::SimState;

#[derive(Resource)]
pub struct Language {
    pub chinese: bool,
}

impl Language {
    pub fn text(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.chinese { zh } else { en }
    }
}

#[derive(Component)]
pub enum Label {
    Mode,
    Phase,
    Readout,
    Hint,
}

#[derive(Component)]
pub struct PocketBall(pub BallId);

#[derive(Component)]
pub struct DropRing;

#[derive(Component)]
pub struct StatusPanel;

fn ink(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}

pub fn spawn(
    mut commands: Commands,
    mut fonts: ResMut<FontCx>,
    session: Res<Session>,
    mut images: ResMut<Assets<Image>>,
) {
    let candidates = [
        "Microsoft YaHei",
        "Microsoft YaHei UI",
        "Noto Sans CJK SC",
        "PingFang SC",
    ];
    let family_names: Vec<_> = fonts
        .context
        .collection
        .family_names()
        .map(str::to_owned)
        .collect();
    let family = candidates
        .into_iter()
        .find(|name| family_names.iter().any(|f| f == name));
    let lang = Language {
        chinese: family.is_some(),
    };
    let font = |size, weight| TextFont {
        font: family.map_or_else(FontSource::default, |name| {
            FontSource::Family(name.to_owned().into())
        }),
        font_size: FontSize::Px(size),
        weight,
        ..default()
    };
    let ivory = images.add(tip::ivory());
    // Sleek dark translucent simulator broadcast panels inspired by ShootersPool.
    let panel = Color::srgba(0.055, 0.066, 0.082, 0.78);
    let panel_border = BorderColor::all(Color::srgba(0.76, 0.65, 0.44, 0.28));
    let panel_node = Node {
        position_type: PositionType::Absolute,
        flex_direction: FlexDirection::Column,
        row_gap: px(2),
        padding: UiRect::axes(px(15), px(9)),
        border: UiRect::all(px(1)),
        border_radius: BorderRadius::all(px(5)),
        ..default()
    };
    commands
        .spawn((
            Node {
                top: px(12),
                left: px(22),
                flex_direction: FlexDirection::Row,
                column_gap: px(4),
                align_items: AlignItems::Center,
                max_width: percent(69),
                flex_wrap: FlexWrap::Wrap,
                ..panel_node.clone()
            },
            BackgroundColor(panel),
            panel_border,
        ))
        .with_children(|p| {
            p.spawn(Node {
                flex_direction: FlexDirection::Column,
                margin: UiRect::right(px(4)),
                ..default()
            })
            .with_children(|p| {
                p.spawn((
                    Text::new(lang.text("中式台球", "CHINESE POOL")),
                    font(12.0, FontWeight::MEDIUM),
                    TextColor(ink(122, 198, 158)),
                ));
                p.spawn((
                    Label::Mode,
                    Text::default(),
                    font(20.0, FontWeight::SEMIBOLD),
                    TextColor(ink(238, 236, 228)),
                ));
            });
            let mut objects: Vec<_> = session
                .setup()
                .practice
                .balls
                .iter()
                .filter(|ball| ball.role == BallRole::Object)
                .enumerate()
                .map(|(ordinal, ball)| (ball_set::number(ball.role, &ball.id, ordinal), &ball.id))
                .collect();
            objects.sort_by_key(|&(number, _)| number);
            let circle = |size| Node {
                width: px(size),
                height: px(size),
                border_radius: BorderRadius::MAX,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            };
            for (number, id) in objects {
                let ivory = ink(250, 248, 234);
                let color = ball_set::color(number);
                p.spawn((
                    PocketBall(id.clone()),
                    RelativeCursorPosition::default(),
                    Node {
                        display: Display::None,
                        border: UiRect::all(px(2)),
                        ..circle(36.)
                    },
                    BorderColor::all(Color::NONE),
                ))
                .with_children(|p| {
                    // The same TV colours, stripe and number as the corresponding 3D ball.
                    p.spawn((
                        Node {
                            overflow: Overflow::clip(),
                            ..circle(30.)
                        },
                        BackgroundColor(if number > 8 { ivory } else { color }),
                        children![(
                            Node {
                                width: percent(100),
                                height: px(20),
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                ..default()
                            },
                            BackgroundColor(color),
                            children![(
                                circle(18.),
                                BackgroundColor(ivory),
                                children![(
                                    Text::new(number.to_string()),
                                    font(12., FontWeight::BOLD),
                                    TextColor(ink(24, 25, 28)),
                                )]
                            )]
                        )],
                    ));
                });
            }
        });
    commands
        .spawn((
            StatusPanel,
            Node {
                top: px(12),
                right: px(22),
                align_items: AlignItems::End,
                ..panel_node.clone()
            },
            BackgroundColor(panel),
            panel_border,
        ))
        .with_children(|p| {
            p.spawn((
                Label::Phase,
                Text::default(),
                font(16.0, FontWeight::SEMIBOLD),
                TextColor(ink(222, 184, 114)),
            ));
            p.spawn((
                Label::Readout,
                Text::default(),
                font(12.5, FontWeight::NORMAL),
                TextColor(ink(178, 184, 190)),
            ));
            tip::spawn(p, ivory.clone());
        });
    commands
        .spawn((
            Node {
                bottom: px(18),
                left: px(22),
                max_width: percent(91),
                ..panel_node
            },
            BackgroundColor(panel),
            panel_border,
        ))
        .with_children(|p| {
            p.spawn((
                Label::Hint,
                Text::default(),
                font(13.5, FontWeight::NORMAL),
                TextColor(ink(204, 208, 212)),
            ));
        });
    commands.spawn((
        DropRing,
        Node {
            display: Display::None,
            position_type: PositionType::Absolute,
            border: UiRect::all(px(2)),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BorderColor::default(),
    ));
    panel::spawn(&mut commands, &lang, font);
    warmup::spawn(&mut commands, &lang, font, ivory);
    commands.insert_resource(lang);
}

/// Project the selected ball's footprint at the actual overview scale, including HiDPI.
pub fn drop_ring(
    session: Res<Session>,
    controls: Res<Controls>,
    scale: Res<UiScale>,
    camera: Single<(&Camera, &GlobalTransform), With<Camera3d>>,
    ring: Single<(&mut Node, &mut BorderColor), With<DropRing>>,
) {
    let (mut node, mut border) = ring.into_inner();
    let table = &session.setup().table;
    let marker = controls
        .placement
        .as_ref()
        .filter(|_| controls.overview)
        .and_then(|p| {
            let at = p.preview.or(p.blocked)?;
            let r = table.ball_radius_m;
            if at.x.abs() > table.length_m * 0.5 + r || at.z.abs() > table.width_m * 0.5 + r {
                return None;
            }
            let (camera, transform) = *camera;
            let project = |pos| {
                camera
                    .world_to_viewport(transform, pos)
                    .ok()
                    .map(|v| v / scale.0)
            };
            let ball = Vec3::new(at.x, table.height_m + r, at.z);
            let center = project(ball)?;
            let radius = center.distance(project(ball + Vec3::X * r)?) + 5.;
            Some((center, radius, p.preview.is_some()))
        });
    if let Some((center, radius, valid)) = marker {
        node.display = Display::Flex;
        node.left = px(center.x - radius);
        node.top = px(center.y - radius);
        node.width = px(radius * 2.);
        node.height = px(radius * 2.);
        *border = BorderColor::all(if valid {
            ink(255, 231, 147)
        } else {
            ink(255, 84, 64)
        });
    } else if node.display != Display::None {
        node.display = Display::None;
    }
}

fn phase_label(lang: &Language, controls: &Controls, phase: SessionPhase) -> &'static str {
    if !controls.engaged {
        return lang.text("操作已暂停", "Input paused");
    }
    match phase {
        SessionPhase::AwaitReset => lang.text("已落袋", "Pocketed"),
        SessionPhase::InMotion => lang.text("球在运动", "Balls in motion"),
        SessionPhase::Ready if controls.placement.is_some() && !controls.overview => {
            lang.text("移动母球", "Moving cue ball")
        }
        SessionPhase::Ready if controls.placement.is_some() => {
            lang.text("自由摆球", "Placing ball")
        }
        SessionPhase::Ready if controls.overview => lang.text("全台浏览", "Table overview"),
        SessionPhase::Ready if controls.adjusting_tip() => {
            lang.text("调整打点", "Cue tip position")
        }
        SessionPhase::Ready if controls.zooming => lang.text("调整倍率", "Zoom"),
        SessionPhase::Ready if controls.withdrawal().is_some() => lang.text("运杆", "Stroke"),
        SessionPhase::Ready if controls.fine => lang.text("精细瞄准", "Fine aim"),
        SessionPhase::Ready => lang.text("瞄准", "Aiming"),
    }
}

fn measured_path(lang: &Language, report: &ShotReport) -> String {
    let path = format!(
        "{} {:.2} m",
        lang.text("母球路程约", "Cue path ~"),
        report.cue_path_m
    );
    if let Some([incoming, outgoing]) = report.first_cue_rail_mps {
        format!(
            "{path}   ·   {} {incoming:.2} → {outgoing:.2} m/s",
            lang.text("首次碰库球速", "First rail speed")
        )
    } else {
        path
    }
}

fn readout(lang: &Language, controls: &Controls, session: &Session) -> String {
    if let Some(distance) = controls.withdrawal() {
        return format!(
            "{}  {:.0} cm",
            lang.text("拉杆", "Backswing"),
            distance * 100.0
        );
    }
    let tip = controls.tip();
    if controls.adjusting_tip() || tip != CueTipOffset::CENTER {
        let radius_mm = session.setup().table.ball_radius_m * 1000.;
        let side = tip.side * radius_mm;
        let height = tip.height * radius_mm;
        let mut axes = Vec::new();
        if height.abs() >= 0.05 {
            let name = if height > 0. {
                lang.text("高杆", "Follow")
            } else {
                lang.text("低杆", "Draw")
            };
            axes.push(format!("{name} {:.1} mm", height.abs()));
        }
        if side.abs() >= 0.05 {
            let name = if side > 0. {
                lang.text("右塞", "Right")
            } else {
                lang.text("左塞", "Left")
            };
            axes.push(format!("{name} {:.1} mm", side.abs()));
        }
        return if axes.is_empty() {
            lang.text("中心击球", "Centre-ball strike").to_owned()
        } else {
            axes.join("   ·   ")
        };
    }
    if let Some(report) = session
        .last_report()
        .filter(|_| session.phase() != SessionPhase::InMotion)
    {
        let balls = report
            .facts
            .iter()
            .filter(|f| matches!(f.kind, FactKind::BallContact { .. }))
            .count();
        let rails = report
            .facts
            .iter()
            .filter(|f| matches!(f.kind, FactKind::RailContact { .. }))
            .count();
        return format!(
            "{:.2} m/s   ·   {} {}   ·   {} {}\n{}",
            report.command.speed_mps,
            lang.text("碰球", "Ball"),
            balls,
            lang.text("碰库", "Rail"),
            rails,
            measured_path(lang, report)
        );
    }
    if let Some(shot) = controls.last_shot {
        return format!("{}  {:.2} m/s", lang.text("出球", "Launch"), shot.speed_mps);
    }
    lang.text("中心击球", "Centre-ball strike").to_owned()
}

fn hint(lang: &Language, controls: &Controls, phase: SessionPhase) -> &'static str {
    if !controls.engaged {
        return lang.text("点击球桌继续", "Click the table to resume");
    }
    if controls.help {
        return lang.text(
            concat!(
                "横移瞄准  ·  纵移调整视角  ·  滚轮调视距  ·  Shift 或右键精瞄\n",
                "按住左键前推放大、后拉缩小  ·  M 移母球，左键或 M 放下\n",
                "O 全台浏览  ·  左键拖动桌上球或已落袋的球  ·  右键取消摆球\n",
                "按住 E 移动鼠标调打点  ·  Shift 微调  ·  右键回中  ·  松开 E 确认\n",
                "按住 S，向后拉杆，再向前推杆击球。提前松开可取消\n",
                "仅剩原地侧旋时，按空格跳过余转。下一杆打点自动回中\n",
                "T 试杆 2 m/s  ·  Shift + T 试杆 4.5 m/s  ·  C 换杆  ·  F2 打感设置\n",
                "F3 打乱全部号码球，母球不动  ·  R 重新开球  ·  F11 全屏  ·  Esc 释放鼠标"
            ),
            concat!(
                "Move to aim and tilt. Scroll to adjust distance.\n",
                "Drag LMB up / down to zoom. M moves the cue ball. Click or press M to place.\n",
                "O  Overview. Drag balls from the table or pocket tray. RMB cancels placement.\n",
                "Hold E and move to set spin. Shift for precision, RMB to center. Release E to confirm.\n",
                "Hold S, pull back, then push forward to strike. Release S early to cancel.\n",
                "Space skips spin in place. Each new shot starts at center.\n",
                "Shift / RMB  Fine aim     C  Cue     F2  Settings     T / Shift+T  Test shot 2 / 4.5 m/s\n",
                "F3  Shuffle all object balls     R  Re-rack     F11  Fullscreen     Esc  Release mouse"
            ),
        );
    }
    if phase == SessionPhase::AwaitReset {
        return lang.text("R  重新开球", "R  Re-rack");
    }
    if controls.adjusting_tip() {
        return lang.text(
            "移动鼠标调整高低杆和左右塞     Shift  微调     右键  回中     松开 E  确认     Esc  取消",
            "Move to set tip position     Shift  Fine     RMB  Center     Release E  Confirm     Esc  Cancel",
        );
    }
    if controls.placement.is_some() {
        return if controls.overview {
            lang.text(
                "松开左键或再次点击放下     右键 / Esc  取消",
                "Release or click again to place     RMB / Esc  Cancel",
            )
        } else {
            lang.text("移动鼠标摆放母球     Shift  微调     左键 / M  放下     右键 / Esc  取消", "Move mouse to position cue ball     Shift  Fine     LMB / M  Place     RMB / Esc  Cancel")
        };
    }
    if controls.overview {
        return lang.text(
            "左键拖动桌上球或左上方的落袋球     O  返回杆后     T  试杆     F3  打乱号码球     R  重新开球",
            "Drag a table or pocketed ball     O  Cue view     T  Test shot     F3  Shuffle     R  Re-rack",
        );
    }
    lang.text(
        "按住 E  调打点     S  后拉前推     Shift  精瞄     左键拖动  缩放     M  移母球     O  全台摆球     F3  打乱号码球     C  换杆     F2  设置     R  重新开球     H  帮助",
        "Hold E  Spin     S  Stroke     Shift  Fine aim     Drag LMB  Zoom     M  Move cue ball     O  Overview     F3  Shuffle     C  Cue     F2  Settings     R  Re-rack     H  Help",
    )
}

pub fn refresh(
    (session, sim): (Res<Session>, Res<SimState>),
    controls: Res<Controls>,
    lang: Res<Language>,
    settings: Res<Settings>,
    mut status: Single<&mut Visibility, With<StatusPanel>>,
    mut labels: Query<(&Label, &mut Text)>,
    mut slots: Query<(
        &PocketBall,
        &RelativeCursorPosition,
        &mut Node,
        &mut BorderColor,
    )>,
) {
    status.set_if_neq(if settings.draft.is_some() {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    });
    let mut pocketed = 0;
    for (ball, cursor, mut node, mut border) in &mut slots {
        let visible = controls.overview
            && !session.reset_pending()
            && sim.balls.get(&ball.0).is_some_and(|b| b.pocketed);
        let display = if visible {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        if visible {
            pocketed += 1;
            let tint = if controls.placement.as_ref().is_some_and(|p| p.id == ball.0) {
                ink(245, 198, 108)
            } else if cursor.cursor_over() && session.phase() == SessionPhase::Ready {
                ink(122, 218, 168)
            } else {
                Color::NONE
            };
            border.set_if_neq(BorderColor::all(tint));
        }
    }
    for (label, mut text) in &mut labels {
        let value = match label {
            Label::Mode if controls.overview => {
                format!("{}  {pocketed}", lang.text("已落袋", "Pocketed"))
            }
            Label::Mode => lang.text("自由模式", "Free play").to_owned(),
            Label::Phase if controls.engaged && sim.only_spinning() => {
                lang.text("原地旋转", "Spinning in place").to_owned()
            }
            Label::Phase => phase_label(&lang, &controls, session.phase()).to_owned(),
            Label::Readout if settings.save_failed => lang
                .text(
                    "仅本次生效，设置文件不可写或格式错误",
                    "Session only. Check settings file",
                )
                .to_owned(),
            Label::Readout if controls.zooming => format!("{:.2} ×", controls.zoom),
            Label::Readout if let Some(p) = &controls.placement => {
                let cue = session.setup().practice.cue_ball();
                let name = if p.id == cue.id {
                    lang.text("母球", "Cue ball")
                } else {
                    &p.id
                };
                let state = if p.preview.is_some() {
                    lang.text("可以放下", "Ready to place")
                } else {
                    lang.text("请移到空位", "Find a free spot")
                };
                format!("{name}   ·   {state}")
            }
            Label::Readout if controls.overview => {
                let table = &session.setup().table;
                format!(
                    "{:.0} × {:.0} mm   ·   Ø{:.2} mm",
                    table.length_m * 1000.,
                    table.width_m * 1000.,
                    table.ball_radius_m * 2000.
                )
            }
            Label::Readout => format!(
                "{}  {:.1} mm   ·   {}",
                settings.cue().name(lang.chinese),
                settings.cue().tip_mm(),
                readout(&lang, &controls, &session)
            ),
            Label::Hint if settings.draft.is_some() => {
                let hint = lang.text(
                    "保存后按 R 复位，T 试杆，Shift + T 大力试杆",
                    "Save, reset with R, test with T or Shift + T",
                );
                if let Some(report) = session.last_report() {
                    format!(
                        "{} {:.2} m/s   ·   {}\n{hint}",
                        lang.text("上一杆", "Last shot"),
                        report.command.speed_mps,
                        measured_path(&lang, report)
                    )
                } else {
                    hint.to_owned()
                }
            }
            Label::Hint if controls.engaged && !controls.help && sim.only_spinning() => lang
                .text(
                    "空格  跳过余转     O  俯视     R  复位",
                    "Space  Skip remaining spin     O  Overview     R  Reset",
                )
                .to_owned(),
            Label::Hint
                if session.phase() == SessionPhase::InMotion
                    && controls.engaged
                    && !controls.help =>
            {
                lang.text(
                    "O  俯视     R  复位     停球后按 F2 调整打感",
                    "O  Overview     R  Reset     F2  Adjust when settled",
                )
                .to_owned()
            }
            Label::Hint => hint(&lang, &controls, session.phase()).to_owned(),
        };
        if text.0 != value {
            text.0 = value;
        }
    }
}
