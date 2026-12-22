//! Authoritative scoring (PLAN.md box 746).
//!
//! Competitive results use authoritative server state rather than trusting
//! client-reported scores. A [`RaceSession`] owns its [`TrackSpec`] and
//! lifecycle, and every submitted [`FinishSubmission`] is validated against
//! that state before it is recorded. The [`RaceResults`] standings are
//! derived from the server's own record of accepted finishes, never from a
//! client claim.
//!
//! A finish is rejected when the race is not running, the player is unknown,
//! the player already finished, required checkpoints were skipped, the time
//! is below the track minimum, or the time exceeds the track limit.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// A checkpoint on a track.
///
/// `min_time_ms` is the earliest elapsed time (in milliseconds after the
/// start) at which the checkpoint may be crossed; a finish earlier than a
/// checkpoint's floor cannot have crossed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    /// Stable checkpoint identifier within the track, e.g. `cp-1`.
    pub id: String,
    /// Earliest legal crossing time, in milliseconds after the start.
    pub min_time_ms: u64,
}

/// The definition of a race track: an ordered list of checkpoints plus an
/// optional overall time limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackSpec {
    /// Checkpoints that must be crossed, in track order.
    pub checkpoints: Vec<Checkpoint>,
    /// Optional overall time limit in milliseconds; a finish beyond it is
    /// rejected.
    pub max_time_ms: Option<u64>,
}

impl TrackSpec {
    /// The earliest legal finish time: the largest checkpoint floor. A racer
    /// cannot finish before the last checkpoint could have been crossed.
    pub fn min_finish_ms(&self) -> u64 {
        self.checkpoints
            .iter()
            .map(|cp| cp.min_time_ms)
            .max()
            .unwrap_or(0)
    }

    /// Checkpoint ids required by this track but absent from `crossed`, in
    /// track order.
    pub fn missing_checkpoints(&self, crossed: &[String]) -> Vec<String> {
        self.checkpoints
            .iter()
            .map(|cp| cp.id.as_str())
            .filter(|id| !crossed.iter().any(|c| c == id))
            .map(str::to_string)
            .collect()
    }
}

/// Lifecycle of a race session, owned by the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RacePhase {
    /// Players may join; no finishes are accepted.
    Lobby,
    /// The race has started; finishes are validated and recorded.
    Running,
    /// Every registered player has finished.
    Finished,
}

/// A finish accepted by the server, recorded in its own state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishRecord {
    /// The player who finished.
    pub player: String,
    /// The server-validated elapsed time, in milliseconds.
    pub elapsed_ms: u64,
}

/// A submitted finish, validated by the server against its own state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishSubmission {
    /// The player submitting the finish.
    pub player: String,
    /// Elapsed time since the start, in milliseconds.
    pub elapsed_ms: u64,
    /// Checkpoint ids the player crossed, in order.
    pub crossed: Vec<String>,
}

/// Why a submitted finish (or join/start) was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RaceError {
    /// Lobby, player or track settings cannot produce a valid race.
    InvalidSetup(&'static str),
    /// All gates were reported, but not exactly once in track order.
    InvalidSequence,
    /// No session with that id exists.
    SessionNotFound(String),
    /// The session has already started.
    AlreadyStarted,
    /// The race is not running, so finishes are not accepted.
    NotRunning,
    /// The player is not registered for the session.
    UnknownPlayer(String),
    /// The player already joined.
    AlreadyJoined(String),
    /// The session is full.
    Full,
    /// The player skipped required checkpoints.
    MissingCheckpoints(Vec<String>),
    /// The finish time is below the track minimum.
    TimeTooFast {
        /// The submitted elapsed time, in milliseconds.
        elapsed_ms: u64,
        /// The earliest legal finish time, in milliseconds.
        min_ms: u64,
    },
    /// The finish time exceeds the track's time limit.
    TimeLimitExceeded {
        /// The submitted elapsed time, in milliseconds.
        elapsed_ms: u64,
        /// The track time limit, in milliseconds.
        max_ms: u64,
    },
    /// The player already has a recorded finish.
    DuplicateFinish(String),
}

