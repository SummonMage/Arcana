pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "framepace" => "Press 1/2/3 in the sample for 10/30/60 demo ticks per second. Compare measured intervals.",
        "low_power" => "Idle for two seconds, then move or type to wake. Space cycles sample pacing: desktop, RequestRedraw, WakeUp, game, adaptive. Redraw and wake signal the event loop while focused. Esc closes.",
        "window_fallthrough" => "Overlap the samples. Press P in either to toggle click-through, Esc to close both. Requires OS support.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
