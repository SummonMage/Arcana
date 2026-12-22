//! Wasmtime entry points for the shared checkpoint and many-agent rules.

use std::cell::RefCell;

use super::{workload_step, Event, Snapshot, WorkloadKind};

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[derive(serde::Deserialize)]
struct Input {
    snapshot: Snapshot,
    events: Vec<Event>,
}

// Allocate through the guest so staging cannot overlap Rust's stack or heap.
#[unsafe(no_mangle)]
extern "C" fn arcana_alloc_input(len: i64) -> i64 {
    let Ok(len) = usize::try_from(len) else {
        return 0;
    };
    INPUT.with_borrow_mut(|bytes| {
        bytes.resize(len, 0);
        bytes.as_mut_ptr() as i64
    })
}

#[unsafe(no_mangle)]
extern "C" fn arcana_step(ptr: i64, len: i64) -> i64 {
    let input = INPUT.with_borrow(|bytes| {
        if ptr == bytes.as_ptr() as i64 && len == bytes.len() as i64 {
            serde_json::from_slice::<Input>(bytes)
                .expect("host must supply the workload input envelope")
        } else {
            panic!("input pointer or length does not match allocation");
        }
    });
    let kind = match input.snapshot.context["benchmark_workload"].as_str() {
        Some("checkpoint") => WorkloadKind::Checkpoint,
        Some("many_agent") => WorkloadKind::ManyAgent,
        _ => panic!("host must select a benchmark workload"),
    };
    let commands = workload_step(kind, &input.snapshot, &input.events);
    OUTPUT.with_borrow_mut(|bytes| {
        bytes.clear();
        serde_json::to_writer(&mut *bytes, &commands).expect("commands must serialize");
        let ptr = bytes.as_ptr() as u32;
        let len = bytes.len() as u32;
        (((ptr as u64) << 32) | len as u64) as i64
    })
}
