---
configs:
  - config_name: default
    data_files:
      - split: indoor
        path: "indoor.parquet"
      - split: outdoor
        path: "outdoor.parquet"
---

# BlenderRAG Dataset

A dataset for **3D scene and object generation research**. Each sample pairs a Blender Python script that procedurally generates a 3D object with a rendered preview image and a natural-language description.

## Dataset Summary

The dataset is organized into two top-level scenes — **indoor** and **outdoor** — each containing a collection of objects. Every object is represented by three aligned modalities:

| File | Modality | Purpose |
|---|---|---|
| `code_n.py` | Python (Blender API) | Procedural script that generates the 3D object when executed in Blender |
| `image_n.png` | RGB image | Rendered snapshot of the generated object |
| `txt_n.txt` | Natural language | Textual description of the object's appearance and properties |

This triplet structure makes the dataset suitable for tasks such as text-to-3D generation, image-to-code synthesis, code-conditioned rendering, and multimodal alignment.
The dataset contains 500 objects in total, evenly split between 250 indoor and 250 outdoor items. These are organized into 50 categories, with each category featuring 10 variations that differ in style, color, lighting, and other attributes.

## Dataset Structure

```
dataset/
├── indoor/
│   ├── object_1/
│   │   ├── code_n.py
│   │   ├── image_n.png
│   │   └── txt_n.txt
│   ├── object_2/
│   │   └── ...
│   └── ...
└── outdoor/
    ├── object_1/
    │   ├── code_n.py
    │   ├── image_n.png
    │   └── txt_n.txt
    └── ...
```

Each leaf directory is a self-contained sample. The `indoor` / `outdoor` split denotes the typical environment in which the object would appear, allowing for scene-conditioned evaluation.

## Data Fields

- **`scene`** *(string)* — `"indoor"` or `"outdoor"`.
- **`name`** *(string)* — Unique identifier of the object within its scene.
- **`code`** *(string)* — Blender Python script that builds the 3D object.
- **`txt`** *(string)* — Natural-language description of the object.
- **`image`** *(image)* — Rendered preview of the generated object.

## Intended Uses
This dataset is intended for **3D and scene generation research**, including:
- Text-to-3D generation (description → Blender code → 3D object)
- Image-to-code synthesis (rendered preview → reproducible script)
- Multimodal representation learning across code, vision, and language
- Evaluating LLMs and code models on procedural 3D generation
- Scene-conditioned benchmarks via the indoor/outdoor split

## Citation

If you use this dataset, please cite:

```bibtex
@misc{rondelli2026blenderraghighfidelity3dobject,
      title={BlenderRAG: High-Fidelity 3D Object Generation via Retrieval-Augmented Code Synthesis}, 
      author={Massimo Rondelli and Francesco Pivi and Maurizio Gabbrielli},
      year={2026},
      eprint={2605.00632},
      archivePrefix={arXiv},
      primaryClass={cs.CV},
      url={https://arxiv.org/abs/2605.00632}, 
}
```