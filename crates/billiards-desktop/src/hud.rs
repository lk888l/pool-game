mod chalk;
mod racks;
mod tip;
pub mod warmup;
pub use chalk::update_chalk;
pub use racks::{RackButton, update_racks};
pub use tip::{update_elevation, update_tip};

use crate::{
    ball_set,
    controls::Controls,
    panel,
    replay::{Clip, Player, Replay},
    settings::{CueKind, Settings, StrokePowerMode},
};
use bevy::{
    prelude::*,
    text::{FontCx, FontWeight},
    ui::RelativeCursorPosition,
};
use billiards_domain::{BallId, BallRole, CueTipOffset, FactKind};
use billiards_game::{Session, SessionPhase, ShotReport};
use billiards_sim::{SimState, prediction::Scope};

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(warmup::WarmupPlugin)
            .add_systems(Startup, spawn)
            .add_systems(
                Update,
                (
                    refresh,
                    update_racks,
                    timeline,
                    update_chalk,
                    update_tip,
                    update_elevation,
                    panel::refresh.after(crate::toggle_fullscreen),
                    panel::table_picker::display.after(panel::refresh),
                    panel::table_picker::highlight.after(panel::table_picker::display),
                    drop_ring
                        .after(panel::refresh)
                        .after(crate::scene::update_view),
                ),
            );
    }
}

#[derive(Resource)]
pub struct Language {
    pub chinese: bool,
    font: FontSource,
}

impl Language {
    pub fn font(&self, size: f32, weight: FontWeight) -> TextFont {
        TextFont {
            font: self.font.clone(),
            font_size: FontSize::Px(size),
            weight,
            ..default()
        }
    }

    pub fn text(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.chinese { zh } else { en }
    }
}

#[derive(Component)]
pub enum Label {
    Heading,
    Mode,
    Phase,
    Readout,
    Hint,
}

