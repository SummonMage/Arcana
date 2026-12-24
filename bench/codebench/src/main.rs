mod dataset;
mod geometry;

use anyhow::{bail, Result};
use std::path::Path;

// Keep this usage text in sync with the named commands in the README.
const USAGE: &str = "\
Usage:
  arcana-codebench import <hf|dataset-root> <studio-root> <Instance_NNN>...
  arcana-codebench tasks <hf|dataset-root> <new-output> <text|image|all> <Category_seed0>...
  arcana-codebench references <hf|dataset-root> <new-output> <Category_seed0>...
  arcana-codebench score <tasks.json> <candidate-dir> [reference-dir]

Use 'hf' for the pinned public dataset or a checkout with the same directory layout.
One to sixteen explicit, case-sensitive IDs are required for import/tasks/references.
Score writes JSON to stdout; candidates and optional references are named <Category_seed0>.glb.";

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => bail!("{USAGE}"),
        [help] if help == "--help" || help == "-h" => println!("{USAGE}"),
        [verb, source, output, ids @ ..] if verb == "import" => {
            dataset::import(source, Path::new(output), ids)?;
        }
        [verb, source, output, track, ids @ ..] if verb == "tasks" => {
            dataset::tasks(source, Path::new(output), track, ids)?;
        }
        [verb, source, output, ids @ ..] if verb == "references" => {
            dataset::references(source, Path::new(output), ids)?;
        }
        [verb, tasks, candidates] if verb == "score" => {
            geometry::report(Path::new(tasks), Path::new(candidates), None)?;
        }
        [verb, tasks, candidates, references] if verb == "score" => {
            geometry::report(
                Path::new(tasks),
                Path::new(candidates),
                Some(Path::new(references)),
            )?;
        }
        _ => bail!("{USAGE}"),
    }
    Ok(())
}
