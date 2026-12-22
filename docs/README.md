# Arcana documentation

## Previewing sky shaders in Studio

In MAGE chat, switch to **Build** mode and ask for a shader change, for example:
“Modify the sky shader to give the clouds a warm sunset rim, then show me the result.”
MAGE can read the current WGSL, edit or replace it, and take a screenshot of the live scene.

This works on the procedural sky, not on imported skyboxes or other materials. A preview
replaces the running sky only after compilation succeeds. If compilation fails, the
previous shader stays active. Ask MAGE to restore the bundled sky shader to undo the
preview. Saving the scene does not save the shader, and closing Studio discards it.

## Customizing the walking player

Add a `PlayerCustomization` component to the scene entity with `PlayerController`:

```json
{
  "kind": "PlayerCustomization",
  "data": {
    "presets": [
      {"id": "cube", "label": "Orange Cube", "visual": {"mode": "preset", "preset": "cube"}},
      {"id": "robot", "label": "Robot", "visual": {"mode": "preset", "preset": "robot"}}
    ],
    "default_preset": "robot"
  }
}
```

In standalone walking Player, press `[` or `]` to cycle through the authored appearances.
This changes the avatar without moving or resetting the controller. The scene stores the
choices and their default; a new play session starts with that default, or the first preset
if it is omitted. Each `visual` uses the same data as `PlayerVisual`, including custom
parts and preset colors. Without `PlayerCustomization`, Player uses `PlayerVisual` as usual.
