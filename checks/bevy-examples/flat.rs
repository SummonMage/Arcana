//! Flat starter comparison, compiled by compare-sprite.sh in its isolated package.
use bevy::{
    prelude::*,
    render::{view::screenshot::{Screenshot, ScreenshotCaptured}, RenderPlugin},
};

pub(super) fn run(id: &str) {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window { resolution: (1200, 400).into(), ..default() }),
        ..default()
    }).set(RenderPlugin { synchronous_pipeline_compilation: true, ..default() })
      .disable::<bevy::audio::AudioPlugin>());
    if std::env::args().nth(2).unwrap() == "arcana.rgb" {
        let mut ops = super::flat::starter(id).unwrap();
        for entity in ops.as_array_mut().unwrap() {
            assert_eq!(entity.as_object_mut().unwrap().remove("op").unwrap(), "createEntity");
        }
        let scene = serde_json::from_value(serde_json::json!({"name":"main","entities":ops})).unwrap();
        let gray = id == "mesh2d_arcs";
        app.add_plugins(arcana_runtime::bevy_flat::plugin)
            .add_systems(Startup, move |mut commands: Commands| {
                let mut camera = Camera::default();
                if gray {
                    camera.clear_color = ClearColorConfig::Custom(bevy::color::palettes::css::GRAY.into());
                }
                let view = commands.spawn((Camera3d::default(), camera, bevy::camera::visibility::RenderLayers::layer(0))).id();
                arcana_runtime::bevy_flat::spawn(&mut commands, view, &scene).unwrap();
            });
    } else {
        match id {
            "mesh2d" => app.add_systems(Startup, super::mesh2d::setup),
            "mesh2d_vertex_color_texture" => app.add_systems(Startup, super::mesh2d_vertex_color_texture::setup),
            "mesh2d_alpha_mode" => app.add_systems(Startup, super::mesh2d_alpha_mode::setup),
            "mesh2d_arcs" => app.add_systems(Startup, super::mesh2d_arcs::setup),
            "2d_shapes" => app.add_systems(Startup, super::profiles::setup),
            _ => panic!("unknown drawing {id}"),
        };
    }
    app.add_systems(Last, capture).run();
}

fn capture(mut commands: Commands, mut tick: Local<u32>,
    materials: Res<Assets<ColorMaterial>>, images: Res<Assets<Image>>) {
    *tick += 1;
    if *tick < 20 { return; }
    let expected_texture = match std::env::args().nth(1).unwrap().as_str() {
        "flat:mesh2d_vertex_color_texture" | "flat:mesh2d_arcs" | "flat:mesh2d_alpha_mode" => true,
        _ => false,
    };
    if expected_texture && !materials.iter().any(|(_, m)| {
        m.texture.as_ref().is_some_and(|handle| images.contains(handle))
    }) { return; }
    *tick = 0;
    commands.spawn(Screenshot::primary_window()).observe(
        |shot: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
            let rgb = shot.image.clone().try_into_dynamic().unwrap().to_rgb8();
            std::fs::write(std::env::args().nth(2).unwrap(), rgb.into_raw()).unwrap();
            exit.write(AppExit::Success);
        },
    );
}
