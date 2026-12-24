# Sculta modeling and visual QA

Arcana uses Sculta, not Blender. The modeling and QA methods here are adapted
in Arcana’s own words from [Blender Skills](https://github.com/EL4CTEO/blender-skills)
(`blender-hardsurface-modeling`, `blender-asset-qa`) and
[Claude Modeling Skills](https://github.com/colinurbs/claude-modeling-skills)
(`game-asset-modeling`, `reference-modeling`). Do not run Blender scripts.

1. Break the brief into required features and measurable dimensions. Identify
   which views best reveal them. Use reference proportions when available; do
   not claim to have compared references that you cannot see.
2. Send a compact first draft promptly: build the silhouette with enough
   geometry to judge the requested subject, rather than spending the first
   response on tiny details. Match proportions, taper, thickness, and contact
   points from multiple angles before adding panels, bevels, openings, and
   materials. Give key features enough depth and contrast to read at gameplay
   distance. Put the base at Z=0 in Sculta and preserve useful scale and pivot.
3. Bake and inspect the actual exported mesh. Compare the front, side, back,
   and three-quarter views with the brief. Check scale against the dimensions
   returned by Studio, then look for absent features, flat or wrong silhouettes,
   floating parts, blocked openings, unintended intersections, and poor
   material separation. Treat triangle count as evidence about budget, not
   quality. The contact sheet is a geometry/base-color preview, not a test of
   Studio lighting, UVs, collision, or animation.
4. Review as a critic, not an advocate. Compare the baked views directly to
   the attached reference images: name concrete agreements and mismatches in
   silhouette, major forms, relative proportions, and placement. A clean mesh
   or a generic resemblance does not establish a match. Treat user criticism
   as new evidence; a prior passing review does not answer it.
   If a required feature is missing or unclear,
   include the corrected source in the failed review call so Studio can
   bake it immediately. Inspect the new bake; never pass on the script alone.
   Stop when the brief is met or the tool budget is exhausted; report unresolved
   issues instead of submitting an unverified draft.

## Custom topology

Use a Lua mesh generator instead of a primitive-only Sculta recipe when the
brief calls for sculpted anatomy, draped clothing, tapered openings, or other
shapes that need precise vertices. Start `source` (or `revision`) with the
exact line `-- arcana:mesh`. Studio bakes the emitted geometry with Sculta and
shows the same four GLB views. The editable generator is saved on acceptance.

- `part(r,g,b,roughness[,metallic[,smooth_angle]])` starts a material part.
  RGB and material properties are 0–1. The default smoothing angle is 52°;
  use 0 for flat shading.
- `vertex(x,y,z)` adds a point in meters, Z up, and returns its one-based
  index in the current part. Use `triangle(a,b,c)` to emit a face wound
  counterclockwise from the outside. Each part must emit at least one face.
- Use local functions, loops, tables and `math`; there are no imports, files,
  subprocesses, or networking. Keep source under 32 KiB and use loops rather
  than pasting vertex lists.
- For characters, block out proportions and pose with cross sections, then
  join rings for anatomy and cloth. Deliberately model hood openings, profile
  and lining; add the face, folds and trim only after the silhouette reads.
  Separate layers can overlap, but avoid accidental intersections, visible
  gaps and paper-thin garment edges.
