//! Direct image-to-mesh generation. This route never starts a Mage turn.

use super::{reference_images::ReferenceImage, CameraRequest, Editor};
use arcana_mage_bridge::{Change, ChangeProposal};
use arcana_project::{Component, ContentModel, Entity as SceneEntity, EntityId};
use arcana_studio::{
    edit_history::EditSource,
    session::{GeneratedModels, SeedMesh, StudioSession},
};
use bevy::prelude::*;
use std::{
    path::Path,
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc, Mutex,
    },
};

const SOURCE: &str = "-- arcana:mesh\npart(0.55,0.55,0.55,0.8)\nseed_part(1,1,1,0,0,0)";
type Model = (ChangeProposal, GeneratedModels);

enum Event {
    Progress(String),
    Finished(Result<Model, String>),
}

pub(super) struct Job {
    events: Mutex<Receiver<Event>>,
    pub(super) stage: String,
}

pub(super) fn selected_reference(editor: &Editor) -> Option<&ReferenceImage> {
    editor.references.get(editor.hunyuan_reference_index)
}

pub(super) fn start(editor: &mut Editor, session: &StudioSession) -> Result<(), String> {
    if editor.hunyuan_job.is_some() || editor.author_job.is_some() {
        return Err("Wait for the current job or cancel it first.".into());
    }
    if editor.pending.is_some() {
        return Err("Apply or discard the current proposal before generating.".into());
    }
    if session.scene().is_none() {
        return Err("Open a scene before generating a Hunyuan mesh.".into());
    }
    if session.project_root().is_none() {
        return Err("Save the project before generating a Hunyuan mesh.".into());
    }
    if editor.reference_job.is_some() {
        return Err("Wait for the reference images to load.".into());
    }
    let image = selected_reference(editor)
        .ok_or("Attach a reference image to generate with Hunyuan.")?
        .clone();
    let stage = format!("Starting local Hunyuan with {}…", image.name);
    let model_dir = crate::hunyuan_model::directory();
    let revision = session.revision();
    let id = format!("hunyuan-{:016x}", rand::random::<u64>());
    let (send, events) = mpsc::channel();
    std::thread::Builder::new()
        .name("studio-hunyuan".into())
        .spawn(move || {
            let result = generate(&model_dir, &image, id, revision, |stage| {
                send.send(Event::Progress(stage.into()))?;
                Ok(())
            });
            let _ = send.send(Event::Finished(result));
        })
        .map_err(|error| format!("Could not start Hunyuan: {error}"))?;
    editor.reference_error = None;
    editor.hunyuan_job = Some(Job {
        events: Mutex::new(events),
        stage,
    });
    Ok(())
}

fn generate(
    model_dir: &Path,
    image: &ReferenceImage,
    id: String,
    revision: u64,
    progress: impl FnMut(&str) -> anyhow::Result<()>,
) -> Result<Model, String> {
    if !crate::hunyuan_model::is_installed(model_dir) {
        return Err(format!(
            "Hunyuan is not installed at {}. Install the checkpoint before generating.",
            model_dir.display()
        ));
    }
    let tmp = tempfile::tempdir().map_err(|error| error.to_string())?;
    let reference = image.write_to(tmp.path(), 1)?;
    let mesh = crate::hunyuan_pipeline::generate(model_dir, &reference, progress)
        .map_err(|error| format!("Hunyuan generation failed: {error:#}"))?;
    let seed = SeedMesh::new(mesh.positions, mesh.indices).map_err(|error| error.to_string())?;
    let source = SOURCE.to_owned();
    let models = GeneratedModels::bake_seeded_candidate(id.clone(), source.clone(), Arc::new(seed))
        .map_err(|error| error.to_string())?;
    let proposal = ChangeProposal {
        id: format!("generate-{id}"),
        base_revision: revision,
        changes: vec![Change::GenerateModel {
            asset_id: id,
            source,
        }],
    };
    Ok((proposal, models))
}

