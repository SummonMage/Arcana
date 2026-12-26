//! Interactive asset demos and isolated, file-backed custom loaders.
pub(super) mod alter;
pub(super) mod compound;
pub(super) mod geometry;
pub(super) mod loading;
mod process;
pub(super) mod reload;
pub(super) mod sampling;
pub(super) mod saving;
pub(super) mod sources;

use bevy::{
    asset::{
        handle_internal_asset_events,
        io::{
            file::FileAssetReader, AssetSourceBuilder, AssetSourceBuilders, AssetSourceId, Reader,
        },
        uuid::Uuid,
        AssetLoadFailedEvent, AssetLoader, AssetMetaCheck, AssetServerMode, LoadContext,
        UnapprovedPathMode, UntypedAssetLoadFailedEvent,
    },
    prelude::*,
    tasks::IoTaskPool,
};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) fn run(id: &str) -> Option<String> {
    let result = match id {
        "asset_processing" => return process::run(id),
        "custom_asset_loader" => custom_asset_loader("(value: 42)"),
        _ => return None,
    };
    Some(result.unwrap_or_else(|error| format!("Asset lab: {error}")))
}

type Result<T> = std::result::Result<T, String>;

fn debug(error: impl std::fmt::Debug) -> String {
    format!("{error:?}")
}

fn register<A: Asset>(world: &mut World, server: &AssetServer) {
    let assets = Assets::<A>::default();
    server.register_asset(&assets);
    world.insert_resource(assets);
    world.init_resource::<Messages<AssetEvent<A>>>();
    world.init_resource::<Messages<AssetLoadFailedEvent<A>>>();
}

#[derive(Asset, TypePath, serde::Deserialize)]
struct Label {
    text: String,
    color: [u8; 3],
}

#[derive(Asset, TypePath, serde::Serialize, serde::Deserialize)]
struct Note {
    value: u32,
}

#[derive(Asset, TypePath)]
struct Blob(Vec<u8>);

async fn read_bytes(reader: &mut dyn Reader) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).await?;
    Ok(bytes)
}

#[derive(TypePath)]
struct LabelLoader;

impl AssetLoader for LabelLoader {
    type Asset = Label;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> io::Result<Label> {
        ron::de::from_bytes(&read_bytes(reader).await?).map_err(io::Error::other)
    }

    fn extensions(&self) -> &[&str] {
        &["ron"]
    }
}

#[derive(TypePath)]
struct NoteLoader;

impl AssetLoader for NoteLoader {
    type Asset = Note;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> io::Result<Note> {
        ron::de::from_bytes(&read_bytes(reader).await?).map_err(io::Error::other)
    }

    fn extensions(&self) -> &[&str] {
        &["note", "custom"]
    }
}

#[derive(TypePath)]
struct BlobLoader;

impl AssetLoader for BlobLoader {
    type Asset = Blob;
    type Settings = ();
    type Error = io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> io::Result<Blob> {
        Ok(Blob(read_bytes(reader).await?))
    }
}

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

// Keep files and loader registrations independent of the host game's asset root.
fn fixture(extension: &str, contents: &str) -> Result<(Fixture, World, String)> {
    IoTaskPool::try_get().ok_or("Bevy IO pool not initialized")?;
    let root = std::path::absolute(std::env::temp_dir()).map_err(debug)?;
    let name = format!("arcana-{}.{extension}", Uuid::new_v4());
    let path = root.join(&name);
    let mut file = fs::File::create_new(&path).map_err(debug)?;
    let fixture = Fixture(path);
    file.write_all(contents.as_bytes()).map_err(debug)?;
    drop(file);

    let mut sources = AssetSourceBuilders::default();
    sources.insert(
        AssetSourceId::Default,
        AssetSourceBuilder::new(move || Box::new(FileAssetReader::new(&root))),
    );
    let server = AssetServer::new_with_meta_check(
        Arc::new(sources.build_sources(false, false)),
        AssetServerMode::Unprocessed,
        AssetMetaCheck::Never,
        false,
        UnapprovedPathMode::Forbid,
    );
    let mut world = World::new();
    world.init_resource::<Messages<UntypedAssetLoadFailedEvent>>();
    register::<Label>(&mut world, &server);
    register::<Note>(&mut world, &server);
    register::<Blob>(&mut world, &server);
    server.register_loader(LabelLoader);
    server.register_loader(NoteLoader);
    server.register_loader(BlobLoader);
    world.insert_resource(server);
    Ok((fixture, world, name))
}

fn loaded<A: Asset>(world: &mut World, handle: &Handle<A>) -> Result<A> {
    let start = Instant::now();
    loop {
        handle_internal_asset_events(world);
        if let Some(asset) = world.resource_mut::<Assets<A>>().remove(handle) {
            return Ok(asset);
        }
        if let Some(failed) = world
            .resource_mut::<Messages<UntypedAssetLoadFailedEvent>>()
            .drain()
            .next()
        {
            return Err(debug(failed.error));
        }
        if start.elapsed() > Duration::from_millis(100) {
            return Err("custom asset loading timed out".into());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn custom_asset(contents: &str) -> Result<Label> {
    let (_fixture, mut world, name) = fixture("ron", contents)?;
    let label = world.resource::<AssetServer>().load::<Label>(name);
    loaded(&mut world, &label)
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "custom_asset" {
        return false;
    }
    let label = custom_asset(r#"(text: "Hello World!", color: (50,168,82))"#)
        .unwrap_or_else(|error| Label { text: error, color: [255, 90, 90] });
    let [r, g, b] = label.color;
    commands.spawn((
        ChildOf(root),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            top: percent(45),
            justify_content: JustifyContent::Center,
            ..default()
        },
        children![(
            Text::new(label.text),
            TextColor(Color::srgb_u8(r, g, b)),
            TextFont::from_font_size(36.),
        )],
    ));
    true
}

fn custom_asset_loader(contents: &str) -> Result<String> {
    let (_fixture, mut world, name) = fixture("custom", contents)?;
    let server = world.resource::<AssetServer>();
    let note = server.load::<Note>(name.clone());
    let blob = server.load::<Blob>(name);
    let value = loaded(&mut world, &note)?.value;
    let bytes = loaded(&mut world, &blob)?.0;
    Ok(format!(
        "Note.value = {value} · Blob ({} bytes): {bytes:?}",
        bytes.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ron_label_shows_the_loaded_text() {
        IoTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let mut world = World::new();
        let root = world.spawn_empty().id();
        assert!(spawn("custom_asset", root, &mut world.commands()));
        world.flush();
        let (text, color) = world.query::<(&Text, &TextColor)>().single(&world).unwrap();
        assert_eq!(text.0, "Hello World!");
        assert_eq!(color.0, Color::srgb_u8(50, 168, 82));
        let label = custom_asset(r#"(text: "Another label", color: (1,2,3))"#).unwrap();
        assert_eq!(label.text, "Another label");
        assert_eq!(label.color, [1, 2, 3]);
        assert!(custom_asset("(value: 17)").is_err());
    }

    #[test]
    fn custom_file_loads_as_both_note_and_blob() {
        IoTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let output = run("custom_asset_loader").unwrap();
        assert!(output.contains("Note.value = 42"), "{output}");
        assert!(
            output.contains(&format!("{:?}", b"(value: 42)")),
            "{output}"
        );
        let other = custom_asset_loader("(value:7)").unwrap();
        assert!(other.contains("Note.value = 7"), "{other}");
        assert!(other.contains(&format!("{:?}", b"(value:7)")), "{other}");
    }
}
