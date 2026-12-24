# Violet Mage

A static, stylized character rebuilt from the supplied reference. This is
the complete character, including the face, hairstyle, layered coat, boots,
potions, and crystal staff. No Blender or third-party Python modules are needed.

From the repository root, build into a fresh directory:

```sh
out=$(mktemp -d)
cp examples/sculta/violet-mage/*.py "$out"
cd "$out"
python3 -B generate.py
sculta eval --scene --no-strict --json --out violet-mage.glb model.sculta > report.json
sculta render --scene --no-strict --view iso --size 960 --out preview.png model.sculta
```

The Python files are the editable source: `head.py` owns the head, hair, and hood;
`garment.py` owns the cloth; `accessories.py` owns the boots, hands, and props.
`generate.py` writes `model.sculta` with the part and material bindings. Sculta
exports the roughly one-unit-tall GLB. It is static; it has no rig or animations.

Use `--no-strict` for this visual asset: it uses overlapping layers and a
multi-material crystal shell, not a single watertight solid for fabrication.
