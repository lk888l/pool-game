//! Prediction runs off the render thread. The live world only supplies a
//! resting layout and a shot; changing the camera never restarts physics.
mod ribbon;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use bevy::{
    asset::AssetEventSystems,
    camera::{CameraUpdateSystems, visibility::VisibilitySystems},
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use billiards_domain::{ClothSpec, Point, ShotCommand};
use billiards_game::Session;
use billiards_sim::{
    SimState,
    prediction::{Paths, Predictor, Scope},
};

use crate::{
    chalk::Chalk,
    controls::Controls,
    replay::Replay,
    settings::{CueKind, Settings},
};

pub struct GuidePlugin;

impl Plugin for GuidePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Preview>()
            .add_systems(Startup, ribbon::spawn)
            .add_systems(Update, request)
            .add_systems(
                PostUpdate,
                ribbon::draw
                    .after(CameraUpdateSystems)
                    .after(TransformSystems::Propagate)
                    .before(AssetEventSystems)
                    .before(VisibilitySystems::VisibilityPropagate),
            );
    }
}

struct Layout {
    scope: Scope,
    cue: CueKind,
    limit: f32,
    generation: u64,
    cloth: ClothSpec,
    // Manual placements and F3 change the table within the same generation.
    positions: Vec<(Point, bool)>,
}

struct Job {
    shot: ShotCommand,
    task: Task<(Box<Predictor>, Option<Paths>)>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Default, Resource)]
struct Preview {
    layout: Option<Layout>,
    last_direction: Option<Point>,
    idle: Option<Box<Predictor>>,
    job: Option<Job>,
    shown: Option<(ShotCommand, Paths)>,
    redraw: bool,
}

impl Preview {
    fn poll(&mut self) {
        if let Some(job) = &mut self.job
            && let Some((table, result)) = check_ready(&mut job.task)
        {
            self.shown = result.map(|paths| (job.shot, paths));
            self.idle = Some(table);
            self.job = None;
            self.redraw = true;
        }
    }
}

// A full break can span several display frames. Allow at most 6 mm of drift
// per metre while refreshing. Only an exact match can stay cached.
const AIM_DRIFT: f32 = 0.006;

fn close_aim(a: ShotCommand, b: ShotCommand) -> bool {
    (a.direction - b.direction).length() < AIM_DRIFT
        && (a.tip.side - b.tip.side).abs() < 0.05
        && (a.tip.height - b.tip.height).abs() < 0.05
        && (a.elevation_rad - b.elevation_rad).abs() < 2_f32.to_radians()
        && (a.tip_grip - b.tip_grip).abs() < 0.05
        && a.squirt_scale == b.squirt_scale
}