impl fmt::Display for RaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SessionNotFound(id) => write!(f, "no race session '{id}'"),
            Self::InvalidSetup(reason) => f.write_str(reason),
            Self::InvalidSequence => f.write_str("invalid checkpoint sequence"),
            Self::AlreadyStarted => write!(f, "race has already started"),
            Self::NotRunning => write!(f, "race is not running"),
            Self::UnknownPlayer(p) => write!(f, "player '{p}' is not registered"),
            Self::AlreadyJoined(p) => write!(f, "player '{p}' has already joined"),
            Self::Full => write!(f, "race session is full"),
            Self::MissingCheckpoints(missing) => {
                write!(f, "missing checkpoints: {}", missing.join(", "))
            }
            Self::TimeTooFast { elapsed_ms, min_ms } => {
                write!(
                    f,
                    "finish time {elapsed_ms}ms is below the {min_ms}ms minimum"
                )
            }
            Self::TimeLimitExceeded { elapsed_ms, max_ms } => {
                write!(f, "finish time {elapsed_ms}ms exceeds the {max_ms}ms limit")
            }
            Self::DuplicateFinish(p) => write!(f, "player '{p}' has already finished"),
        }
    }
}

impl std::error::Error for RaceError {}

/// A player's place in the final standings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Standing {
    /// 1-based place.
    pub place: u32,
    /// The player.
    pub player: String,
    /// Server-validated elapsed time, in milliseconds.
    pub elapsed_ms: u64,
}

/// The authoritative results of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RaceResults {
    /// The session phase when the results were read.
    pub phase: RacePhase,
    /// Standings ordered by elapsed time (fastest first); ties are broken by
    /// finish order.
    pub standings: Vec<Standing>,
}

/// The full server-side state of one session (for the HTTP API).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionState {
    /// The session id.
    pub id: String,
    /// The track definition.
    pub track: TrackSpec,
    /// The current phase.
    pub phase: RacePhase,
    /// Registered players, in join order.
    pub players: Vec<String>,
    /// Maximum number of players.
    pub max_players: usize,
    /// Accepted finishes, in finish order.
    pub finished: Vec<FinishRecord>,
}

/// One authoritative race session.
///
/// All state lives server-side; clients only submit joins and finishes and
/// read back the server's record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceSession {
    track: TrackSpec,
    max_players: usize,
    phase: RacePhase,
    players: Vec<String>,
    finished: Vec<FinishRecord>,
}

impl RaceSession {
    /// Create a session in the lobby.
    pub fn new(track: TrackSpec, max_players: usize) -> Self {
        Self {
            track,
            max_players,
            phase: RacePhase::Lobby,
            players: Vec::new(),
            finished: Vec::new(),
        }
    }

    /// Register a player. Rejects duplicates, a full session, and joins
    /// after the start.
    pub fn join(&mut self, player: &str) -> Result<(), RaceError> {
        if player.trim().is_empty() {
            return Err(RaceError::InvalidSetup("player name is required"));
        }
        if self.phase != RacePhase::Lobby {
            return Err(RaceError::AlreadyStarted);
        }
        if self.players.iter().any(|p| p == player) {
            return Err(RaceError::AlreadyJoined(player.to_string()));
        }
        if self.players.len() >= self.max_players {
            return Err(RaceError::Full);
        }
        self.players.push(player.to_string());
        Ok(())
    }

    /// Start the race; finishes are accepted from here on.
    pub fn start(&mut self) -> Result<(), RaceError> {
        if self.phase != RacePhase::Lobby {
            return Err(RaceError::AlreadyStarted);
        }
        if self.players.is_empty() {
            return Err(RaceError::InvalidSetup("cannot start an empty lobby"));
        }
        self.phase = RacePhase::Running;
        Ok(())
    }

    /// Validate and record a finish against the server's own state.
    ///
    /// Rejects finishes for a non-running race, unknown players, duplicates,
    /// skipped checkpoints, times below the track minimum, and times beyond
    /// the track limit. The session ends once every player has finished.
    pub fn submit_finish(
        &mut self,
        submission: &FinishSubmission,
    ) -> Result<FinishRecord, RaceError> {
        if self.phase != RacePhase::Running {
            return Err(RaceError::NotRunning);
        }
        if !self.players.iter().any(|p| p == &submission.player) {
            return Err(RaceError::UnknownPlayer(submission.player.clone()));
        }
        if self.finished.iter().any(|f| f.player == submission.player) {
            return Err(RaceError::DuplicateFinish(submission.player.clone()));
        }
        if !self
            .track
            .checkpoints
            .iter()
            .map(|cp| &cp.id)
            .eq(&submission.crossed)
        {
            let missing = self.track.missing_checkpoints(&submission.crossed);
            return Err(if missing.is_empty() {
                RaceError::InvalidSequence
            } else {
                RaceError::MissingCheckpoints(missing)
            });
        }
        let min_ms = self.track.min_finish_ms();
        if submission.elapsed_ms < min_ms {
            return Err(RaceError::TimeTooFast {
                elapsed_ms: submission.elapsed_ms,
                min_ms,
            });
        }
        if let Some(max_ms) = self.track.max_time_ms {
            if submission.elapsed_ms > max_ms {
                return Err(RaceError::TimeLimitExceeded {
                    elapsed_ms: submission.elapsed_ms,
                    max_ms,
                });
            }
        }
        let record = FinishRecord {
            player: submission.player.clone(),
            elapsed_ms: submission.elapsed_ms,
        };
        self.finished.push(record.clone());
        if self
            .players
            .iter()
            .all(|p| self.finished.iter().any(|f| &f.player == p))
        {
            self.phase = RacePhase::Finished;
        }
        Ok(record)
    }

