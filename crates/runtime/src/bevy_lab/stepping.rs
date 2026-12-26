use crate::bevy_controls::ControlsBlocked;
use bevy::{
    ecs::schedule::{NodeId, Schedules, Stepping},
    prelude::*,
    reflect::TypePath,
};
use std::any::TypeId;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, step.run_if(any_with_component::<Stepper>));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let (body, stepper) = match id {
        "system_stepping" => {
            let stepper = Stepper::new();
            (stepper.panel(), Some(stepper))
        }
        "auto_register_static:main" => {
            let result = startup_lookup().unwrap_or_else(|| "Startup lookup failed".into());
            info!("Bevy {id}: {result}");
            (result, None)
        }
        _ => return false,
    };
    let mut panel = commands.spawn((
        ChildOf(root),
        Transform::default(),
        Pickable::IGNORE,
        Node {
            position_type: PositionType::Absolute,
            top: percent(24),
            left: percent(6),
            width: percent(88),
            padding: UiRect::all(px(16)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.025, 0.045, 0.075, 0.94)),
        Text::new(body),
        TextFont::from_font_size(19.),
    ));
    if let Some(stepper) = stepper {
        panel.insert(stepper);
    }
    true
}

#[derive(Component)]
struct Stepper(World);

#[derive(Resource, Default)]
struct Trace {
    count: usize,
    calls: Vec<&'static str>,
}

impl Trace {
    fn record(&mut self, name: &'static str, stepping: &Stepping) {
        self.calls.push(name);
        self.count += 1;
        if stepping.is_enabled() {
            info!("Bevy system_stepping · {}: {name}", self.count);
        }
    }
}

fn sample(mut trace: ResMut<Trace>, stepping: Res<Stepping>) {
    trace.calls.clear();
    trace.record("sample", &stepping);
}

fn simulate(mut trace: ResMut<Trace>, stepping: Res<Stepping>) {
    trace.record("simulate", &stepping);
}

fn publish(mut trace: ResMut<Trace>, stepping: Res<Stepping>) {
    trace.record("publish", &stepping);
}

impl Stepper {
    fn new() -> Self {
        let mut world = World::new();
        world.init_resource::<Trace>();
        let mut stepping = Stepping::default();
        stepping.add_schedule(Update).enable();
        world.insert_resource(stepping);

        // This private world has no MainSchedulePlugin to apply queued stepping actions.
        let mut first = Schedule::new(First);
        first.add_systems(Stepping::begin_frame);
        world.add_schedule(first);
        let mut update = Schedule::new(Update);
        update.add_systems((sample, simulate, publish).chain());
        world.add_schedule(update);
        let mut stepper = Self(world);
        stepper.frame();
        stepper
    }

    fn frame(&mut self) {
        self.0.run_schedule(First);
        self.0.run_schedule(Update);
    }

    fn panel(&self) -> String {
        let trace = self.0.resource::<Trace>();
        let stepping = self.0.resource::<Stepping>();
        let mode = if stepping.is_enabled() {
            // Between passes Bevy clears the cursor until the next begin_frame.
            let cursor = stepping.cursor();
            let schedule = self.0.resource::<Schedules>().get(Update).unwrap();
            let (_, next) = schedule
                .systems()
                .unwrap()
                .find(|(key, _)| cursor.is_none_or(|(_, id)| id == NodeId::System(*key)))
                .unwrap();
            format!("Paused  /  Next: {}", next.name().shortname())
        } else {
            "Running".into()
        };
        format!(
            "{mode}  /  {} calls\n\nCurrent pass: {}",
            trace.count,
            trace.calls.join(" → ")
        )
    }
}

fn step(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut panels: Query<(&mut Stepper, &mut Text)>,
) {
    let pressed = |key| !blocked.as_deref().is_some_and(|b| b.0) && keys.just_pressed(key);
    for (mut stepper, mut text) in &mut panels {
        let mut stepping = stepper.0.resource_mut::<Stepping>();
        if pressed(KeyCode::KeyP) {
            if stepping.is_enabled() {
                stepping.disable();
            } else {
                stepping.enable();
            }
        } else if pressed(KeyCode::Space) {
            stepping.enable().step_frame();
        } else if pressed(KeyCode::Enter) {
            stepping.enable().continue_frame();
        } else if stepping.is_enabled() {
            // Keep ticking: the schedule executor, not the input handler, pauses the systems.
            stepper.frame();
            continue;
        }
        stepper.frame();
        text.0 = stepper.panel();
    }
}

mod library {
    use super::*;

    #[derive(Reflect)]
    pub(super) struct Waypoint {
        distance: u32,
    }

