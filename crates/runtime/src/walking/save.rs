//! Versioned walking and ordered-race state, independent of export format.
use super::*;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedWalk {
    version: u32,
    scene: String,
    spawn: [f32; 3],
    speed: f32,
    feet: [f32; 3],
    fall_speed: f32,
    race: Option<SavedRace>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedRace {
    checkpoints: Vec<(EntityId, [f32; 3])>,
    limit: Option<Duration>,
    next: usize,
    elapsed: Duration,
    status: RaceStatus,
}

fn route(r: &WalkingRace) -> Vec<(EntityId, [f32; 3])> {
    r.checkpoints.iter().map(|(id, p)| (id.clone(), p.to_array())).collect()
}

impl Walker {
    pub fn save_walk(&self, scene: &str, race: Option<&WalkingRace>) -> Result<Vec<u8>, String> {
        let state = SavedWalk {
            version: 1,
            scene: scene.to_owned(),
            spawn: self.spawn.to_array(),
            speed: self.speed,
            feet: self.feet.to_array(),
            fall_speed: self.fall_speed,
            race: race.map(|r| SavedRace {
                checkpoints: route(r),
                limit: r.limit,
                next: r.next,
                elapsed: r.elapsed,
                status: r.status,
            }),
        };
        serde_json::to_vec(&state).map_err(|e| e.to_string())
    }

    /// Validate the entire snapshot before mutating either live component.
    pub fn load_walk(
        &mut self,
        scene: &str,
        race: Option<&mut WalkingRace>,
        bytes: &[u8],
    ) -> Result<(), String> {
        let state: SavedWalk = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let feet = Vec3::from_array(state.feet);
        if state.version != 1
            || state.scene != scene
            || state.spawn != self.spawn.to_array()
            || state.speed != self.speed
            || !feet.is_finite()
            || !state.fall_speed.is_finite()
            || state.fall_speed < 0.0
        {
            return Err("Incompatible walking save or invalid player position".into());
        }
        match (state.race, race) {
            (None, None) => {}
            (Some(s), Some(r)) => {
                let count = r.checkpoints.len();
                let valid = match s.status {
                    RaceStatus::Ready => s.next == 0 && s.elapsed.is_zero(),
                    RaceStatus::Running => s.next < count && Some(s.elapsed) != r.limit,
                    RaceStatus::Finished => s.next == count,
                    RaceStatus::TimedOut => s.next < count && Some(s.elapsed) == r.limit,
                    RaceStatus::NoRace => false,
                };
                if !valid
                    || s.limit != r.limit
                    || r.limit.is_some_and(|limit| s.elapsed > limit)
                    || s.checkpoints != route(r)
                {
                    return Err("Incompatible walking save or invalid race progress".into());
                }
                r.next = s.next;
                r.elapsed = s.elapsed;
                r.status = s.status;
            }
            _ => return Err("Race missing from walking save or current game".into()),
        }
        self.feet = feet;
        self.fall_speed = state.fall_speed;
        Ok(())
    }
}

#[test]
fn resume_midair_with_ordered_race_and_reject_invalid_progress_atomically() {
    fn race() -> WalkingRace {
        WalkingRace {
            checkpoints: vec![
                (EntityId("near".into()), Vec3::new(0.5, 0.0, 0.0)),
                (EntityId("far".into()), Vec3::new(9.0, 0.0, 0.0)),
            ],
            limit: Some(Duration::from_secs(3)),
            elapsed: Duration::ZERO,
            next: 0,
            status: RaceStatus::Ready,
        }
    }
    let mut player = Walker::new(Vec3::ZERO, 10.0);
    let mut progress = race();
    let step = |player: &mut Walker, race: &mut WalkingRace| {
        player.advance(Vec3::X, Duration::from_millis(50), std::iter::empty(), Some(race));
    };
    step(&mut player, &mut progress);
    step(&mut player, &mut progress);
    assert_eq!(progress.next, 1);
    assert!(!progress.elapsed.is_zero());
    assert!(player.fall_speed > 0.0);
    let bytes = player.save_walk("track", Some(&progress)).unwrap();
    let mut other = Walker::new(Vec3::ZERO, 10.0);
    let mut resumed = race();
    let mut bad: Value = serde_json::from_slice(&bytes).unwrap();
    bad["race"]["next"] = json!(99);
    assert!(other.load_walk("track", Some(&mut resumed), &serde_json::to_vec(&bad).unwrap()).is_err());
    assert_eq!(other.feet, Vec3::ZERO);
    assert_eq!(resumed.status, RaceStatus::Ready);
    other.load_walk("track", Some(&mut resumed), &bytes).unwrap();
    for _ in 0..70 {
        step(&mut player, &mut progress);
        step(&mut other, &mut resumed);
        assert_eq!(
            player.save_walk("track", Some(&progress)).unwrap(),
            other.save_walk("track", Some(&resumed)).unwrap()
        );
    }
    assert_eq!(resumed.status, RaceStatus::TimedOut);
}
