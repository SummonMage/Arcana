# BlenderRAG dataset snapshot

- Source: [MaxRondelli/BlenderRAG on Hugging Face][source]
- Revision: `aab8af100d26a2f05c226c792d18667fe74b7b5a`
- Dataset authors: Massimo Rondelli, Francesco Pivi, and Maurizio Gabbrielli
- Paper: [BlenderRAG: High-Fidelity 3D Object Generation via Retrieval-Augmented Code Synthesis][paper]

`dataset/` is an unmodified copy of the pinned dataset tree, including the
upstream README, both Parquet files, and the 500 script, preview, and caption
triplets. The Python files are data from upstream; Arcana does not run them
or depend on Python or Blender. Studio's native retrieval is unchanged.

The pinned upstream tree has no license grant. This local copy is not licensed
by Arcana and should not be published or included in release artifacts unless
redistribution rights are established.

[source]: https://huggingface.co/datasets/MaxRondelli/BlenderRAG/tree/aab8af100d26a2f05c226c792d18667fe74b7b5a
[paper]: https://arxiv.org/abs/2605.00632