    mod private {
        #[derive(bevy::prelude::Reflect)]
        struct PrivateStruct;
    }
}

#[derive(Resource, Default)]
struct StartupResult(Option<String>);

fn startup_lookup() -> Option<String> {
    // App::new populates this registry via Bevy's configured auto-registration
    // backend. The isolated reference build additionally checks the static backend.
    let mut app = App::new();
    app.init_resource::<StartupResult>()
        .add_systems(Startup, |types: Res<AppTypeRegistry>, mut result: ResMut<StartupResult>| {
            result.0 = lookup(&types.read());
        });
    app.update();
    app.world_mut().remove_resource::<StartupResult>()?.0
}

fn lookup(registry: &bevy::reflect::TypeRegistry) -> Option<String> {
    let private = registry.get_with_type_path(concat!(module_path!(), "::library::private::PrivateStruct"))?;
    let entry = registry.get_with_type_path(library::Waypoint::type_path())?;
    if entry.type_id() != TypeId::of::<library::Waypoint>() {
        return None;
    }
    let info = entry.type_info();
    let field = info.as_struct().ok()?.field("distance")?;
    Some(format!(
        "Startup lookup resolved\n{}\n{}: {}\n{}",
        info.type_path(),
        field.name(),
        field.type_path(),
        private.type_info().type_path()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn("system_stepping", root, &mut world.commands()));
        world.flush();
        let panel = world.get::<Children>(root).unwrap()[0];
        (app, root, panel)
    }

    fn scratch(app: &App, panel: Entity) -> &World {
        &app.world().get::<Stepper>(panel).unwrap().0
    }

    fn press(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(key);
        keys.press(key);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
    }

    #[test]
    fn each_press_runs_one_system_then_waits() {
        let (mut app, _, panel) = setup();
        app.update();
        assert_eq!(scratch(&app, panel).resource::<Trace>().count, 0);
        for (index, [name, next]) in [
            ["sample", "simulate"],
            ["simulate", "publish"],
            ["publish", "sample"],
            ["sample", "simulate"],
        ]
        .into_iter()
        .enumerate()
        {
            press(&mut app, KeyCode::Space);
            app.update();
            let world = scratch(&app, panel);
            assert!(world.resource::<Stepping>().cursor().is_some());
            let text = app.world().get::<Text>(panel).unwrap();
            assert!(text.0.contains(&format!("Next: {next}")));
            let trace = world.resource::<Trace>();
            assert_eq!(trace.count, index + 1);
            assert_eq!(trace.calls.last(), Some(&name));
        }
    }

    #[test]
    fn continue_finishes_the_pass_and_resume_runs_until_paused() {
        let (mut app, _, panel) = setup();
        press(&mut app, KeyCode::Space);
        press(&mut app, KeyCode::Enter);
        app.update();
        let trace = scratch(&app, panel).resource::<Trace>();
        assert_eq!(trace.count, 3);
        assert_eq!(trace.calls, ["sample", "simulate", "publish"]);

        press(&mut app, KeyCode::KeyP);
        assert!(!scratch(&app, panel).resource::<Stepping>().is_enabled());
        assert_eq!(scratch(&app, panel).resource::<Trace>().count, 6);
        app.update();
        assert_eq!(scratch(&app, panel).resource::<Trace>().count, 9);
        press(&mut app, KeyCode::KeyP);
        app.update();
        assert!(scratch(&app, panel).resource::<Stepping>().is_enabled());
        assert_eq!(scratch(&app, panel).resource::<Trace>().count, 9);
    }

    #[test]
    fn removing_root_drops_the_running_world_without_changing_host_stepping() {
        let (mut app, root, panel) = setup();
        app.insert_resource(ControlsBlocked(true));
        press(&mut app, KeyCode::KeyP);
        assert_eq!(scratch(&app, panel).resource::<Trace>().count, 0);
        app.insert_resource(ControlsBlocked(false));
        press(&mut app, KeyCode::KeyP);
        assert!(!app.world().contains_resource::<Stepping>());
        app.world_mut().despawn(root);
        app.update();
        assert!(app.world().get_entity(panel).is_err());
        assert!(!app.world().contains_resource::<Stepping>());
        assert!(!app.world().contains_resource::<Trace>());
    }

    #[test]
    fn automatic_startup_lookup_includes_private_library_types() {
        assert!(lookup(&bevy::reflect::TypeRegistry::default()).is_none());
        let output = startup_lookup().unwrap();
        assert!(output.contains("::library::Waypoint"));
        assert!(output.contains("distance: u32"));
        assert!(output.contains("::library::private::PrivateStruct"));
    }
}
