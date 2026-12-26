use crate::bevy_controls::ControlsBlocked;
use bevy::{
    prelude::*,
    reflect::{TypePath, TypeRegistry},
};
use std::any::TypeId;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, step.run_if(any_with_component::<Stepper>));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let (body, stepper) = match id {
        "system_stepping" => {
            let stepper = Stepper::new();
            (stepper.0.resource::<Trace>().panel(), Some(stepper))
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
    next: usize,
    count: usize,
    calls: Vec<&'static str>,
}

const SYSTEMS: [&str; 3] = ["sample", "simulate", "publish"];

impl Trace {
    fn record(&mut self, name: &'static str) {
        if self.next == 0 {
            self.calls.clear();
        }
        self.calls.push(name);
        self.count += 1;
        info!("Bevy system_stepping · {}: {name}", self.count);
    }

    fn panel(&self) -> String {
        format!(
            "Paused  /  {} calls  /  Next: {}\n\nCurrent pass: {}",
            self.count,
            SYSTEMS[self.next],
            self.calls.join(" → ")
        )
    }
}

impl Stepper {
    fn new() -> Self {
        let mut world = World::new();
        world.init_resource::<Trace>();
        let mut schedule = Schedule::new(Update);
        for (index, name) in SYSTEMS.into_iter().enumerate() {
            schedule.add_systems(
                (move |mut trace: ResMut<Trace>| trace.record(name))
                    .run_if(move |trace: Res<Trace>| trace.next == index),
            );
        }
        world.add_schedule(schedule);
        Self(world)
    }

    fn advance(&mut self) -> String {
        // Keep the selector fixed until every run condition has been evaluated.
        self.0.run_schedule(Update);
        let mut trace = self.0.resource_mut::<Trace>();
        trace.next = (trace.next + 1) % SYSTEMS.len();
        trace.panel()
    }
}

fn step(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut panels: Query<(&mut Stepper, &mut Text)>,
) {
    if blocked.as_deref().is_some_and(|b| b.0) || !keys.just_pressed(KeyCode::Space) {
        return;
    }
    for (mut stepper, mut text) in &mut panels {
        text.0 = stepper.advance();
    }
}

mod library {
    use super::*;

    #[derive(Reflect)]
    #[reflect(no_auto_register)]
    pub(super) struct Waypoint {
        distance: u32,
    }

    pub(super) static TYPES: &[fn(&mut TypeRegistry)] = &[TypeRegistry::register::<Waypoint>];
}

#[derive(Resource, Default)]
struct LocalTypes(TypeRegistry);

fn register_library(mut types: ResMut<LocalTypes>) {
    for register in library::TYPES {
        register(&mut types.0);
    }
}

fn startup_lookup() -> Option<String> {
    let mut world = World::new();
    world.init_resource::<LocalTypes>();
    let mut startup = Schedule::new(Startup);
    startup.add_systems(register_library);
    startup.run(&mut world);

    let registry = &world.resource::<LocalTypes>().0;
    let entry = registry.get_with_type_path(library::Waypoint::type_path())?;
    if entry.type_id() != TypeId::of::<library::Waypoint>() {
        return None;
    }
    let info = entry.type_info();
    let field = info.as_struct().ok()?.field("distance")?;
    Some(format!(
        "Startup lookup resolved\n{}\n\n{}: {}",
        info.type_path(),
        field.name(),
        field.type_path()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_press_runs_one_system_then_waits() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let panel = app
            .world_mut()
            .spawn((Stepper::new(), Text::default()))
            .id();
        for count in 0..=4_usize {
            if count > 0 {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.release(KeyCode::Space);
                keys.press(KeyCode::Space);
            }
            app.update();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .clear();
            app.update();
            let scratch = &app.world().get::<Stepper>(panel).unwrap().0;
            let trace = scratch.resource::<Trace>();
            assert_eq!(trace.count, count);
            assert_eq!(
                trace.calls.last(),
                count.checked_sub(1).map(|i| &SYSTEMS[i % SYSTEMS.len()])
            );
        }
    }

    #[test]
    fn explicit_startup_list_resolves_library_metadata() {
        let output = startup_lookup().unwrap();
        assert!(output.contains("::library::Waypoint"));
        assert!(output.contains("distance: u32"));
    }
}
