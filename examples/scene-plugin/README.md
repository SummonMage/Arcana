# Edit a walkable scene with MAGE

From the Arcana root, using a GUI-enabled Mage build that provides `mage settings`
and `mage selection`:

```sh
demo=$(mktemp -d /tmp/arcana-plugin.XXXXXX)
cp -R examples/scene-plugin/project "$demo/project"
export ARCANA_MAGE_BIN="$PWD/../mage/target/debug/mage" # omit if mage is on PATH
nix-shell --run "cargo run --locked --offline -p arcana-studio -- --window '$demo/project'"
```

Open **Settings** in the Studio title bar to choose the default agent, reasoning
effort, and model. The **Providers** section uses the same settings and ChatGPT
accounts as Mage itself. Changes apply to new chat turns.

The scene starts with a floor, a player cube, and a blue sky with clouds. Use **WASD** to move,
hold **right mouse** to orbit, scroll to zoom, and press **R** to return to the start. **F2**
switches to the editor camera and back. Rebind these inputs under **Settings → Input** or
change mouse capture, wheel zoom, and panel behavior under **Settings → Controls**.
Click the **Inspector** button to show the Inspector. Press **Ctrl+Space** or click the
chat icon at bottom left to reopen MAGE after clicking away.
Without a project path, `arcana-studio --window` opens an untitled copy of this starter.

Use **MAGE** chat to control the clouds. Ask for **Layered** clouds or **Volumetric** 3D clouds
you can fly through, in **Classic**, **Cumulus**, **Stratus**, **Cirrus**, or **Storm** shapes.
You can ask for changes to coverage, size, altitude, softness, stretch, angle, detail, billow,
pattern seed, opacity, tint, wind, and shape-change speed. Thickness and shading apply only in
Volumetric mode. Ask MAGE to freeze the animation or hide the clouds without losing your
settings. Save the scene to see the same sky in Player.

The starter uses a sparse, soft volumetric cumulus baseline. The bundled shader takes finer
samples through distant clouds to suppress horizontal bands near the horizon. Ask MAGE for
a horizon screenshot to inspect this; a vertical sky shot can miss the artifact.

In **Build** mode, you can ask MAGE to add a water surface, smoke or fire emitter, sun
shafts, or distance fog, then preview an edit to its WGSL. For example: “Add two water surfaces named Pond
and Ocean, make the Pond shader reflect a warmer color, and show me the Pond.” Shader
edits target one effect at a time, so the Ocean still uses its own shader. In **Plan**
mode, MAGE can inspect shader source but cannot apply changes.

The sun-shaft shader samples toward the on-screen sun using scene depth, so foreground
objects can interrupt the shafts. This uses the same general technique as the Battlefield
reference. It is a screen-space effect, not a volumetric lighting simulation.
Distance fog blends over geometry based on camera distance without tinting the sky.

Live WGSL previews are session-only. A rejected shader leaves the last working shader
active. Ask MAGE to reset the effect’s shader to restore the bundled version. Saving the
scene saves the effect and its authored settings, not the live WGSL override.

In scene JSON, `"clouds": true` still selects classic layered clouds. An object like
`"clouds": {"mode":"volumetric","preset":"cirrus","thickness":0.35}` uses the cirrus defaults
with a custom thickness. In volumetric mode one altitude/thickness unit is 100 world units.
Clouds render as part of the sky: they don't fog or cast shadows on scene geometry.

Try asking in the **MAGE** scene chat:

> Give me tall, puffy 3D cumulus clouds with a warm tint and slow westward drift.

Press **Enter** or click **Send**. MAGE applies scene edits live; click **Save** to keep them
in the project. You can also ask MAGE to resize the floor or change the cube's size or speed.

You can also ask questions without proposing edits. The chat uses Mage's configured theme and font
on startup. Like Mage, it honors `MAGE_THEME` and `MAGE_FONT`.

Close Studio and play the saved scene:

```sh
nix-shell --run "cargo run --locked --offline -p arcana-player -- '$demo/project' --window"
```

Move the cube with **WASD** and reset with **R**. Walk off the edge to see the floor stop
supporting the player.

This example uses data-only `WalkablePlatform`, `PlayerController`, and `SkyEnvironment`
components. Studio validates MAGE's changes, and Player loads the saved scene data.
Studio does not run code from MAGE.
