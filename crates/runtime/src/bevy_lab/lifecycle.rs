//! One-shot applications. Only the scratch app owns the runner and its exit messages.
use bevy::{
    app::{AppExit, PluginGroupBuilder, ScheduleRunnerPlugin},
    ecs::schedule::{Schedules, SingleThreadedExecutor},
    prelude::*,
};
use std::{cell::RefCell, rc::Rc, time::Duration};

// App::run consumes the world. Keep its output available to the caller without a
// global logger, and keep every schedule on the calling thread.
type Output = Rc<RefCell<Vec<String>>>;

pub(super) fn run(id: &str) -> Option<String> {
    let configure: fn(&mut App) = match id {
        "hello_world" => hello_world,
        "custom_loop" => custom_loop,
        "empty" => |_| {},
        "headless" => headless,
        "plugin" => plugin,
        "plugin_group" => |app| {
            app.add_plugins(Greetings);
        },
        "without_winit" => without_winit,
        _ => return None,
    };

    let mut app = App::new();
    let output = Output::default();
    if id != "empty" {
        app.insert_non_send(output.clone());
    }
    configure(&mut app);
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
    let exit = app.run();
    if id == "empty" || exit != AppExit::Success {
        return Some(format!("App::run returned {exit:?}"));
    }
    Some(output.take().join("\n"))
}

fn hello_world(app: &mut App) {
    app.add_systems(Startup, |output: NonSend<Output>| {
        output.borrow_mut().push("Hello, World!".into());
    });
}

#[derive(Resource)]
struct InputLine(String);

fn custom_loop(app: &mut App) {
    app.add_systems(Update, |line: Res<InputLine>, output: NonSend<Output>| {
        output.borrow_mut().push(format!("You typed: {}", line.0));
    });
    app.set_runner(|mut app| {
        app.finish();
        app.cleanup();
        // A finite input stream instead of waiting for the editor's stdin.
        for line in "Hello, Bevy!\nHello, Arcana!".lines() {
            app.insert_resource(InputLine(line.into()));
            app.update();
            if let Some(exit) = app.should_exit() {
                return exit;
            }
        }
        AppExit::Success
    });
}

fn headless(app: &mut App) {
    app.add_plugins(ScheduleRunnerPlugin::run_loop(Duration::ZERO))
        .add_systems(Startup, hello)
        .add_systems(
            Update,
            |mut count: Local<u32>, output: NonSend<Output>, mut exit: MessageWriter<AppExit>| {
                *count += 1;
                output.borrow_mut().push(format!("counter: {}", *count));
                if *count == 3 {
                    exit.write(AppExit::Success);
                }
            },
        );
}

struct TimedGreeting(Duration);

impl Plugin for TimedGreeting {
    fn build(&self, app: &mut App) {
        let mut timer = Timer::new(self.0, TimerMode::Repeating);
        app.add_systems(Update, move |time: Res<Time>, output: NonSend<Output>| {
            if timer.tick(time.delta()).just_finished() {
                output
                    .borrow_mut()
                    .push(format!("{}s: hello", time.elapsed_secs()));
            }
        });
    }
}

fn plugin(app: &mut App) {
    app.init_resource::<Time>()
        .add_plugins(TimedGreeting(Duration::from_secs(1)))
        .set_runner(|mut app| {
            app.finish();
            app.cleanup();
            for _ in 0..6 {
                app.world_mut()
                    .resource_mut::<Time>()
                    .advance_by(Duration::from_millis(500));
                app.update();
            }
            AppExit::Success
        });
}

struct Greetings;
struct Hello;
struct WorldGreeting;

impl PluginGroup for Greetings {
    fn build(self) -> PluginGroupBuilder {
        PluginGroupBuilder::start::<Self>()
            .add(Hello)
            .add(WorldGreeting)
    }
}

fn hello(output: NonSend<Output>) {
    output.borrow_mut().push("hello".into());
}

impl Plugin for Hello {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, hello);
    }
}

impl Plugin for WorldGreeting {
    fn build(&self, app: &mut App) {
        fn world(output: NonSend<Output>) {
            output.borrow_mut().push("world".into());
        }
        app.add_systems(Update, world.after(hello));
    }
}

fn without_winit(app: &mut App) {
    app.add_systems(Update, |mut commands: Commands| {
        commands.spawn(Camera3d::default());
    })
    .add_systems(
        PostUpdate,
        |cameras: Query<&Camera3d>, windows: Query<&Window>, output: NonSend<Output>| {
            output.borrow_mut().push(format!(
                "PostUpdate: {} Camera3d, {} windows",
                cameras.iter().count(),
                windows.iter().count()
            ));
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_apps_return_to_the_caller() {
        assert_eq!(run("empty").as_deref(), Some("App::run returned Success"));
        assert_eq!(run("hello_world").as_deref(), Some("Hello, World!"));
        assert_eq!(
            run("without_winit").as_deref(),
            Some("PostUpdate: 1 Camera3d, 0 windows")
        );
        assert_eq!(run("unknown"), None);
    }

    #[test]
    fn runners_preserve_order_and_reset_local_state() {
        assert_eq!(
            run("custom_loop").as_deref(),
            Some("You typed: Hello, Bevy!\nYou typed: Hello, Arcana!")
        );
        for _ in 0..2 {
            assert_eq!(
                run("headless").as_deref(),
                Some("hello\ncounter: 1\ncounter: 2\ncounter: 3")
            );
        }
    }

    #[test]
    fn plugins_run_at_their_configured_interval_and_order() {
        assert_eq!(
            run("plugin").as_deref(),
            Some("1s: hello\n2s: hello\n3s: hello")
        );
        assert_eq!(run("plugin_group").as_deref(), Some("hello\nworld"));
    }
}
