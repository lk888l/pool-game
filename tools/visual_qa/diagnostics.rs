//! Included only in a disposable profiling copy of the review driver.
use super::Review;
use bevy::{
    app::{RunFixedMainLoop, RunFixedMainLoopSystems as FixedLoop},
    diagnostic::DiagnosticsStore,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems, diagnostic::RenderDiagnosticsPlugin,
        renderer::render_system, view::prepare_windows,
    },
};
use std::{
    fmt::Write,
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Resource, Default)]
struct Timers {
    frame: Option<Instant>,
    step: Option<Instant>,
    fixed_ms: f64,
    window: Option<Instant>,
}

// The render app and main app run concurrently. The GPU timestamps are
// asynchronous, so only compare distributions within each measured period.
#[derive(Clone, Resource, Default)]
struct RenderTimes(Arc<Mutex<[f64; 3]>>);

fn ms(start: Option<Instant>) -> f64 {
    start.unwrap().elapsed().as_secs_f64() * 1000.
}

pub(super) fn install(app: &mut App) {
    let times = RenderTimes::default();
    app.add_plugins(RenderDiagnosticsPlugin)
        .init_resource::<Timers>()
        .insert_resource(times.clone())
        .add_systems(First, |mut t: ResMut<Timers>| {
            t.frame = Some(Instant::now())
        })
        .add_systems(
            RunFixedMainLoop,
            (
                (|mut t: ResMut<Timers>| t.step = Some(Instant::now()))
                    .after(FixedLoop::BeforeFixedMainLoop)
                    .before(FixedLoop::FixedMainLoop),
                (|mut t: ResMut<Timers>| t.fixed_ms = ms(t.step))
                    .after(FixedLoop::FixedMainLoop)
                    .before(FixedLoop::AfterFixedMainLoop),
            ),
        )
        .add_systems(Last, record);
    app.sub_app_mut(RenderApp)
        .init_resource::<Timers>()
        .insert_resource(times)
        .add_systems(
            Render,
            (
                (|mut t: ResMut<Timers>| t.frame = Some(Instant::now()))
                    .before(RenderSystems::ExtractCommands),
                (|mut t: ResMut<Timers>| t.window = Some(Instant::now()))
                    .before(prepare_windows)
                    .in_set(RenderSystems::PrepareViews),
                (|t: Res<Timers>, r: Res<RenderTimes>| r.0.lock().unwrap()[0] = ms(t.window))
                    .after(prepare_windows)
                    .in_set(RenderSystems::PrepareViews),
                (|mut t: ResMut<Timers>, r: Res<RenderTimes>| {
                    r.0.lock().unwrap()[1] = ms(t.frame);
                    t.step = Some(Instant::now());
                })
                .before(render_system)
                .in_set(RenderSystems::Render),
                (|t: Res<Timers>, r: Res<RenderTimes>| r.0.lock().unwrap()[2] = ms(t.step))
                    .after(render_system)
                    .in_set(RenderSystems::Render),
            ),
        );
}

fn record(
    d: Res<DiagnosticsStore>,
    review: Res<Review>,
    t: Res<Timers>,
    render: Res<RenderTimes>,
    mut last: Local<Option<bevy::platform::time::Instant>>,
) {
    if review.bench_seconds < 8. {
        return;
    }
    let Some(now) = d
        .iter()
        .filter(|s| s.path().as_str().starts_with("render/"))
        .filter_map(|s| s.measurement().map(|v| v.time))
        .max()
    else {
        return;
    };
    if *last == Some(now) {
        return;
    }
    *last = Some(now);
    let [acquire, prep, submit] = *render.0.lock().unwrap();
    let mut line = format!(
        "PROFILE {:.6} main={:.6} fixed={:.6} acquire={acquire:.6} render_prep={prep:.6} submit_present={submit:.6}",
        review.bench_seconds - 8.,
        ms(t.frame),
        t.fixed_ms
    );
    for s in d.iter() {
        let Some(m) = s.measurement() else {
            continue;
        };
        let name = s.path().as_str();
        if m.time == now && (name.ends_with("elapsed_gpu") || name.ends_with("shader_invocations"))
        {
            write!(line, " {}={:.6}", name.replace(' ', "_"), m.value).unwrap();
        }
    }
    println!("{line}");
}
