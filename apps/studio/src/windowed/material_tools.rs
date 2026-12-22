//! Instance-scoped live shader editing for the game preview.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use arcana_project::{EntityId, MaterialId, MaterialKind, Scene, SunShafts};
use arcana_runtime::{
    materials::{ActiveSceneMaterials, LiveMaterialShaders},
    sun_shafts::LiveSunShaftsShader,
};
use bevy::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};

use super::author::Event;
use super::StudioSession;

const TIMEOUT: Duration = Duration::from_secs(15);
const SOURCE_LIMIT: usize = 64 * 1024;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    pub(super) entity: EntityId,
    pub(super) kind: MaterialKind,
}

impl Target {
    pub(super) fn id(&self) -> MaterialId {
        MaterialId {
            entity: self.entity.clone(),
            kind: self.kind,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Action {
    List,
    Read {
        target: Target,
    },
    Apply {
        target: Target,
        wgsl: String,
    },
    Edit {
        target: Target,
        find: String,
        replace: String,
    },
    Reset {
        target: Target,
    },
}

pub(super) enum Change {
    Apply(String),
    Edit { find: String, replace: String },
    Reset,
}

pub(super) enum Request {
    Read(mpsc::Sender<Result<String, String>>),
    Write {
        change: Change,
        reply: mpsc::Sender<Result<(), String>>,
    },
}

fn targets(scene: &Scene) -> Vec<MaterialId> {
    let active = ActiveSceneMaterials::from_scene(scene);
    let mut ids = active.ids().cloned().collect::<Vec<_>>();
    if let Some((entity, _)) = arcana_project::Fog::from_scene(scene) {
        ids.push(MaterialId {
            entity,
            kind: MaterialKind::Fog,
        });
    }
    if let Some((entity, _)) = SunShafts::from_scene(scene) {
        ids.push(MaterialId {
            entity,
            kind: MaterialKind::SunShafts,
        });
    }
    ids.sort_by(|a, b| (&a.entity.0, a.kind.as_str()).cmp(&(&b.entity.0, b.kind.as_str())));
    ids
}

pub(super) fn run(
    action: Action,
    scene: &Scene,
    revision: u64,
    events: &mpsc::Sender<Event>,
    plan_mode: bool,
) -> Result<(Value, String), String> {
    let (target, change) = match action {
        Action::List => {
            let targets = targets(scene);
            let count = targets.len();
            let materials = targets
                .into_iter()
                .map(|id| json!({"entity": id.entity.0, "kind": id.kind.as_str()}))
                .collect::<Vec<_>>();
            return Ok((
                json!({"materials": materials}),
                format!("{count} live targets"),
            ));
        }
        Action::Read { target } => (target, None),
        Action::Apply { target, wgsl } => (target, Some(Change::Apply(wgsl))),
        Action::Edit {
            target,
            find,
            replace,
        } => (target, Some(Change::Edit { find, replace })),
        Action::Reset { target } => (target, Some(Change::Reset)),
    };
    if change.is_some() && plan_mode {
        return Err("Plan mode can list or read live material shaders, not change them.".into());
    }
    let id = target.id();
    if !targets(scene).contains(&id) {
        return Err(format!(
            "No {} material on {}; list materials for the current scene first.",
            id.kind.as_str(),
            id.entity.0
        ));
    }
    let target = json!({"entity": id.entity.0, "kind": id.kind.as_str()});
    let deadline = Instant::now() + TIMEOUT;
    let send = |request| {
        events
            .send(Event::MaterialShader {
                revision,
                deadline,
                id: id.clone(),
                request,
            })
            .map_err(|_| "Studio closed before the shader request.".to_owned())
    };
    let label = format!("{} / {}", id.entity.0, id.kind.as_str());
    let Some(change) = change else {
        let (send_reply, receive) = mpsc::channel();
        send(Request::Read(send_reply))?;
        let wgsl = wait(receive, deadline)?;
        return Ok((
            json!({"target": target, "wgsl": wgsl, "temporary": true}),
            format!("{label} source read"),
        ));
    };
    let (action, summary) = match &change {
        Change::Apply(_) => ("applied", "override applied"),
        Change::Edit { .. } => ("edited", "override applied"),
        Change::Reset => ("reset", "reset to bundled source"),
    };
    let (send_reply, receive) = mpsc::channel();
    send(Request::Write {
        change,
        reply: send_reply,
    })?;
    wait(receive, deadline)?;
    Ok((
        json!({"target": target, "status": action, "temporary": true}),
        format!("{label} {summary} for live preview"),
    ))
}

fn wait<T>(reply: mpsc::Receiver<Result<T, String>>, deadline: Instant) -> Result<T, String> {
    // Give the render side a brief grace period to deliver its deadline-guarded result.
    reply
        .recv_timeout(deadline.saturating_duration_since(Instant::now()) + Duration::from_secs(1))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => "Live material shader request timed out.".to_owned(),
            mpsc::RecvTimeoutError::Disconnected => {
                "Studio closed the material shader request.".to_owned()
            }
        })?
}

fn candidate(
    change: Change,
    read: impl FnOnce() -> Result<String, String>,
) -> Result<Option<String>, String> {
    let source = match change {
        Change::Apply(source) => source,
        Change::Edit { find, replace } => {
            if find.is_empty() {
                return Err("The find text must not be empty.".into());
            }
            if find.len() > SOURCE_LIMIT || replace.len() > SOURCE_LIMIT {
                return Err("A material shader edit must be at most 64 KiB.".into());
            }
            let active = read()?;
            // `matches` ignores overlaps: editing one occurrence still needs to be unambiguous.
            let (start, _) = active
                .match_indices(&find)
                .next()
                .ok_or("The find text did not match the active material shader.")?;
            if active
                .char_indices()
                .filter(|(index, _)| *index > start)
                .any(|(index, _)| active[index..].starts_with(&find))
            {
                return Err(
                    "The find text occurs more than once in the active material shader.".into(),
                );
            }
            let mut source = active;
            source.replace_range(start..start + find.len(), &replace);
            source
        }
        Change::Reset => return Ok(None),
    };
    if source.trim().is_empty() || source.len() > SOURCE_LIMIT {
        return Err("Material WGSL must contain 1 to 65536 bytes of source.".into());
    }
    Ok(Some(source))
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct Shaders<'w> {
    materials: Option<Res<'w, LiveMaterialShaders>>,
    shafts: Option<Res<'w, LiveSunShaftsShader>>,
    fog: Option<Res<'w, arcana_runtime::fog::LiveFogShader>>,
}

pub(super) fn handle(
    id: MaterialId,
    request: Request,
    session: &StudioSession,
    shaders: &Shaders,
    revision: u64,
    deadline: Instant,
) {
    let guard = || {
        if Instant::now() >= deadline {
            return Err("Live material shader request expired.".into());
        }
        if session.revision() != revision {
            return Err("The scene changed before the material shader request; retry.".into());
        }
        if !session
            .scene()
            .is_some_and(|scene| targets(scene).contains(&id))
        {
            return Err("This material is not present in the active scene.".into());
        }
        Ok(())
    };
    let materials = || {
        shaders
            .materials
            .as_deref()
            .ok_or_else(|| "Live scene materials are unavailable.".to_owned())
    };
    let shafts = || {
        shaders
            .shafts
            .as_deref()
            .ok_or_else(|| "Live sun shafts are unavailable.".to_owned())
    };
    let fog = || {
        shaders
            .fog
            .as_deref()
            .ok_or_else(|| "Live fog is unavailable.".to_owned())
    };
    let read = || match id.kind {
        MaterialKind::SunShafts => shafts()?.source(id.entity.clone()),
        MaterialKind::Fog => fog()?.source(id.entity.clone()),
        _ => Ok(materials()?.source(&id)),
    };
    match request {
        Request::Read(reply) => {
            let _ = reply.send(guard().and_then(|()| read()));
        }
        Request::Write { change, reply } => match guard().and_then(|()| candidate(change, read)) {
            Ok(source) => {
                let unavailable = match id.kind {
                    MaterialKind::Fog => match fog() {
                        Ok(live) => {
                            return live.submit_with_deadline(id.entity, source, deadline, reply)
                        }
                        Err(error) => error,
                    },
                    MaterialKind::SunShafts => match shafts() {
                        Ok(live) => {
                            return live.submit_with_deadline(id.entity, source, deadline, reply)
                        }
                        Err(error) => error,
                    },
                    _ => match materials() {
                        Ok(live) => return live.submit_with_deadline(id, source, deadline, reply),
                        Err(error) => error,
                    },
                };
                let _ = reply.send(Err(unavailable));
            }
            Err(error) => {
                let _ = reply.send(Err(error));
            }
        },
    }
}
