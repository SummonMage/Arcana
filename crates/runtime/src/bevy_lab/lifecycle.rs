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
    let apps: &[fn(&mut App)] = match id {
        "hello_world" => &[hello_world],
        "custom_loop" => &[|app| custom_loop(app, "Hello, Bevy!\nexit")],
        "empty" => &[|_| {}],
        "headless" => &[headless_once, headless_loop],
        "plugin" => &[plugin],
        "plugin_group" => &[|app| {
            app.add_plugins(Greetings);
        }],
        "without_winit" => &[without_winit],
        _ => return None,
    };

    let output = Output::default();
    for configure in apps {
        let mut app = App::new();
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
    }
    Some(output.take().join("\n"))
}

fn hello_world(app: &mut App) {
    app.add_systems(Startup, |output: NonSend<Output>| {
        output.borrow_mut().push("Hello, World!".into());
    });
}

#[derive(Resource, Default)]
struct InputLine(String);

fn custom_loop(app: &mut App, input: &'static str) {
    app.init_resource::<InputLine>().add_systems(
        Update,
        (
            |line: Res<InputLine>, output: NonSend<Output>| {
                output.borrow_mut().push(format!("You typed: {}", line.0));
            },
            |line: Res<InputLine>, mut exit: MessageWriter<AppExit>| {
                if line.0 == "exit" {
                    exit.write(AppExit::Success);
                }
            },
        ),
    );
    app.set_runner(move |mut app| {
        app.finish();
        app.cleanup();
        // A finite input stream instead of waiting for the editor's stdin.
        for line in input.lines() {
            app.world_mut().resource_mut::<InputLine>().0 = line.into();
            app.update();
            if let Some(exit) = app.should_exit() {
                return exit;
            }
        }
        AppExit::Success
    });
}

fn headless_once(app: &mut App) {
    app.add_plugins(ScheduleRunnerPlugin::run_once())
        .add_systems(Update, |output: NonSend<Output>| {
            output.borrow_mut().push("hello world".into());
        });
}

fn headless_loop(app: &mut App) {
    // Sample every 60 updates like the example, without sleeping or looping forever.
    app.add_plugins(ScheduleRunnerPlugin::run_loop(Duration::ZERO))
        .add_systems(Update, counter);

    fn counter(mut count: Local<u32>, output: NonSend<Output>, mut exit: MessageWriter<AppExit>) {
        if count.is_multiple_of(60) {
            output.borrow_mut().push(format!("counter: {}", *count));
        }
        if *count == 120 {
            exit.write(AppExit::Success);
        }
        *count += 1;
    }
}

struct TimedGreeting {
    interval: Duration,
    message: &'static str,
}

#[derive(Resource)]
struct GreetingState {
    timer: Timer,
    message: &'static str,
}

impl Plugin for TimedGreeting {
    fn build(&self, app: &mut App) {
        app.insert_resource(GreetingState {
            timer: Timer::new(self.interval, TimerMode::Repeating),
            message: self.message,
        })
        .add_systems(Update, timed_greeting);
    }
}

fn timed_greeting(mut state: ResMut<GreetingState>, time: Res<Time>, output: NonSend<Output>) {
    if state.timer.tick(time.delta()).just_finished() {
        output
            .borrow_mut()
            .push(format!("{}s: {}", time.elapsed_secs(), state.message));
    }
}

fn plugin(app: &mut App) {
    app.init_resource::<Time>()
        .add_plugins(TimedGreeting {
            interval: Duration::from_secs(1),
            message: "hello",
        })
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

#[derive(Resource, Clone, Copy)]
struct Hello(&'static str);

#[derive(Resource, Clone, Copy)]
struct WorldGreeting(&'static str);

impl PluginGroup for Greetings {
    fn build(self) -> PluginGroupBuilder {
        PluginGroupBuilder::start::<Self>()
            .add(Hello("hello"))
            .add(WorldGreeting("world"))
    }
}

fn hello(message: Res<Hello>, output: NonSend<Output>) {
    output.borrow_mut().push(message.0.into());
}

impl Plugin for Hello {
    fn build(&self, app: &mut App) {
        app.insert_resource(*self).add_systems(Update, hello);
    }
}

impl Plugin for WorldGreeting {
    fn build(&self, app: &mut App) {
        fn world(message: Res<WorldGreeting>, output: NonSend<Output>) {
            output.borrow_mut().push(message.0.into());
        }
        app.insert_resource(*self)
            .add_systems(Update, world.after(hello));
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
            Some("You typed: Hello, Bevy!\nYou typed: exit")
        );
        for _ in 0..2 {
            assert_eq!(
                run("headless").as_deref(),
                Some("hello world\ncounter: 0\ncounter: 60\ncounter: 120")
            );
        }
    }

    #[test]
    fn custom_runner_stops_on_ecs_exit_or_end_of_input() {
        for (input, expected) in [
            ("one\nexit\nignored", "You typed: one\nYou typed: exit"),
            ("one\ntwo", "You typed: one\nYou typed: two"),
        ] {
            let output = Output::default();
            let mut app = App::new();
            app.insert_non_send(output.clone());
            custom_loop(&mut app, input);
            assert_eq!(app.run(), AppExit::Success);
            assert_eq!(output.take().join("\n"), expected);
        }
    }

    #[test]
    fn plugin_repeats_the_configured_message_at_its_interval() {
        assert_eq!(
            run("plugin").as_deref(),
            Some("1s: hello\n2s: hello\n3s: hello")
        );
        let output = Output::default();
        let mut app = App::new();
        app.insert_non_send(output.clone())
            .init_resource::<Time>()
            .add_plugins(TimedGreeting {
                interval: Duration::from_secs(2),
                message: "tick",
            });
        for expected in [0, 1, 1, 2] {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs(1));
            app.update();
            assert_eq!(output.borrow().len(), expected);
        }
        assert_eq!(output.take(), ["2s: tick", "4s: tick"]);
    }

    #[test]
    fn group_registers_two_independently_configurable_plugins() {
        assert_eq!(run("plugin_group").as_deref(), Some("hello\nworld"));
        let output = Output::default();
        let mut app = App::new();
        app.insert_non_send(output.clone()).add_plugins(
            Greetings
                .build()
                .set(Hello("hi"))
                .set(WorldGreeting("Bevy")),
        );
        assert!(app.is_plugin_added::<Hello>());
        assert!(app.is_plugin_added::<WorldGreeting>());
        app.update();
        assert_eq!(output.take(), ["hi", "Bevy"]);

        let mut app = App::new();
        app.insert_non_send(output.clone())
            .add_plugins(Greetings.build().disable::<WorldGreeting>());
        app.update();
        assert_eq!(output.take(), ["hello"]);
    }
}