pub(super) fn poll(mut editor: ResMut<Editor>, mut session: ResMut<StudioSession>) {
    let Some(job) = &mut editor.hunyuan_job else {
        return;
    };
    let result = loop {
        match job.events.get_mut().unwrap().try_recv() {
            Ok(Event::Progress(stage)) => job.stage = stage,
            Ok(Event::Finished(result)) => break result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                break Err("Hunyuan worker stopped unexpectedly.".into())
            }
        }
    };
    editor.hunyuan_job = None;
    if let Err(error) = result.and_then(|model| place(&mut editor, &mut session, model)) {
        editor.reference_error = Some(error);
    }
}

fn place(
    editor: &mut Editor,
    session: &mut StudioSession,
    (mut proposal, models): Model,
) -> Result<(), String> {
    if proposal.base_revision != session.revision() || editor.pending.is_some() {
        return Err("The scene or proposal changed during generation. Run Hunyuan again.".into());
    }
    let [Change::GenerateModel { asset_id, .. }] = proposal.changes.as_slice() else {
        return Err("Expected one generated Hunyuan mesh.".into());
    };
    let id = EntityId(asset_id.clone());
    // The baked mesh is bottom-aligned. Place it off the origin (the default
    // player spawn), at ground height if the scene has terrain there.
    let (x, z) = (2.0, 0.0);
    let y = session
        .terrain_heightfield()
        .map_err(|error| format!("Could not place Hunyuan mesh: {error}"))?
        .and_then(|(reference, ground)| {
            ground
                .ground_height(x - reference.origin[0], z - reference.origin[2])
                .map(|y| y + reference.origin[1])
        })
        .unwrap_or(0.0);
    proposal.changes.push(Change::AddEntity {
        entity: SceneEntity {
            id: id.clone(),
            prefab: None,
            components: vec![
                Component {
                    kind: "Transform".into(),
                    data: serde_json::json!({ "translation": [x, y, z] }),
                },
                Component {
                    kind: ContentModel::KIND.into(),
                    data: serde_json::json!({ "asset_id": asset_id }),
                },
            ],
        },
    });
    session
        .apply_reviewed_models(proposal, EditSource::Generated, None, models)
        .map_err(|error| format!("Could not place Hunyuan mesh: {error}"))?;
    editor.selected = Some(id);
    editor.camera_request = Some(CameraRequest::Frame);
    editor.status = "Local Hunyuan mesh added to the scene.".into();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference() -> ReferenceImage {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reference.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([128, 128, 128, 255]))
            .save(&path)
            .unwrap();
        ReferenceImage::load(&path).unwrap()
    }

    #[test]
    fn missing_checkpoint_returns_an_error_not_a_replacement_model() {
        let dir = tempfile::tempdir().unwrap();
        let result = generate(dir.path(), &reference(), "test".into(), 0, |_| {
            panic!("missing checkpoint should stop before inference")
        });
        assert!(matches!(result, Err(error) if error.contains("not installed")));
    }

    #[test]
    #[ignore = "requires the Hunyuan checkpoint, a GPU ONNX Runtime and a reference image"]
    fn hunyuan_button_places_generated_mesh_with_four_attached_views() {
        use super::super::{
            button_actions, chat, project_lifecycle, settings, untitled, Action, DockLayout,
        };
        use bevy::window::PrimaryWindow;
        use std::time::{Duration, Instant};

        let reference = std::env::var_os("ARCANA_HUNYUAN_SMOKE_IMAGE").unwrap();
        let reference = ReferenceImage::load(Path::new(&reference)).unwrap();
        let selected_name = reference.name.clone();
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let mut session = untitled();
        session.save_new_project(&project).unwrap();
        let before = session.scene().unwrap().clone();
        let mut app = App::new();
        app.insert_resource(Editor {
            chat_open: true,
            references: vec![
                self::reference(),
                reference,
                self::reference(),
                self::reference(),
            ],
            ..Default::default()
        })
        .insert_resource(session)
        .init_resource::<Assets<Font>>()
        .init_resource::<DockLayout>()
        .init_resource::<settings::SettingsView>()
        .init_resource::<project_lifecycle::FileMenu>()
        .add_message::<project_lifecycle::Command>()
        .add_systems(
            Startup,
            (
                chat::load_style,
                |mut commands: Commands, style: Res<chat::Style>| {
                    commands
                        .spawn(Node::default())
                        .with_children(|root| chat::build(root, &style, true));
                },
            )
                .chain(),
        )
        .add_systems(
            Update,
            (button_actions, chat::sync_references, poll).chain(),
        );
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.update();
        fn press(app: &mut App, action: fn(&Action) -> bool) {
            let world = app.world_mut();
            let button = world
                .query::<(Entity, &Action)>()
                .iter(world)
                .find_map(|(entity, candidate)| action(candidate).then_some(entity))
                .expect("button missing from chat UI");
            world.entity_mut(button).insert(Interaction::Pressed);
            app.update();
        }
        press(&mut app, |action| {
            matches!(action, Action::NextHunyuanReference)
        });
        let world = app.world_mut();
        let readout = world
            .query_filtered::<&Text, With<chat::HunyuanReferenceReadout>>()
            .single(world)
            .unwrap();
        assert_eq!(
            readout.0,
            format!("Using {selected_name} only · Adds to scene · No chat model")
        );
        press(&mut app, |action| matches!(action, Action::GenerateHunyuan));
        let editor = app.world().resource::<Editor>();
        assert!(editor.hunyuan_job.is_some(), "{:?}", editor.reference_error);
        let deadline = Instant::now() + Duration::from_secs(120);
        while app.world().resource::<Editor>().hunyuan_job.is_some() {
            assert!(Instant::now() < deadline, "Hunyuan worker timed out");
            app.update();
            std::thread::sleep(Duration::from_millis(25));
        }
        let world = app.world_mut();
        let editor = world.remove_resource::<Editor>().unwrap();
        let mut session = world.remove_resource::<StudioSession>().unwrap();
        assert!(editor.author_job.is_none() && editor.chat_history.turns().is_empty());
        assert!(
            editor.pending.is_none(),
            "the button must place without Apply"
        );
        let placed = editor
            .selected
            .as_ref()
            .unwrap_or_else(|| panic!("{:?}", editor.reference_error));
        assert!(matches!(editor.camera_request, Some(CameraRequest::Frame)));
        let scene = session.scene().unwrap();
        let [added] = scene
            .entities
            .strip_prefix(before.entities.as_slice())
            .unwrap()
        else {
            panic!("expected one new entity, leaving the previous entities untouched");
        };
        assert_eq!(&added.id, placed);
        let asset_id = ContentModel::from_entity(added).unwrap().asset_id;
        assert!(asset_id.starts_with("hunyuan-"));
        assert_eq!(asset_id, placed.0);
        let bytes = session.content_model_bytes(&asset_id).unwrap();
        assert!(bytes.starts_with(b"glTF"));
        let seed_path = project.join(format!("assets/content/{asset_id}.seed.obj"));
        let obj = std::fs::read_to_string(seed_path)
            .unwrap_or_else(|error| panic!("{error}: {}", editor.status));
        let mut edges = std::collections::HashMap::new();
        let mut faces = 0;
        for face in obj.lines().filter_map(|line| line.strip_prefix("f ")) {
            let vertices: Vec<_> = face.split_whitespace().collect();
            let &[a, b, c] = vertices.as_slice() else {
                panic!("expected a triangle");
            };
            faces += 1;
            for (a, b) in [(a, b), (b, c), (c, a)] {
                let count = edges.entry((a.min(b), a.max(b))).or_insert([0, 0]);
                count[usize::from(a > b)] += 1;
            }
        }
        assert!(faces > 100);
        assert!(edges.values().all(|count| *count == [1, 1]));
        session.undo().unwrap().unwrap();
        assert_eq!(session.scene().unwrap(), &before);
        session.redo().unwrap().unwrap();
        session.save().unwrap();
        assert_eq!(
            arcana_project::load_project(&project).unwrap().scene,
            *session.scene().unwrap()
        );
    }
}
