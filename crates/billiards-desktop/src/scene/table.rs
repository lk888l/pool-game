//! Assemble the selected cabinet and the shared, playable table geometry.
use crate::{
    occlusion::ContactPatches,
    surface::{self, SurfaceAssets, Trim},
    tables::TableCatalog,
};
use bevy::{light::NotShadowCaster, prelude::*};
use billiards_domain::TableSpec;
use billiards_game::Session;

pub(super) fn update_table(
    mut commands: Commands,
    session: Res<Session>,
    catalog: Res<TableCatalog>,
    (server, mut materials): (Res<AssetServer>, ResMut<Assets<StandardMaterial>>),
    patches: Res<ContactPatches>,
    mut assets: SurfaceAssets,
    mut loaded: Local<Option<(String, Entity)>>,
) {
    let table = &session.setup().table;
    if loaded.as_ref().is_some_and(|(id, _)| id == &table.id) {
        return;
    }
    if let Some((_, entity)) = loaded.take() {
        commands.entity(entity).despawn();
    }
    let parent = commands
        .spawn((
            Name::new("Billiard table"),
            Transform::default(),
            Visibility::Inherited,
        ))
        .id();
    let skin = catalog.get(&table.id);
    let finish = skin.map(|set| set.active().finish).unwrap_or_default();
    let trim = Trim::new(finish, &server, &mut materials);
    surface::build_surface(
        &mut commands,
        &mut assets,
        parent,
        table,
        finish,
        trim.as_ref(),
    );
    if let Some(skin) = skin {
        let scale = Vec3::new(table.length_m, table.height_m, table.width_m)
            / Vec3::from_array(skin.reference_m);
        commands.spawn((
            ChildOf(parent),
            WorldAssetRoot(
                server.load(GltfAssetLabel::Scene(0).from_asset(skin.active().cabinet.clone())),
            ),
            Transform::from_scale(scale),
        ));
        if let Some(shadow) = &skin.floor_shadow {
            let [w, d] = shadow.size_xz_m;
            let material = StandardMaterial {
                base_color_texture: Some(server.load(shadow.image.clone())),
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                ..default()
            };
            commands.spawn((
                ChildOf(parent),
                Name::new("Baked cabinet floor visibility"),
                Mesh3d(
                    assets
                        .meshes
                        .add(Plane3d::default().mesh().size(w * scale.x, d * scale.z)),
                ),
                MeshMaterial3d(materials.add(material)),
                Transform::from_xyz(0.0, 0.0003, 0.0),
                NotShadowCaster,
            ));
        }
        for &[x, z] in skin.feet_xz_m() {
            commands.spawn((
                ChildOf(parent),
                patches.patch(),
                Transform::from_xyz(x * scale.x, 0.0005, z * scale.z).with_scale(Vec3::new(
                    0.18 * scale.x,
                    1.0,
                    0.18 * scale.z,
                )),
            ));
        }
    } else if let Some(trim) = &trim {
        generic_stand(&mut commands, &mut assets.meshes, trim, parent, table);
    }
    *loaded = Some((table.id.clone(), parent));
}

// A new table ID is playable before an artist supplies its cabinet.
fn generic_stand(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    trim: &Trim,
    parent: Entity,
    table: &TableSpec,
) {
    let cube = meshes.add(
        Cuboid::default()
            .mesh()
            .build()
            .with_generated_tangents()
            .expect("stand cuboid generates tangents"),
    );
    let mut timber = |pos, scale| {
        commands.spawn((
            ChildOf(parent),
            Mesh3d(cube.clone()),
            MeshMaterial3d(trim.rail.clone()),
            Transform::from_translation(pos).with_scale(scale),
        ));
    };
    let (x, y, z) = (table.length_m, table.height_m, table.width_m);
    timber(Vec3::Y * y * 0.86, Vec3::new(x * 0.94, y * 0.22, z * 0.86));
    for sx in [-1.0, 1.0] {
        for sz in [-1.0, 1.0] {
            timber(
                Vec3::new(sx * x * 0.38, y * 0.38, sz * z * 0.33),
                Vec3::new(0.13, y * 0.76, 0.13),
            );
        }
    }
}
