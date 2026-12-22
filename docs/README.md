# Arcana documentation

## Previewing sky shaders in Studio

In MAGE chat, switch to **Build** mode and ask for a shader change, for example:
“Modify the sky shader to give the clouds a warm sunset rim, then show me the result.”
MAGE can read the current WGSL, edit or replace it, and take a screenshot of the live scene.

This works on the procedural sky, not on imported skyboxes or other materials. A preview
replaces the running sky only after compilation succeeds. If compilation fails, the
previous shader stays active. Ask MAGE to restore the bundled sky shader to undo the
preview. Saving the scene does not save the shader, and closing Studio discards it.
