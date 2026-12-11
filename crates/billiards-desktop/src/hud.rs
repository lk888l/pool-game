use crate::controls::Controls;
use bevy::{
    prelude::*,
    text::{FontCx, FontWeight},
};
use billiards_domain::FactKind;
use billiards_game::{Session, SessionPhase};

#[derive(Resource)]
pub struct Language {
    chinese: bool,
}

impl Language {
    fn text(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.chinese { zh } else { en }
    }
}

#[derive(Component)]
pub enum Label {
    Practice,
    Phase,
    Readout,
    Hint,
}

fn ink(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}

pub fn spawn(mut commands: Commands, mut fonts: ResMut<FontCx>) {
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
                top: px(20),
                left: px(22),
                ..panel_node.clone()
            },
            BackgroundColor(panel),
            panel_border,
        ))
        .with_children(|p| {
            p.spawn((
                Text::new(lang.text("中式台球训练", "CHINESE POOL  /  PRACTICE")),
                font(12.0, FontWeight::MEDIUM),
                TextColor(ink(122, 198, 158)),
            ));
            p.spawn((
                Label::Practice,
                Text::default(),
                font(22.0, FontWeight::SEMIBOLD),
                TextColor(ink(238, 236, 228)),
            ));
        });
    commands
        .spawn((
            Node {
                top: px(20),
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
    commands.insert_resource(lang);
}

fn phase_label(lang: &Language, controls: &Controls, phase: SessionPhase) -> &'static str {
    if !controls.engaged {
        return lang.text("操作已暂停", "Input paused");
    }
    match phase {
        SessionPhase::AwaitReset => lang.text("已落袋", "Pocketed"),
        SessionPhase::InMotion => lang.text("球在运动", "Balls in motion"),
        SessionPhase::Ready if controls.overview => lang.text("全台观察", "Table overview"),
        SessionPhase::Ready if controls.withdrawal().is_some() => lang.text("运杆", "Stroke"),
        SessionPhase::Ready => lang.text("瞄准", "Aiming"),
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
            "{:.2} m/s   ·   {} {}   ·   {} {}",
            report.command.speed_mps,
            lang.text("碰球", "Ball"),
            balls,
            lang.text("碰库", "Rail"),
            rails
        );
    }
    if let Some(speed) = controls.last_speed {
        return format!("{}  {:.2} m/s", lang.text("出球", "Launch"), speed);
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
                "横移瞄准  ·  纵移调整视角  ·  滚轮缩放\n",
                "按住 S，向后拉杆，再向前推杆击球；提前松开可取消\n",
                "O 俯视  ·  R 复位  ·  1–3 或 [ ] 切换练习  ·  Esc 释放鼠标"
            ),
            concat!(
                "Move to aim and tilt. Scroll to zoom.\n",
                "Hold S, pull back, then push forward to strike. Release S early to cancel.\n",
                "O  Overview     R  Reset     1–3 or [ ]  Practices     Esc  Release mouse"
            ),
        );
    }
    if phase == SessionPhase::AwaitReset {
        return lang.text(
            "R  重新摆球     [ ]  切换练习",
            "R  Reset the balls     [ ]  Change practice",
        );
    }
    if controls.overview {
        return lang.text(
            "O  返回球杆视角     R  复位     [ ]  切换练习",
            "O  Cue view     R  Reset     [ ]  Change practice",
        );
    }
    lang.text(
        "鼠标瞄准     按住 S 后拉、前推击球     O  俯视     R  复位     H  帮助",
        "Mouse  Aim     Hold S  Pull back, then push     O  Overview     R  Reset     H  Controls",
    )
}

pub fn refresh(
    session: Res<Session>,
    controls: Res<Controls>,
    lang: Res<Language>,
    mut labels: Query<(&Label, &mut Text)>,
) {
    for (label, mut text) in &mut labels {
        let value = match label {
            Label::Practice => {
                let practice = &session.setup().practice;
                let name = if lang.chinese || practice.name.is_ascii() {
                    &practice.name
                } else {
                    &practice.id
                };
                format!(
                    "{} / {}   {}",
                    session.practice_index() + 1,
                    session.practice_count(),
                    name
                )
            }
            Label::Phase => phase_label(&lang, &controls, session.phase()).to_owned(),
            Label::Readout => readout(&lang, &controls, &session),
            Label::Hint => {
                let hint = hint(&lang, &controls, session.phase());
                if controls.overview && controls.engaged && !controls.help {
                    let table = &session.setup().table;
                    format!(
                        "{} {:.0} × {:.0} mm  ·  {} Ø{:.2} mm     |     {hint}",
                        lang.text("库鼻内沿", "Playing area"),
                        table.length_m * 1000.0,
                        table.width_m * 1000.0,
                        lang.text("球", "Ball"),
                        table.ball_radius_m * 2000.0,
                    )
                } else {
                    hint.to_owned()
                }
            }
        };
        if text.0 != value {
            text.0 = value;
        }
    }
}