#[derive(Component)]
pub enum Timeline {
    Bar,
    Elapsed,
    Pot(usize),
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
    // Bevy prunes idle system font sources after two frames. Reuse the data
    // still held by HUD layouts so a changing readout keeps its font ID and
    // glyph atlas instead of allocating another 512 x 512 image on each reload.
    fonts.context.source_cache.make_shared();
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
        font: family.map_or_else(FontSource::default, |name| {
            FontSource::Family(name.to_owned().into())
        }),
    };
    let font = |size, weight| lang.font(size, weight);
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
                    Label::Heading,
                    Text::default(),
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
                flex_direction: FlexDirection::Row,
                column_gap: px(14),
                align_items: AlignItems::Center,
                ..panel_node.clone()
            },
            BackgroundColor(panel),
            panel_border,
        ))
        .with_children(|p| {
            p.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(3),
                ..default()
            })
            .with_children(|p| {
                p.spawn(Node {
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: px(15),
                    ..default()
                })
                .with_children(|p| {
                    chalk::caption(p, font);
                    p.spawn((
                        Label::Phase,
                        Text::default(),
                        font(16.0, FontWeight::SEMIBOLD),
                        TextColor(ink(222, 184, 114)),
                    ));
                });
                p.spawn((
                    Label::Readout,
                    Text::default(),
                    font(12.5, FontWeight::NORMAL),
                    TextColor(ink(178, 184, 190)),
                ));
            });
            chalk::icon(p, &mut images);
            tip::spawn(p, ivory.clone());
        });
    commands
        .spawn((
            Node {
                bottom: px(10),
                left: px(22),
                max_width: percent(91),
                padding: UiRect::axes(px(15), px(6)),
                ..panel_node
            },
            BackgroundColor(panel),
            panel_border,
        ))
        .with_children(|p| {
            p.spawn((
                Timeline::Bar,
                Node {
                    display: Display::None,
                    width: percent(100),
                    height: px(4),
                    margin: UiRect::vertical(px(6)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(ink(74, 86, 90)),
            ))
            .with_children(|bar| {
                bar.spawn((
                    Timeline::Elapsed,
                    Node {
                        height: percent(100),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BackgroundColor(ink(122, 198, 158)),
                ));
                for i in 0..session.setup().practice.balls.len() {
                    bar.spawn((
                        Timeline::Pot(i),
                        Node {
                            position_type: PositionType::Absolute,
                            display: Display::None,
                            width: px(3),
                            height: px(10),
                            top: px(-3),
                            border_radius: BorderRadius::MAX,
                            ..default()
                        },
                        BackgroundColor(ink(244, 195, 105)),
                    ));
                }
            });
            p.spawn(Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                column_gap: px(18),
                row_gap: px(4),
                ..default()
            })
            .with_children(|p| {
                racks::spawn(p, &lang, font);
                p.spawn((
                    Label::Hint,
                    Text::default(),
                    font(13.5, FontWeight::NORMAL),
                    TextColor(ink(204, 208, 212)),
                ));
            });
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
        let left = px(center.x - radius);
        let top = px(center.y - radius);
        let size = px(radius * 2.);
        if node.display != Display::Flex
            || node.left != left
            || node.top != top
            || node.width != size
        {
            node.display = Display::Flex;
            node.left = left;
            node.top = top;
            node.width = size;
            node.height = size;
        }
        border.set_if_neq(BorderColor::all(if valid {
            ink(255, 231, 147)
        } else {
            ink(255, 84, 64)
        }));
    } else if node.display != Display::None {
        node.display = Display::None;
    }
}

fn phase_label(lang: &Language, controls: &Controls, phase: SessionPhase) -> &'static str {
    if !controls.engaged {
        return lang.text("操作已暂停", "Input paused");
    }
    if controls.observation().is_some() {
        return lang.text("定点观察", "Orbit view");
    }
    match phase {
        SessionPhase::AwaitReset => lang.text("等待重置", "Reset needed"),
        SessionPhase::InMotion => lang.text("球在运动", "Balls in motion"),
        SessionPhase::Ready if controls.holding_cue() => lang.text("停杆", "Holding cue"),
        SessionPhase::Ready if controls.placement.as_ref().is_some_and(|p| p.moving_cue()) => {
            lang.text("移动母球", "Moving cue ball")
        }
        SessionPhase::Ready if controls.placement.is_some() => {
            lang.text("自由摆球", "Placing ball")
        }
        SessionPhase::Ready if controls.overview => lang.text("全台浏览", "Table overview"),
        SessionPhase::Ready if controls.adjusting_angle() => {
            lang.text("调整杆尾高度", "Cue elevation")
        }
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

fn readout(lang: &Language, controls: &Controls, session: &Session, settings: &Settings) -> String {
    if controls.adjusting_angle() {
        return format!(
            "{}  {:.1}°   ·   {:.1}° – {:.0}°",
            lang.text("抬杆角度", "Elevation"),
            controls.cue_angle().to_degrees(),
            billiards_domain::DEFAULT_ELEVATION_RAD.to_degrees(),
            billiards_domain::MAX_ELEVATION_RAD.to_degrees()
        );
    }
    if let Some(distance) = controls.withdrawal() {
        return format!(
            "{}  {:.0} / {:.0} cm",
            lang.text("拉杆", "Backswing"),
            distance * 100.0,
            settings.cue().backswing_m() * 100.0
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
        let mut result = format!(
            "{} {:.3} m/s   ·   {} {}   ·   {} {}\n{}",
            lang.text("上一杆", "Last shot"),
            report.launch_speed_mps,
            lang.text("碰球", "Ball"),
            balls,
            lang.text("碰库", "Rail"),
            rails,
            measured_path(lang, report)
        );
        let cue = &session.setup().practice.cue_ball().id;
        let off: Vec<_> = report
            .facts
            .iter()
            .filter_map(|event| match &event.kind {
                FactKind::OutOfBounds { ball } => Some(if ball == cue {
                    lang.text("母球", "Cue")
                } else {
                    ball.as_str()
                }),
                _ => None,
            })
            .collect();
        if report.cue_peak_m > 0. || !off.is_empty() {
            result.push('\n');
            if report.cue_peak_m > 0. {
                result.push_str(&format!(
                    "{} {:.2} mm",
                    lang.text("母球最高离台", "Cue clearance"),
                    report.cue_peak_m * 1000.
                ));
                if !off.is_empty() {
                    result.push_str("   ·   ");
                }
            }
            if !off.is_empty() {
                result.push_str(&format!(
                    "{} {}",
                    lang.text("出界", "Off table"),
                    off.join(", ")
                ));
            }
        }
        return result;
    }
    if let Some(shot) = controls.last_shot {
        let setup = session.setup();
        if let Some(v) =
            billiards_sim::launch_velocity(shot, setup.table.ball_radius_m, &setup.cloth)
        {
            return format!(
                "{}  {:.3} m/s",
                lang.text("出球", "Launch"),
                v.linear.length()
            );
        }
    }
    lang.text("中心击球", "Centre-ball strike").to_owned()
}

fn hint(
    lang: &Language,
    controls: &Controls,
    phase: SessionPhase,
    power: StrokePowerMode,
) -> &'static str {
    if !controls.engaged {
        return lang.text("点击球桌继续", "Click the table to resume");
    }
    if controls.help {
        return lang.text(
            concat!(
                "横移瞄准  ·  纵移调整视角  ·  滚轮调视距  ·  Shift 或右键精瞄\n",
                "L 切换辅助线  ·  简易只画母球和目标球碰撞后的首段  ·  全球画全部走位  ·  均按球杆限速的 50% 预测\n",
                "左键前推缩小、后拉放大  ·  按住 W 缩到 0.45 倍，松开恢复  ·  按住 M 移母球，松开放下，右键取消\n",
                "O 俯视  ·  拖动桌上球或球盘里的球  ·  点选摆法或按 8 / 9 / 6 / 4 重摆\n",
                "俯视时按 P 切换普通摆球和练球球形  ·  练球页按 1 横向蛇彩、2 纵向蛇彩\n",
                "V 定点观察  ·  按住 V 移动鼠标平移焦点，松开后绕焦点旋转  ·  按 S 退出观察\n",
                "按住 E 移动鼠标调打点  ·  Shift 微调  ·  右键回中  ·  松开 E 确认\n",
                "G 给当前球杆补粉  ·  右上白圈标出皮头接触区，蓝色为巧粉，褐色为磨损\n",
                "按住 S 后拉前推，触球前松开取消，触球后可送杆  ·  走球时按 W 固定 0.45 倍，鼠标转动，按住 V 平移焦点\n",
                "避障优先保留打点，抬到 7° 仍受阻时上移打点  ·  仅剩原地侧旋时，按空格跳过余转\n",
                "按住 B 向上抬杆、向下降杆  ·  Shift 微调  ·  右键复位  ·  松开 B 确认  ·  Esc 取消\n",
                "轻点 B 选开球杆，打一次后自动换斯诺克小头杆  ·  C 换杆  ·  F2 设置  ·  F2 后按 K 三杆校准\n",
                "T 试杆 2 m/s  ·  Shift + T 大力试杆 4.5 m/s，开球杆 11 m/s  ·  均为输入速度\n",
                "全台停稳后按 F1 重打上一杆，恢复球位、瞄准、打点和球杆  ·  R 回放上一杆\n",
                "F3 打乱全部号码球，母球不动  ·  F11 全屏  ·  Esc 释放鼠标"
            ),
            concat!(
                "Move to aim and tilt. Scroll to adjust distance. Drag LMB up to zoom out, down to zoom in.\n",
                "L  Guides at 50% of cue speed limit. First paths after contact, all paths, then off.\n",
                "Hold W for 0.45×. Release to restore zoom. Hold M to move the cue ball, release to place. RMB cancels.\n",
                "O  Overview. Drag balls from table or tray. Click a rack or press 8 / 9 / 6 / 4.\n",
                "In overview, P switches between opening racks and practice. 1  Horizontal snake, 2  Vertical snake.\n",
                "V  Observe. Hold V and move the mouse to pan. Release V to orbit. Tap S to leave.\n",
                "Hold E and move to set spin. Shift for precision, RMB to center. Release E to confirm.\n",
                "G  Chalk the current cue. The white ring marks contact. Blue is chalk, brown is exposed leather.\n",
                "Hold S to stroke. Release early to cancel. After impact, tap W to lock 0.45×. Move to orbit, hold V to pan.\n",
                "Auto clearance raises the cue to 7° before raising the tip. Space skips spin in place.\n",
                "Hold B and move up or down to elevate. Shift for precision, RMB resets. Release to confirm.\n",
                "Tap B to break once, then switch to Snooker automatically. C  Cycle cue    F2  Settings    F2 then K  Calibrate\n",
                "T  Test 2 m/s     Shift+T  Hard 4.5 m/s or 11 m/s with break cue. Input speeds.\n",
                "F1  Retry after all balls stop. Restores positions, aim, spin and cue.     R  Replay last shot\n",
                "F3  Shuffle all object balls     F11  Fullscreen     Esc  Release mouse"
            ),
        );
    }
    if phase == SessionPhase::AwaitReset {
        return lang.text("R  回放上一杆", "R  Replay");
    }
    if controls.adjusting_angle() {
        return lang.text(
            "向上抬杆  ·  向下降杆     Shift  微调     右键  复位     松开 B  确认     Esc  取消",
            "Move up or down to elevate     Shift  Fine     RMB  Reset     Release B  Confirm     Esc  Cancel",
        );
    }
    if controls.adjusting_tip() {
        return lang.text(
            "移动鼠标调整高低杆和左右塞     Shift  微调     右键  回中     松开 E  确认     Esc  取消",
            "Move to set tip position     Shift  Fine     RMB  Center     Release E  Confirm     Esc  Cancel",
        );
    }
    if let Some(p) = &controls.placement {
        return if !p.moving_cue() {
            lang.text(
                "松开左键或再次点击放下     右键 / Esc  取消",
                "Release or click again to place     RMB / Esc  Cancel",
            )
        } else if controls.overview {
            lang.text(
                "移动鼠标摆放母球     松开 M 放下     右键 / Esc  取消",
                "Move mouse to position cue ball     Release M to place     RMB / Esc  Cancel",
            )
        } else {
            lang.text("移动鼠标摆放母球     Shift  微调     松开 M 放下     右键 / Esc  取消", "Move mouse to position cue ball     Shift  Fine     Release M to place     RMB / Esc  Cancel")
        };
    }
    if controls.overview {
        return lang.text(
            "左键拖动摆球     L  辅助线     F1  重打上一杆     F3  打乱     O  返回杆后",
            "Drag to place     L  Guides     F1  Retry last shot     F3  Shuffle     O  Cue view",
        );
    }
    if controls.withdrawal().is_some() {
        if power == StrokePowerMode::Strict {
            return lang.text(
                "后拉距离决定力度上限，慢推可轻击     按住 W 拉远     提前松开 S 取消     触球后可继续送杆",
                "Draw sets the power limit. Push slowly for a soft shot. Hold W to zoom out. Release S early to cancel.",
            );
        }
        return lang.text(
            "前推越快力度越大     按住 W 缩到 0.45 倍，松开恢复     提前松开 S 取消     触球后可继续前推送杆",
            "Push faster for power. Hold W for 0.45×. Release S early to cancel. Keep pushing to follow through.",
        );
    }
    lang.text(
        "按住 S  后拉前推    按住 W  拉远    按住 B  抬杆    轻点 B  开球杆    E  打点    L  辅助线    按住 M  移母球    V  观察    O  摆球    C  换杆    F1  重打    F2  设置    R  回放    H  帮助",
        "Hold S  Stroke    Hold W  Zoom out    Hold B  Elevate    Tap B  Break    E  Spin    L  Guides    M  Move cue ball    V  Observe    O  Racks    C  Cue    F1  Retry    F2  Settings    R  Replay    H  Help",
    )
}

fn replay_text(
    lang: &Language,
    label: &Label,
    controls: &Controls,
    clip: &Clip,
    player: &Player,
) -> String {
    let end = clip.duration();
    match label {
        Label::Heading => lang.text("中式台球", "CHINESE POOL").to_owned(),
        Label::Mode => {
            let mut title = lang.text("上一杆回放", "Shot replay").to_owned();
            if !clip.pots.is_empty() {
                let count = clip.pots.iter().filter(|pot| pot.time <= player.time).count();
                title.push_str(&format!("   ·   {} {count}/{}", lang.text("落袋", "Pots"), clip.pots.len()));
            }
            title
        }
        Label::Phase => {
            let state = if player.time >= end {
                lang.text("回放结束", "Replay complete")
            } else if player.paused {
                lang.text("已暂停", "Paused")
            } else {
                lang.text("回放中", "Playing")
            };
            format!("{state}    {}×", player.speed)
        }
        Label::Readout if player.observer.zooming => format!("{:.2} ×", player.observer.camera.zoom),
        Label::Readout => format!(
            "{}\n{:.1}°   ·   {:.3} m/s   ·   {:05.2}  /  {:05.2} s",
            clip.impact.profile.description(clip.impact.cue, lang.chinese),
            clip.impact.shot.elevation_rad.to_degrees(), clip.launch_speed_mps, player.time, end
        ),
        Label::Hint if !controls.engaged => lang.text("点击球桌恢复操作，按空格继续回放", "Click to recapture, then press Space to resume").to_owned(),
        Label::Hint if controls.help => lang.text(
            concat!(
                "按住 V 移动鼠标平移焦点，松开后绕焦点旋转  ·  Shift 微调  ·  滚轮调视距  ·  左键拖动缩放\n",
                "每次回放从出杆时的白球位置拉远至 0.45 倍  ·  F 逐个查看落袋  ·  X 切换袋口和滑道  ·  O 全台\n",
                "空格 暂停或继续  ·  ← → 快退快进，暂停时逐帧查看  ·  ↓ ↑ 调速  ·  Home 从头播放\n",
                "金色刻度是落袋时刻  ·  R 或 Esc 退出回放"
            ),
            concat!(
                "Hold V and move the mouse to pan. Release V to orbit. Shift  Fine     Scroll  Distance     Drag LMB  Zoom\n",
                "Replays start at the strike position at 0.45×.     F  Next pot     X  Pocket / return     O  Wide\n",
                "Space  Pause / resume     Left / right  Seek or step while paused     Down / up  Speed     Home  Restart\n",
                "Gold ticks mark pots     R / Esc  Exit replay"
            )
        ).to_owned(),
        Label::Hint => {
            let view = lang.text("按住 V 移焦点   松开后转视角", "Hold V  Pan   Release V  Orbit");
            let transport = if player.time >= end {
                lang.text("空格 重播", "Space  Restart")
            } else if player.paused {
                lang.text("空格 继续   ← → 逐帧", "Space  Resume   Left/right  Step")
            } else {
                lang.text("空格 暂停   ← → 快退快进", "Space  Pause   Left/right  Seek")
            };
            let pots = if clip.pots.is_empty() { "" } else { lang.text("   F 落袋   X 滑道", "   F  Pots   X  Return") };
            let more = lang.text("↓ ↑ 调速   H 帮助   R 退出", "Down/up  Speed   H  Help   R  Exit");
            format!("{view}   ·   {transport}{pots}   ·   {more}")
        }
    }
}

pub fn timeline(replay: Res<Replay>, mut parts: Query<(&Timeline, &mut Node)>) {
    for (part, mut node) in &mut parts {
        let Some((clip, player)) = replay.active() else {
            if matches!(part, Timeline::Bar) && node.display != Display::None {
                node.display = Display::None;
            }
            continue;
        };
        let position = |t: f64| percent((t / clip.duration() * 100.) as f32);
        let display = match part {
            Timeline::Bar => Display::Flex,
            Timeline::Elapsed => {
                let width = position(player.time);
                if node.width != width {
                    node.width = width;
                }
                continue;
            }
            Timeline::Pot(i) => {
                if let Some(pot) = clip.pots.get(*i) {
                    let left = position(pot.time);
                    if node.left != left {
                        node.left = left;
                    }
                    Display::Flex
                } else {
                    Display::None
                }
            }
        };
        if node.display != display {
            node.display = display;
        }
    }
}

pub fn refresh(
    (session, sim, replay): (Res<Session>, Res<SimState>, Res<Replay>),
    controls: Res<Controls>,
    lang: Res<Language>,
    (settings, picker, time): (
        Res<Settings>,
        Res<panel::table_picker::Picker>,
        Res<Time<Real>>,
    ),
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
    let mut out = 0;
    for (ball, cursor, mut node, mut border) in &mut slots {
        let visible = replay.player.is_none()
            && controls.overhead()
            && !session.reset_pending()
            && sim.balls.get(&ball.0).is_some_and(|b| b.removed());
        let display = if visible {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        if visible {
            if sim.balls[&ball.0].out_of_bounds {
                out += 1;
            } else {
                pocketed += 1;
            }
            let tint = if controls.placement.as_ref().is_some_and(|p| p.id == ball.0) {
                ink(245, 198, 108)
            } else if cursor.cursor_over() && session.phase() == SessionPhase::Ready {
                ink(122, 218, 168)
            } else if sim.balls[&ball.0].out_of_bounds {
                ink(239, 153, 97)
            } else {
                Color::NONE
            };
            border.set_if_neq(BorderColor::all(tint));
        }
    }
    let cue_label = || {
        if let Some(impact) = controls.live_impact(&session, &replay) {
            format!(
                "{}   ·   {:.1}°",
                impact.profile.description(impact.cue, lang.chinese),
                impact.shot.elevation_rad.to_degrees()
            )
        } else {
            format!(
                "{}   ·   {:.1}°",
                settings.profile().description(settings.cue(), lang.chinese),
                controls.cue_angle().to_degrees()
            )
        }
    };
    for (label, mut text) in &mut labels {
        let value = match label {
            _ if let Some((clip, player)) = replay.active() => {
                replay_text(&lang, label, &controls, clip, player)
            }
            Label::Hint if settings.draft.is_none() && session.phase() == SessionPhase::Ready
                && !controls.help && !controls.holding_cue()
                && let Some(name) = picker.saved_table(time.elapsed_secs_f64(), lang.chinese) => {
                format!("{}  {name}", lang.text("球桌已保存，下次启动使用", "Saved for next launch"))
            }
            Label::Hint if controls.retry_notice > 0. && controls.engaged
                && settings.draft.is_none() && session.phase() == SessionPhase::Ready => {
                lang.text("暂无可重打的上一杆", "No completed shot to retry yet").to_owned()
            }
            Label::Hint if replay.notice > 0. && settings.draft.is_none() => {
                lang.text("暂无上一杆", "No completed shot to replay yet").to_owned()
            }
            Label::Hint if controls.observer.is_some() && controls.engaged && settings.draft.is_none() => {
                if controls.help {
                    lang.text(
                        "按住 V 前后左右移动鼠标，平移焦点，按住 Shift 微调。松开 V 后，移动鼠标绕焦点旋转。\n滚轮调视距，按住左键前推缩小、后拉放大。按 R 看回放，返回时保留当前视角。\n观察时不能出杆。轻按 S 退出，松开后再按 S 运杆。",
                        "Hold V and move the mouse to pan. Hold Shift for fine movement. Release V to orbit.\nScroll for distance. Drag LMB to zoom. R opens replay and keeps your live view.\nShooting is disabled. Tap S to leave, then press S again to stroke.",
                    )
                } else {
                    lang.text(
                        "按住 V  移动焦点     松开 V  旋转视角     Shift  微调     滚轮  调视距     左键拖动  缩放     R  回放     S  退出观察",
                        "Hold V  Pan     Release V  Orbit     Shift  Fine     Scroll  Distance     Drag LMB  Zoom     R  Replay     S  Exit observation",
                    )
                }.to_owned()
            }
            Label::Heading => match controls.active_guide(&session, &sim, &settings, &replay) {
                Some(Scope::First) => lang.text("简易辅助线  50%", "SIMPLE  50%"),
                Some(Scope::All) => lang.text("全球辅助线  50%", "ALL BALLS  50%"),
                None => lang.text("中式台球", "CHINESE POOL"),
            }.to_owned(),
            Label::Mode if controls.overhead() && out > 0 => {
                format!("{} {pocketed}  ·  {} {out}", lang.text("落袋", "Potted"), lang.text("出界", "Out"))
            }
            Label::Mode if controls.overhead() => {
                format!("{}  {pocketed}", lang.text("已落袋", "Pocketed"))
            }
            Label::Mode => lang.text("自由模式", "Free play").to_owned(),
            Label::Phase if controls.engaged && controls.observer.is_none() && sim.only_spinning() => {
                lang.text("原地旋转", "Spinning in place").to_owned()
            }
            Label::Phase if session.phase() == SessionPhase::Ready
                && controls.engaged && controls.placement.is_none() && controls.observer.is_none()
                && controls.finish.is_none() && controls.auto_adjusted() => format!(
                    "{}   ·   {}",
                    phase_label(&lang, &controls, session.phase()),
                    lang.text("自动避障", "Auto clearance")
                ),
            Label::Phase => phase_label(&lang, &controls, session.phase()).to_owned(),
            Label::Readout if settings.save_failed => lang
                .text(
                    "仅本次生效，设置文件不可写或格式错误",
                    "Session only. Check settings file",
                )
                .to_owned(),
            Label::Readout if let Some(view) = controls.observation().filter(|o| o.zooming) => format!("{:.2} ×", view.camera.zoom),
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
            Label::Readout if let Some(report) = session.active_report() => {
                let id = &session.setup().practice.cue_ball().id;
                let cue = &sim.balls[id];
                let current = if cue.out_of_bounds {
                    lang.text("母球出界", "Cue ball off table").to_owned()
                } else if cue.pocketed {
                    lang.text("母球落袋", "Scratch").to_owned()
                } else {
                    let mut status = format!("{} {:.1} m/s", lang.text("母球", "Cue ball"), cue.speed());
                    if cue.height > 0.0005 {
                        status.push_str(&format!("   ↑ {:.1} mm", cue.height * 1000.));
                    }
                    status
                };
                format!(
                    "{}\n{} {:.3} m/s   ·   {current}",
                    cue_label(),
                    lang.text("出球", "Launch"),
                    report.launch_speed_mps,
                )
            }
            Label::Readout if controls.blocked() => lang.text(
                "球杆受阻，请调整方向或打点",
                "Cue blocked. Change aim or tip position.",
            ).to_owned(),
            Label::Readout if controls.overhead() && !controls.auto_adjusted() => {
                let table = &session.setup().table;
                format!(
                    "{}\n{:.0} × {:.0} mm   ·   Ø{:.2} mm",
                    cue_label(),
                    table.length_m * 1000.,
                    table.width_m * 1000.,
                    table.ball_radius_m * 2000.
                )
            }
            Label::Readout => format!(
                "{}\n{}",
                cue_label(),
                readout(&lang, &controls, &session, &settings)
            ),
            Label::Hint if let Some(cal) = &settings.calibration => {
                let instruction = if cal.retry {
                    lang.text(
                        "这杆未计入。松开 S，再多后拉一些，平顺推到底",
                        "Try again. Release S, pull farther back and push through smoothly.",
                    )
                } else if cal.waiting_for_release {
                    lang.text("已记录，松开 S", "Recorded. Release S.")
                } else {
                    lang.text(
                        "按住 S 后拉，自然前推到球，再松开 S",
                        "Hold S, draw back, push naturally to the ball and release S.",
                    )
                };
                format!("{}   {} / 3     ·     {}\n{instruction}",
                    lang.text("空杆校准", "Dry strokes"), cal.count,
                    lang.text("Esc  取消校准", "Esc  Cancel calibration"))
            }
            Label::Hint if settings.draft.as_ref().is_some_and(|d| d.calibrated) => lang.text(
                "三杆校准完成     F2 保存     K 重新校准     Esc 放弃本次设置",
                "Calibration complete     F2  Save     K  Calibrate again     Esc  Discard changes",
            ).to_owned(),
            Label::Hint if settings.draft.is_some() => {
                let hint = lang.text(
                    "保存后用 S 比较同手速出球    ·    T / Shift + T 定速试杆    ·    R 回放",
                    "Save and stroke with S to compare power. T / Shift + T use fixed speeds. R replays.",
                );
                if let Some(report) = session.last_report() {
                    format!(
                        "{} {:.3} m/s   ·   {}\n{hint}",
                        lang.text("上一杆", "Last shot"),
                        report.launch_speed_mps,
                        measured_path(&lang, report)
                    )
                } else {
                    hint.to_owned()
                }
            }
            Label::Hint if controls.engaged && !controls.help && !controls.overview
                && controls.placement.is_none() && !controls.adjusting_tip() && !controls.adjusting_angle() && controls.withdrawal().is_none()
                && session.phase() == SessionPhase::Ready && settings.cue() == CueKind::Break => lang.text(
                    "开球后自动换斯诺克小头杆     按住 S 后拉再快速前推     Shift + T  大力试杆     B  取消",
                    "One break, then Snooker     Hold S, pull back and push quickly     Shift + T  Hard shot     B  Cancel",
                ).to_owned(),
            Label::Hint if controls.engaged && !controls.help && controls.holding_cue()
                && session.phase() == SessionPhase::Ready => lang.text(
                "松开 S，瞄准下一杆     F1  重打上一杆     R  回放上一杆",
                "Release S to aim the next shot     F1  Retry last shot     R  Replay last shot",
            ).to_owned(),
            Label::Hint if session.phase() == SessionPhase::InMotion
                && controls.engaged && !controls.help => {
                let hand = if controls.holding_cue() {
                    lang.text("松开 S  隐藏球杆     ", "Release S to hide the cue     ")
                } else {
                    ""
                };
                let view = if controls.overview {
                    lang.text("O  返回杆后     V  定点观察", "O  Cue view     V  Observe")
                } else if controls.wide_shot() {
                    lang.text("0.45 倍     鼠标旋转     按住 V 平移焦点     滚轮调视距     O  俯视", "0.45×     Move to orbit     Hold V to pan     Scroll for distance     O  Overview")
                } else if controls.wide_held {
                    lang.text("松开 W 恢复倍率，再按 W 自由观察     O  俯视     V  定点观察", "Release W to restore zoom, tap W again to orbit     O  Overview     V  Observe")
                } else {
                    lang.text("W  0.45 倍自由观察     O  俯视     V  定点观察", "W  Orbit at 0.45×     O  Overview     V  Observe")
                };
                let replay = lang.text("R  回放上一杆", "R  Replay last shot");
                let extra = if sim.only_spinning() {
                    lang.text("     空格  跳过余转", "     Space  Skip remaining spin")
                } else {
                    lang.text("     停球后按 F2 调整打感", "     F2  Adjust when settled")
                };
                format!("{hand}{view}     {replay}{extra}")
            }
            Label::Hint => hint(&lang, &controls, session.phase(), settings.aim().stroke_power_mode).to_owned(),
        };
        if text.0 != value {
            text.0 = value;
        }
    }
}
