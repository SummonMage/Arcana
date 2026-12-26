// Bevy's task pools are process-global. Isolate their first initialization
// from the other examples rather than depending on the test thread order.
use bevy::app::{App, Startup, TaskPoolOptions, TaskPoolPlugin};
use bevy::tasks::{AsyncComputeTaskPool, ComputeTaskPool, IoTaskPool};

#[test]
fn thread_pool_resources() {
    let mut app = App::new();
    app.add_plugins(TaskPoolPlugin {
        task_pool_options: TaskPoolOptions::with_num_threads(4),
    });
    let (send, receive) = std::sync::mpsc::channel();
    app.add_systems(Startup, move || {
        let counts = [
            IoTaskPool::get().thread_num(),
            AsyncComputeTaskPool::get().thread_num(),
            ComputeTaskPool::get().thread_num(),
        ];
        println!("IO, async compute, compute: {counts:?}");
        send.send(counts).unwrap();
    });
    app.update();
    assert_eq!(receive.try_recv().unwrap(), [1, 1, 2]);
}