    /// The authoritative standings, derived from recorded finishes.
    ///
    /// `sort_by_key` is stable, so equal times keep their finish order.
    pub fn results(&self) -> RaceResults {
        let mut standings: Vec<Standing> = self
            .finished
            .iter()
            .map(|f| Standing {
                place: 0,
                player: f.player.clone(),
                elapsed_ms: f.elapsed_ms,
            })
            .collect();
        standings.sort_by_key(|s| s.elapsed_ms);
        for (i, standing) in standings.iter_mut().enumerate() {
            standing.place = (i + 1) as u32;
        }
        RaceResults {
            phase: self.phase,
            standings,
        }
    }

    /// A snapshot of the session state, tagged with its id.
    pub fn state(&self, id: &str) -> SessionState {
        SessionState {
            id: id.to_string(),
            track: self.track.clone(),
            phase: self.phase,
            players: self.players.clone(),
            max_players: self.max_players,
            finished: self.finished.clone(),
        }
    }
}

/// An in-memory registry of authoritative race sessions.
///
/// Each session is mutated only through this service, so every finish is
/// validated against the server's own state before it is recorded.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ScoringService {
    sessions: Mutex<HashMap<String, RaceSession>>,
    next_id: AtomicUsize,
}

impl ScoringService {
    /// Copy a quiescent registry for staging a local HTTP transaction.
    pub(crate) fn snapshot(&self) -> Self {
        Self {
            sessions: Mutex::new(
                self.sessions
                    .lock()
                    .expect("scoring mutex poisoned")
                    .clone(),
            ),
            next_id: AtomicUsize::new(self.next_id.load(Ordering::SeqCst)),
        }
    }

    /// Create an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a session and return its id.
    pub fn create(&self, track: TrackSpec, max_players: usize) -> Result<String, RaceError> {
        if max_players == 0 || track.checkpoints.is_empty() {
            return Err(RaceError::InvalidSetup(
                "race needs capacity and checkpoints",
            ));
        }
        let mut ids = std::collections::HashSet::new();
        for cp in &track.checkpoints {
            if cp.id.trim().is_empty() || !ids.insert(&cp.id) {
                return Err(RaceError::InvalidSetup(
                    "checkpoint IDs must be nonblank and unique",
                ));
            }
        }
        if track
            .max_time_ms
            .is_some_and(|max| max < track.min_finish_ms())
        {
            return Err(RaceError::InvalidSetup(
                "time limit precedes minimum finish",
            ));
        }
        let id = format!("race-{}", self.next_id.fetch_add(1, Ordering::SeqCst));
        let session = RaceSession::new(track, max_players);
        self.sessions
            .lock()
            .expect("scoring mutex poisoned")
            .insert(id.clone(), session);
        Ok(id)
    }

    /// Register a player and return the updated session state.
    pub fn join(&self, id: &str, player: &str) -> Result<SessionState, RaceError> {
        let mut sessions = self.sessions.lock().expect("scoring mutex poisoned");
        let session = sessions
            .get_mut(id)
            .ok_or_else(|| RaceError::SessionNotFound(id.to_string()))?;
        session.join(player)?;
        Ok(session.state(id))
    }

    /// Start the race and return the updated session state.
    pub fn start(&self, id: &str) -> Result<SessionState, RaceError> {
        let mut sessions = self.sessions.lock().expect("scoring mutex poisoned");
        let session = sessions
            .get_mut(id)
            .ok_or_else(|| RaceError::SessionNotFound(id.to_string()))?;
        session.start()?;
        Ok(session.state(id))
    }

