use bevy::{
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};

pub const FIXTURE_HEIGHT_M: f32 = 2.38;

pub type BaizeMaterial = ExtendedMaterial<StandardMaterial, BaizeExtension>;
pub type ResinBallMaterial = ExtendedMaterial<StandardMaterial, ResinBallExtension>;

/// Registers the custom deferred-compatible material extensions for napped
/// Merino wool baize cloth and Aramith phenolic resin billiard balls.
pub struct BilliardsMaterialsPlugin;

impl Plugin for BilliardsMaterialsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            MaterialPlugin::<BaizeMaterial>::default(),
            MaterialPlugin::<ResinBallMaterial>::default(),
        ));
    }
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct BaizeParams {
    /// RGB linear sheen tint, W sheen radiance scale (cd/m^2).
    pub sheen_tint_and_strength: Vec4,
    /// X: bed height (m), Y: half length (m), Z: half width (m), W: chalk wear strength.
    pub table_metrics: Vec4,
    /// X: brushed nap direction (+1 toward foot), Y: macro variation, Z: cushion flag, W: lamp Y.
    pub nap_and_lamp: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct BaizeExtension {
    #[uniform(100)]
    pub params: BaizeParams,
}

impl BaizeExtension {
    pub fn bed() -> Self {
        Self {
            params: BaizeParams {
                // Soft velvety Liber Win 8848 sheared Merino wool grazing sheen.
                sheen_tint_and_strength: Vec4::new(0.145, 0.41, 0.185, 8.8),
                table_metrics: Vec4::new(0.798, 1.27, 0.635, 0.68),
                nap_and_lamp: Vec4::new(1.0, 0.90, 0.0, FIXTURE_HEIGHT_M),
            },
        }
    }

    pub fn cushion() -> Self {
        Self {
            params: BaizeParams {
                sheen_tint_and_strength: Vec4::new(0.155, 0.43, 0.195, 10.2),
                table_metrics: Vec4::new(0.798, 1.27, 0.635, 0.14),
                nap_and_lamp: Vec4::new(1.0, 0.55, 1.0, FIXTURE_HEIGHT_M),
            },
        }
    }
}

impl MaterialExtension for BaizeExtension {
    fn fragment_shader() -> ShaderRef {
        "shaders/baize.wesl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "shaders/baize.wesl".into()
    }
}

#[derive(ShaderType, Reflect, Debug, Clone, Copy)]
pub struct ResinBallParams {
    /// RGB linear emerald cloth bounce color, W radiance scale (cd/m^2).
    pub cloth_bounce_and_strength: Vec4,
    /// X: bed height (m), Y: ball radius (m), Z: subsurface rim radiance (cd/m^2), W: lamp Y.
    pub ball_metrics: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct ResinBallExtension {
    #[uniform(100)]
    pub params: ResinBallParams,
}

impl Default for ResinBallExtension {
    fn default() -> Self {
        Self {
            params: ResinBallParams {
                // Match Liber Win 8848 natural championship green bounce onto ball undersides.
                cloth_bounce_and_strength: Vec4::new(0.115, 0.38, 0.155, 32.0),
                ball_metrics: Vec4::new(0.798, 0.028575, 3.2, FIXTURE_HEIGHT_M),
            },
        }
    }
}

impl MaterialExtension for ResinBallExtension {
    fn fragment_shader() -> ShaderRef {
        "shaders/resin_ball.wesl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "shaders/resin_ball.wesl".into()
    }
}