fn request(
    mut preview: ResMut<Preview>,
    controls: Res<Controls>,
    session: Res<Session>,
    sim: Res<SimState>,
    settings: Res<Settings>,
    chalk: Res<Chalk>,
    replay: Res<Replay>,
) {
    let Some(scope) = controls.active_guide(&session, &sim, &settings, &replay) else {
        if preview.layout.is_some() {
            *preview = Preview::default();
        }
        return;
    };
    let setup = session.setup();
    let limit = settings.speed_limit(setup.cloth.max_speed_mps);
    let positions = || sim.balls.values().map(|b| (b.position, b.removed()));
    if !preview.layout.as_ref().is_some_and(|layout| {
        layout.scope == scope
            && layout.cue == settings.cue()
            && layout.limit == limit
            && layout.generation == session.generation()
            && layout.cloth == setup.cloth
            && positions().eq(layout.positions.iter().copied())
    }) {
        *preview = Preview {
            layout: Some(Layout {
                scope,
                cue: settings.cue(),
                limit,
                generation: session.generation(),
                cloth: setup.cloth.clone(),
                positions: positions().collect(),
            }),
            ..default()
        };
    }
    let shot = controls.guide_shot(setup, &settings, &chalk);
    // Don't flash isolated frames of a rapidly rotating prediction. Resume
    // once the direction is stable enough to finish a fresh solve.
    if let Some(last) = preview.last_direction.replace(shot.direction) {
        let step = (last - shot.direction).length();
        if step > AIM_DRIFT || (preview.shown.is_none() && step > AIM_DRIFT / 3.) {
            preview.job = None;
            preview.shown = None;
            return;
        }
    }
    preview.poll();
    if let Some((last, _)) = &preview.shown {
        if *last == shot {
            preview.job = None;
            return;
        }
        if !close_aim(*last, shot) {
            preview.shown = None;
        }
    }
    if preview
        .job
        .as_ref()
        .is_some_and(|job| close_aim(job.shot, shot))
    {
        return;
    }
    let Some(snapshot) = sim.resting_layout() else {
        return;
    };
    let setup = setup.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    let idle = preview.idle.take();
    let task = AsyncComputeTaskPool::get().spawn(async move {
        let mut table = idle.unwrap_or_default();
        let mut result = table.predict(setup, snapshot, shot, scope, || {
            stop.load(Ordering::Relaxed)
        });
        if let Some(paths) = &mut result {
            for points in paths.values_mut() {
                ribbon::simplify(points);
            }
        }
        (table, result)
    });
    preview.job = Some(Job {
        shot,
        task,
        cancelled,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn only_the_current_aim_can_remain_cached() {
        let catalog = billiards_domain::Catalog::load(crate::bundled_file("catalog.ron")).unwrap();
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            billiards_game::GamePlugin::new(catalog).with_rack_seed(42),
        ))
        .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(16),
        ))
        .insert_resource(Settings::load(&std::env::temp_dir().join("guide-test.ron")))
        .init_resource::<Controls>()
        .init_resource::<Replay>()
        .init_resource::<Chalk>()
        .init_resource::<Preview>()
        .add_systems(Update, request);
        app.update();
        app.update();
        assert!(app.world().resource::<Preview>().job.is_none());
        let cue = app.world().resource::<SimState>().balls["cue"].position;
        app.world_mut().resource_mut::<Controls>().guide = Some(Scope::All);
        app.update();
        let stop = app
            .world()
            .resource::<Preview>()
            .job
            .as_ref()
            .unwrap()
            .cancelled
            .clone();
        app.world_mut().resource_mut::<Controls>().yaw = 0.4;
        app.update();
        assert!(stop.load(Ordering::Relaxed));
        assert!(app.world().resource::<Preview>().shown.is_none());
        let start = Instant::now();
        while app.world().resource::<Preview>().shown.is_none() {
            assert!(start.elapsed() < Duration::from_secs(10));
            app.update();
        }
        let (shot, paths) = app.world().resource::<Preview>().shown.as_ref().unwrap();
        assert_eq!(shot.direction, Point::new(0.4_f32.cos(), 0.4_f32.sin()));
        assert_eq!(paths["cue"][0].xz(), Vec2::new(cue.x, cue.z));
        assert_eq!(
            app.world().resource::<SimState>().balls["cue"].position,
            cue
        );
        assert!(app.world().resource::<Replay>().clip.is_none());
        app.world_mut().resource_mut::<Preview>().redraw = false;
        app.world_mut().resource_mut::<Controls>().zoom = 1.5;
        app.update();
        let preview = app.world().resource::<Preview>();
        assert!(preview.job.is_none() && preview.shown.is_some() && !preview.redraw);
        assert!(
            app.world_mut()
                .resource_mut::<SimState>()
                .place_ball("cue", Point::new(-0.75, 0.12))
        );
        app.update();
        let preview = app.world().resource::<Preview>();
        assert!(preview.job.is_some() && preview.shown.is_none());
        app.world_mut().resource_mut::<Controls>().guide = None;
        app.update();
        let preview = app.world().resource::<Preview>();
        assert!(preview.job.is_none() && preview.shown.is_none());
    }
}
