pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "audio" => "Space: play a short test tone. Check your output device.",
        "audio_control" => "Space: play / pause | M: mute | Hold − / = or tap Down / Up: volume | Speed varies over time",
        "decodable" => "Space: play a sine wave from a custom Bevy decoder.",
        "soundtrack" => "Space: switch scenes and crossfade short wind and rain effects.",
        "spatial_audio_2d" => "Space: play | F: freeze emitter | Left / Right: move blue listener",
        "spatial_audio_3d" => "Space: play | F: freeze emitter | Arrows: move | Q / E: height",
        "pitch" => "Up / Down: change frequency | Space: play one tone",
        "play_sound_effect" => "Space: trigger a fresh noise burst on each press.",
        _ => return None,
    };
    Some(super::lab(id, caption))
}
