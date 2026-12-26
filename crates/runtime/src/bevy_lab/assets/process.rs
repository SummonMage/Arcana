//! Reprocess a local source edit without an OS watcher or external service.
use super::{Note, NoteLoader};
use bevy::{
    asset::{
        io::{
            file::{FileAssetReader, FileAssetWriter},
            AssetSourceBuilder, AssetSourceBuilders, AssetSourceEvent, AssetSourceId, AssetWatcher,
            Writer,
        },
        processor::{
            AssetProcessor, FileTransactionLogFactory, LoadTransformAndSave, ProcessorState,
        },
        saver::{AssetSaver, SavedAsset},
        transformer::{AssetTransformer, TransformedAsset},
        uuid::Uuid,
        AssetPath, AsyncWriteExt,
    },
    ecs::system::RunSystemOnce,
    prelude::*,
    tasks::{block_on, IoTaskPool},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct Workspace(PathBuf);

impl Workspace {
    fn create() -> io::Result<Self> {
        let root = std::path::absolute(std::env::temp_dir())?
            .join(format!("arcana-processor-{}", Uuid::new_v4()));
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&root)?;
        let workspace = Self(root);
        fs::create_dir(workspace.0.join("source"))?;
        fs::create_dir(workspace.0.join("processed"))?;
        Ok(workspace)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(TypePath)]
struct Double;

impl AssetTransformer for Double {
    type AssetInput = Note;
    type AssetOutput = Note;
    type Settings = ();
    type Error = io::Error;

    async fn transform(
        &self,
        mut note: TransformedAsset<Note>,
        _: &(),
    ) -> io::Result<TransformedAsset<Note>> {
        (*note).value *= 2;
        Ok(note)
    }
}

#[derive(TypePath)]
struct SaveNote;

impl AssetSaver for SaveNote {
    type Asset = Note;
    type Settings = ();
    type OutputLoader = NoteLoader;
    type Error = io::Error;

    async fn save(
        &self,
        writer: &mut Writer,
        asset: SavedAsset<'_, '_, Note>,
        _: &(),
        _: AssetPath<'_>,
    ) -> io::Result<()> {
        let text = ron::to_string(asset.get()).map_err(io::Error::other)?;
        writer.write_all(text.as_bytes()).await
    }
}

type ProcessNote = LoadTransformAndSave<NoteLoader, Double, SaveNote>;

struct ManualWatcher;
impl AssetWatcher for ManualWatcher {}

fn write_note(path: &Path, value: u32) -> io::Result<()> {
    let text = ron::to_string(&Note { value }).map_err(io::Error::other)?;
    fs::write(path, text)
}

fn read_processed(processor: &AssetProcessor, path: &Path, old: Option<u32>) -> io::Result<u32> {
    let start = Instant::now();
    loop {
        // Finished can still refer to the first scan until Bevy receives the edit.
        if let Some(note) = fs::read(path)
            .ok()
            .and_then(|bytes| ron::de::from_bytes::<Note>(&bytes).ok())
        {
            if Some(note.value) != old
                && block_on(processor.get_state()) == ProcessorState::Finished
            {
                return Ok(note.value);
            }
        }
        if start.elapsed() > Duration::from_secs(2) {
            return Err(io::Error::other("asset processing timed out"));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn demo() -> io::Result<String> {
    IoTaskPool::try_get().ok_or_else(|| io::Error::other("Bevy IO pool not initialized"))?;
    let workspace = Workspace::create()?;
    let source = workspace.0.join("source");
    let output = workspace.0.join("processed");
    let source_path = source.join("a.note");
    let output_path = output.join("a.note");
    write_note(&source_path, 7)?;

    // Keep the event sender here, not in the processor: dropping it ends Bevy's listener.
    let (send, receive) = std::sync::mpsc::channel();
    let input = source.clone();
    let processed = output.clone();
    let files = AssetSourceBuilder::new(move || Box::new(FileAssetReader::new(&input)))
        .with_writer(move |_| Some(Box::new(FileAssetWriter::new(&source, false))))
        .with_watcher(move |events| {
            send.send(events).ok()?;
            Some(Box::new(ManualWatcher))
        })
        .with_processed_reader(move || Box::new(FileAssetReader::new(&processed)))
        .with_processed_writer(move |_| Some(Box::new(FileAssetWriter::new(&output, false))));
    let mut sources = AssetSourceBuilders::default();
    sources.insert(AssetSourceId::Default, files);
    let (processor, _) = AssetProcessor::new(&mut sources, false);
    let events = receive.try_recv().map_err(io::Error::other)?;
    let mut world = World::new();
    super::register::<Note>(&mut world, processor.server());
    processor.server().register_loader(NoteLoader);
    processor.register_processor(ProcessNote::new(Double, SaveNote));
    processor.set_default_processor::<ProcessNote>("note");
    // The default transaction log is relative to the host game's asset root.
    processor
        .data()
        .set_log_factory(Box::new(FileTransactionLogFactory {
            file_path: workspace.0.join("log"),
        }))
        .map_err(io::Error::other)?;
    world.insert_resource(processor.clone());
    world
        .run_system_once(AssetProcessor::start)
        .map_err(|error| io::Error::other(error.to_string()))?;

    let before = read_processed(&processor, &output_path, None)?;
    write_note(&source_path, 11)?;
    events
        .try_send(AssetSourceEvent::ModifiedAsset("a.note".into()))
        .map_err(io::Error::other)?;
    let after = read_processed(&processor, &output_path, Some(before))?;
    if (before, after) != (14, 22) {
        return Err(io::Error::other(format!(
            "unexpected processed values {before} → {after}"
        )));
    }
    Ok(format!(
        "a.note · source 7 → 11 · processed {before} → {after}"
    ))
}

pub(crate) fn run(id: &str) -> Option<String> {
    (id == "asset_processing").then(|| demo().unwrap_or_else(|error| format!("Asset lab: {error}")))
}

#[test]
fn edited_source_regenerates_the_processed_note() {
    IoTaskPool::get_or_init(bevy::tasks::TaskPool::new);
    assert_eq!(run("asset_loading"), None);
    assert_eq!(
        run("asset_processing").as_deref(),
        Some("a.note · source 7 → 11 · processed 14 → 22")
    );
}
