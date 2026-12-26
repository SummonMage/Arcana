pub(super) fn starter(id: &str) -> Option<serde_json::Value> {
    let caption = match id {
        "2d_top_down_camera" => "Move with WASD or arrows • the camera follows",
        "2d_screen_shake" => "Tap Space repeatedly to build up camera shake",
        "2d_on_ui" => "A rotating sprite on a transparent camera layer above UI",
        "pan_camera_controller" => "WASD / arrows to pan • scroll or + / − to zoom",
        "custom_projection" => "Drag to orbit • arrows shift the perspective projection",
        "free_camera_controller" => {
            "Right drag or M to look • WASD fly • Q/E down/up • Shift run • scroll speed\nNumpad 1/3/7 front/right/top • Ctrl for opposite views"
        }
        "first_person_view_model" => {
            "Drag to look • Up / Down adjust world FOV, not the view model"
        }
        "pan_orbit_camera_minimal" => "Left drag to pan • right drag to orbit • scroll to zoom",
        "pan_orbit_camera_cad" => {
            "Left pan • right orbit • scroll zoom • P projection • C constrain • 1–6 views • E explode"
        }
        "pan_orbit_camera_ortho" => {
            "Orthographic • left drag to pan • right drag to orbit • scroll to scale"
        }
        _ => return None,
    };
    Some(super::lab(id, caption))
}