    /// Validate and record a finish; returns the accepted record.
    pub fn submit_finish(
        &self,
        id: &str,
        submission: &FinishSubmission,
    ) -> Result<FinishRecord, RaceError> {
        let mut sessions = self.sessions.lock().expect("scoring mutex poisoned");
        let session = sessions
            .get_mut(id)
            .ok_or_else(|| RaceError::SessionNotFound(id.to_string()))?;
        session.submit_finish(submission)
    }

    /// The authoritative results for a session.
    pub fn results(&self, id: &str) -> Result<RaceResults, RaceError> {
        let sessions = self.sessions.lock().expect("scoring mutex poisoned");
        let session = sessions
            .get(id)
            .ok_or_else(|| RaceError::SessionNotFound(id.to_string()))?;
        Ok(session.results())
    }

    /// The current state of a session.
    pub fn state(&self, id: &str) -> Result<SessionState, RaceError> {
        let sessions = self.sessions.lock().expect("scoring mutex poisoned");
        let session = sessions
            .get(id)
            .ok_or_else(|| RaceError::SessionNotFound(id.to_string()))?;
        Ok(session.state(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> TrackSpec {
        TrackSpec {
            checkpoints: vec![
                Checkpoint {
                    id: "cp-1".to_string(),
                    min_time_ms: 1_000,
                },
                Checkpoint {
                    id: "cp-2".to_string(),
                    min_time_ms: 3_000,
                },
            ],
            max_time_ms: Some(60_000),
        }
    }

    fn running_session() -> (ScoringService, String) {
        let svc = ScoringService::new();
        let id = svc.create(track(), 4).expect("create");
        svc.join(&id, "alice").expect("join");
        svc.start(&id).expect("start");
        (svc, id)
    }

    fn submission(player: &str, elapsed_ms: u64, crossed: &[&str]) -> FinishSubmission {
        FinishSubmission {
            player: player.to_string(),
            elapsed_ms,
            crossed: crossed.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn invalid_setup_does_not_strand_a_session() {
        let svc = ScoringService::new();
        assert!(svc.create(track(), 0).is_err());
        let mut invalid = track();
        invalid.checkpoints[1].id = "cp-1".into();
        assert!(svc.create(invalid, 1).is_err());
        let id = svc.create(track(), 1).unwrap();
        assert!(svc.join(&id, " ").is_err());
        assert!(svc.start(&id).is_err());
        svc.join(&id, "alice").unwrap();
        svc.start(&id).unwrap();
    }

    #[test]
    fn invalid_sequences_leave_the_race_running() {
        let (svc, id) = running_session();
        for gates in [
            &["cp-2", "cp-1"][..],
            &["cp-1", "cp-1", "cp-2"],
            &["cp-1", "cp-2", "other"],
        ] {
            assert_eq!(
                svc.submit_finish(&id, &submission("alice", 5000, gates)),
                Err(RaceError::InvalidSequence)
            );
        }
        svc.submit_finish(&id, &submission("alice", 5000, &["cp-1", "cp-2"]))
            .unwrap();
    }

    #[test]
    fn valid_finish_is_accepted() {
        let (svc, id) = running_session();
        let record = svc
            .submit_finish(&id, &submission("alice", 5_000, &["cp-1", "cp-2"]))
            .expect("valid finish accepted");
        assert_eq!(record.player, "alice");
        assert_eq!(record.elapsed_ms, 5_000);
        // The finish is recorded in server state.
        let state = svc.state(&id).expect("state");
        assert_eq!(state.finished.len(), 1);
        assert_eq!(state.phase, RacePhase::Finished);
    }

    #[test]
    fn missing_checkpoint_is_rejected() {
        let (svc, id) = running_session();
        let err = svc
            .submit_finish(&id, &submission("alice", 5_000, &["cp-1"]))
            .expect_err("missing checkpoint rejected");
        assert_eq!(err, RaceError::MissingCheckpoints(vec!["cp-2".to_string()]));
    }

    #[test]
    fn too_fast_time_is_rejected() {
        let (svc, id) = running_session();
        // min finish is 3_000ms (the largest checkpoint floor).
        let err = svc
            .submit_finish(&id, &submission("alice", 1_500, &["cp-1", "cp-2"]))
            .expect_err("too fast rejected");
        assert_eq!(
            err,
            RaceError::TimeTooFast {
                elapsed_ms: 1_500,
                min_ms: 3_000
            }
        );
    }

    #[test]
    fn duplicate_finish_is_rejected() {
        // Two-player session: after alice finishes the race stays running, so a
        // second finish from alice is rejected as a duplicate (not NotRunning).
        let svc = ScoringService::new();
        let id = svc.create(track(), 4).expect("create");
        svc.join(&id, "alice").expect("join alice");
        svc.join(&id, "bob").expect("join bob");
        svc.start(&id).expect("start");
        svc.submit_finish(&id, &submission("alice", 5_000, &["cp-1", "cp-2"]))
            .expect("first finish");
        let err = svc
            .submit_finish(&id, &submission("alice", 6_000, &["cp-1", "cp-2"]))
            .expect_err("duplicate rejected");
        assert_eq!(err, RaceError::DuplicateFinish("alice".to_string()));
    }

    #[test]
    fn time_limit_exceeded_is_rejected() {
        let (svc, id) = running_session();
        let err = svc
            .submit_finish(&id, &submission("alice", 70_000, &["cp-1", "cp-2"]))
            .expect_err("over limit rejected");
        assert_eq!(
            err,
            RaceError::TimeLimitExceeded {
                elapsed_ms: 70_000,
                max_ms: 60_000
            }
        );
    }

    #[test]
    fn finish_before_start_is_rejected() {
        let svc = ScoringService::new();
        let id = svc.create(track(), 4).expect("create");
        svc.join(&id, "alice").expect("join");
        let err = svc
            .submit_finish(&id, &submission("alice", 5_000, &["cp-1", "cp-2"]))
            .expect_err("not running rejected");
        assert_eq!(err, RaceError::NotRunning);
    }

    #[test]
    fn unknown_player_is_rejected() {
        let (svc, id) = running_session();
        let err = svc
            .submit_finish(&id, &submission("bob", 5_000, &["cp-1", "cp-2"]))
            .expect_err("unknown player rejected");
        assert_eq!(err, RaceError::UnknownPlayer("bob".to_string()));
    }

    #[test]
    fn results_are_ranked_from_server_state() {
        let svc = ScoringService::new();
        let id = svc.create(track(), 4).expect("create");
        svc.join(&id, "alice").expect("join alice");
        svc.join(&id, "bob").expect("join bob");
        svc.start(&id).expect("start");
        // Bob finishes first but slower; alice faster.
        svc.submit_finish(&id, &submission("bob", 9_000, &["cp-1", "cp-2"]))
            .expect("bob finish");
        svc.submit_finish(&id, &submission("alice", 4_000, &["cp-1", "cp-2"]))
            .expect("alice finish");
        let results = svc.results(&id).expect("results");
        assert_eq!(results.phase, RacePhase::Finished);
        assert_eq!(results.standings.len(), 2);
        assert_eq!(results.standings[0].player, "alice");
        assert_eq!(results.standings[0].place, 1);
        assert_eq!(results.standings[1].player, "bob");
        assert_eq!(results.standings[1].place, 2);
    }

    #[test]
    fn ties_keep_finish_order() {
        let svc = ScoringService::new();
        let id = svc.create(track(), 4).expect("create");
        svc.join(&id, "alice").expect("join");
        svc.join(&id, "bob").expect("join");
        svc.start(&id).expect("start");
        svc.submit_finish(&id, &submission("alice", 5_000, &["cp-1", "cp-2"]))
            .expect("alice");
        svc.submit_finish(&id, &submission("bob", 5_000, &["cp-1", "cp-2"]))
            .expect("bob");
        let results = svc.results(&id).expect("results");
        // Equal times: alice finished first, so alice keeps place 1.
        assert_eq!(results.standings[0].player, "alice");
        assert_eq!(results.standings[1].player, "bob");
    }

    #[test]
    fn duplicate_join_and_full_are_rejected() {
        let svc = ScoringService::new();
        let id = svc.create(track(), 1).expect("create");
        svc.join(&id, "alice").expect("join");
        assert_eq!(
            svc.join(&id, "alice"),
            Err(RaceError::AlreadyJoined("alice".to_string()))
        );
        assert_eq!(svc.join(&id, "bob"), Err(RaceError::Full));
        assert!(svc.start(&id).is_ok());
        assert_eq!(svc.start(&id), Err(RaceError::AlreadyStarted));
    }

    #[test]
    fn unknown_session_is_rejected() {
        let svc = ScoringService::new();
        assert_eq!(
            svc.state("nope"),
            Err(RaceError::SessionNotFound("nope".to_string()))
        );
    }

    #[test]
    fn empty_track_has_zero_minimum() {
        let track = TrackSpec {
            checkpoints: vec![],
            max_time_ms: None,
        };
        assert_eq!(track.min_finish_ms(), 0);
        assert!(track.missing_checkpoints(&[]).is_empty());
    }
}
