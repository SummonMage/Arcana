//! Phase 6 slice — *Multiplayer*.
//!
//! A lobby/race session model: players join, the race starts, and every
//! finish is validated **authoritatively by the server** against the track
//! spec (all checkpoints hit, in order; time not below the plausible
//! minimum). Results come from server state, never from raw client claims.
//!
//! Acceptance criterion (PLAN.md, phase 6): *two players finish a race. The
//! server rejects an invalid finish* — a finish with missing checkpoints or
//! an impossibly fast time is rejected with a reason; a valid one is
//! accepted and enters the server-computed standings.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Identifier of a player in a lobby or race session.
pub type PlayerId = String;

/// A track definition the server validates finishes against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackSpec {
    /// Checkpoints in racing order; a valid finish must have hit all of
    /// them, in this order.
    pub checkpoints: Vec<String>,
    /// Fastest plausible completion time in milliseconds; a claimed time
    /// below this is rejected (e.g. a teleport hack or a broken clock).
    pub min_time_ms: u64,
}

/// A client-submitted finish claim. The server never trusts it directly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishClaim {
    /// The checkpoints the client says it hit, in order.
    pub checkpoints: Vec<String>,
    /// The client's claimed completion time in milliseconds.
    pub time_ms: u64,
}

/// A server-validated race result. Placement is computed from server state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaceResult {
    /// The player the result belongs to.
    pub player: PlayerId,
    /// The validated completion time in milliseconds.
    pub time_ms: u64,
    /// Current placement (1 = fastest). Ties are broken by join order.
    pub placement: usize,
}

/// Why a finish claim was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum FinishError {
    /// The race has not started yet.
    #[error("the race has not started")]
    NotStarted,
    /// The player is not in this session.
    #[error("player {0:?} is not in the session")]
    UnknownPlayer(PlayerId),
    /// The player already has an accepted finish.
    #[error("player {0:?} already finished")]
    AlreadyFinished(PlayerId),
    /// The claim never hit a required checkpoint.
    #[error("checkpoint {0:?} was never hit")]
    MissingCheckpoint(String),
    /// The claim hit the checkpoints out of racing order (or doubled one).
    #[error("checkpoints were hit out of order (first mismatch: {0:?})")]
    CheckpointsOutOfOrder(String),
    /// The claimed time is below the track minimum.
    #[error("time {claimed} ms is below the {minimum} ms minimum")]
    TimeBelowMinimum {
        /// The claimed time, in milliseconds.
        claimed: u64,
        /// The track minimum, in milliseconds.
        minimum: u64,
    },
}

/// Why a lobby refused a join or a start.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LobbyError {
    /// The player already joined.
    #[error("player {0:?} already joined")]
    AlreadyJoined(PlayerId),
    /// The lobby is full (`max_players` reached).
    #[error("the lobby is full")]
    Full,
    /// The race already started.
    #[error("the race already started")]
    Started,
    /// Too few players to start a competitive race.
    #[error("a race needs at least {0} players")]
    NotEnoughPlayers(usize),
}

/// An accepted finish, as recorded by the server.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AcceptedFinish {
    player: PlayerId,
    time_ms: u64,
    /// The player's position in the join order, used to break time ties.
    join_order: usize,
}

/// A managed race session: players join a lobby, the race starts, and every
/// finish is validated against the [`TrackSpec`] before it enters the
/// results. Results ([`RaceSession::results`]) are computed from server
/// state — accepted, validated finishes only.
#[derive(Debug)]
pub struct RaceSession {
    /// The track spec finishes are validated against.
    track: TrackSpec,
    /// Maximum number of players allowed to join.
    max_players: usize,
    /// Joined players, in join order.
    players: Vec<PlayerId>,
    /// Accepted (server-validated) finishes.
    accepted: Vec<AcceptedFinish>,
    /// Whether the race has started.
    started: bool,
}

impl RaceSession {
    /// Create a session for `track` allowing up to `max_players` players.
    /// No players yet, race not started.
    pub fn new(track: TrackSpec, max_players: usize) -> Self {
        Self {
            track,
            max_players,
            players: Vec::new(),
            accepted: Vec::new(),
            started: false,
        }
    }

    /// The track spec this session validates against.
    pub fn track(&self) -> &TrackSpec {
        &self.track
    }

    /// The joined players, in join order.
    pub fn players(&self) -> &[PlayerId] {
        &self.players
    }

    /// Whether the race has started.
    pub fn has_started(&self) -> bool {
        self.started
    }

    /// Add `player` to the lobby. Fails on duplicates, once the race has
    /// started, or when the lobby is full.
    pub fn join(&mut self, player: PlayerId) -> Result<(), LobbyError> {
        if self.started {
            return Err(LobbyError::Started);
        }
        if self.players.contains(&player) {
            return Err(LobbyError::AlreadyJoined(player));
        }
        if self.players.len() >= self.max_players {
            return Err(LobbyError::Full);
        }
        self.players.push(player);
        Ok(())
    }

    /// Start the race. Requires at least two players (a competitive race)
    /// and can only happen once.
    pub fn start(&mut self) -> Result<(), LobbyError> {
        if self.started {
            return Err(LobbyError::Started);
        }
        if self.players.len() < 2 {
            return Err(LobbyError::NotEnoughPlayers(2));
        }
        self.started = true;
        Ok(())
    }

    /// Submit a finish claim for `player`. The server validates it
    /// authoritatively against the [`TrackSpec`]:
    ///
    /// - the claim must have hit every track checkpoint, in racing order;
    /// - the claimed time must not be below the track minimum.
    ///
    /// On success the finish enters the server state and the current
    /// [`RaceResult`] (with server-computed placement) is returned.
    pub fn submit_finish(
        &mut self,
        player: &PlayerId,
        claim: FinishClaim,
    ) -> Result<RaceResult, FinishError> {
        if !self.started {
            return Err(FinishError::NotStarted);
        }
        let join_order = self
            .players
            .iter()
            .position(|p| p == player)
            .ok_or_else(|| FinishError::UnknownPlayer(player.clone()))?;
        if self.accepted.iter().any(|f| f.player == *player) {
            return Err(FinishError::AlreadyFinished(player.clone()));
        }

        self.validate_checkpoints(&claim)?;
        if claim.time_ms < self.track.min_time_ms {
            return Err(FinishError::TimeBelowMinimum {
                claimed: claim.time_ms,
                minimum: self.track.min_time_ms,
            });
        }

        self.accepted.push(AcceptedFinish {
            player: player.clone(),
            time_ms: claim.time_ms,
            join_order,
        });
        Ok(self.standings_for(player))
    }

    /// Current server standings: accepted finishes sorted by validated time,
    /// ties broken by join order. Only server-accepted finishes appear.
    pub fn results(&self) -> Vec<RaceResult> {
        let mut sorted = self.accepted.clone();
        sorted.sort_by_key(|f| (f.time_ms, f.join_order));
        sorted
            .iter()
            .enumerate()
            .map(|(index, f)| RaceResult {
                player: f.player.clone(),
                time_ms: f.time_ms,
                placement: index + 1,
            })
            .collect()
    }

    /// Validate a claim's checkpoints against the track: every track
    /// checkpoint must appear in the claim, and the claim's track
    /// checkpoints must appear in exactly the track's racing order.
    fn validate_checkpoints(&self, claim: &FinishClaim) -> Result<(), FinishError> {
        let expected: Vec<&str> = self.track.checkpoints.iter().map(String::as_str).collect();
        let hit: Vec<&str> = claim
            .checkpoints
            .iter()
            .map(String::as_str)
            .filter(|c| expected.contains(c))
            .collect();

        if let Some(missing) = expected.iter().find(|c| !hit.contains(c)) {
            return Err(FinishError::MissingCheckpoint((*missing).to_string()));
        }
        if hit != expected {
            // All checkpoints present, but not in racing order (or doubled).
            let first_mismatch = hit
                .iter()
                .zip(expected.iter())
                .find(|(a, b)| a != b)
                .map(|(a, _)| (*a).to_string())
                .unwrap_or_default();
            return Err(FinishError::CheckpointsOutOfOrder(first_mismatch));
        }
        Ok(())
    }

    /// The current standings entry for `player`, assuming their finish was
    /// just accepted.
    fn standings_for(&self, player: &PlayerId) -> RaceResult {
        self.results()
            .into_iter()
            .find(|r| &r.player == player)
            .expect("accepted player appears in standings")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> TrackSpec {
        TrackSpec {
            checkpoints: vec!["start".into(), "checkpoint-a".into(), "finish".into()],
            min_time_ms: 60_000,
        }
    }

    fn valid_claim(time_ms: u64) -> FinishClaim {
        FinishClaim {
            checkpoints: vec!["start".into(), "checkpoint-a".into(), "finish".into()],
            time_ms,
        }
    }

    /// Acceptance criterion: *two players finish a race. The server rejects
    /// an invalid finish* — missing checkpoints and sub-minimum times are
    /// rejected with reasons; valid finishes enter the server-computed
    /// standings.
    #[test]
    fn two_players_finish_and_the_server_rejects_an_invalid_finish() {
        let mut session = RaceSession::new(track(), 8);
        session.join("alice".to_string()).unwrap();
        session.join("bob".to_string()).unwrap();
        session.start().unwrap();

        // Alice submits a valid finish: accepted, placement 1.
        let alice_result = session
            .submit_finish(&"alice".to_string(), valid_claim(90_000))
            .unwrap();
        assert_eq!(alice_result.placement, 1);
        assert_eq!(alice_result.time_ms, 90_000);

        // Bob submits a finish missing a checkpoint: rejected.
        let mut bad = valid_claim(95_000);
        bad.checkpoints.retain(|c| c != "checkpoint-a");
        let err = session.submit_finish(&"bob".to_string(), bad).unwrap_err();
        assert_eq!(
            err,
            FinishError::MissingCheckpoint("checkpoint-a".to_string())
        );
        // The rejected claim left no trace in server state: only Alice's
        // validated finish is recorded.
        assert_eq!(session.results().len(), 1);

        // Bob retries with all checkpoints but an impossibly fast time:
        // rejected as below the minimum.
        let err = session
            .submit_finish(&"bob".to_string(), valid_claim(10_000))
            .unwrap_err();
        assert_eq!(
            err,
            FinishError::TimeBelowMinimum {
                claimed: 10_000,
                minimum: 60_000,
            }
        );

        // Bob finishes properly, slower than Alice: accepted, placement 2.
        let bob_result = session
            .submit_finish(&"bob".to_string(), valid_claim(120_000))
            .unwrap();
        assert_eq!(bob_result.placement, 2);

        // Results come from server state: validated finishes only, ranked.
        let results = session.results();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].player, "alice");
        assert_eq!(results[0].placement, 1);
        assert_eq!(results[1].player, "bob");
        assert_eq!(results[1].placement, 2);

        // A second finish from Alice is rejected.
        assert_eq!(
            session.submit_finish(&"alice".to_string(), valid_claim(80_000)),
            Err(FinishError::AlreadyFinished("alice".to_string()))
        );
    }

    /// Finishes hit out of racing order are rejected, and a checkpoint the
    /// claim never hit reports the first missing one.
    #[test]
    fn checkpoint_order_is_validated() {
        let mut session = RaceSession::new(track(), 8);
        session.join("a".to_string()).unwrap();
        session.join("b".to_string()).unwrap();
        session.start().unwrap();

        let mut swapped = valid_claim(70_000);
        swapped.checkpoints.swap(1, 2);
        assert_eq!(
            session.submit_finish(&"a".to_string(), swapped),
            Err(FinishError::CheckpointsOutOfOrder(
                // "finish" was hit where the track expects "checkpoint-a".
                "finish".to_string()
            ))
        );

        let missing = FinishClaim {
            checkpoints: vec!["start".into(), "finish".into()],
            time_ms: 70_000,
        };
        assert_eq!(
            session.submit_finish(&"a".to_string(), missing),
            Err(FinishError::MissingCheckpoint("checkpoint-a".to_string()))
        );
    }

    /// Edge cases: lobby membership rules and pre-start submissions.
    #[test]
    fn lobby_rules() {
        let mut session = RaceSession::new(track(), 2);
        assert_eq!(
            session.submit_finish(&"a".to_string(), valid_claim(70_000)),
            Err(FinishError::NotStarted)
        );

        session.join("a".to_string()).unwrap();
        assert_eq!(
            session.join("a".to_string()),
            Err(LobbyError::AlreadyJoined("a".to_string()))
        );
        assert_eq!(session.start(), Err(LobbyError::NotEnoughPlayers(2)));

        session.join("b".to_string()).unwrap();
        assert_eq!(session.join("c".to_string()), Err(LobbyError::Full));
        session.start().unwrap();
        assert_eq!(session.join("c".to_string()), Err(LobbyError::Started));
        assert_eq!(session.start(), Err(LobbyError::Started));

        // Unknown player finishing is rejected.
        assert_eq!(
            session.submit_finish(&"ghost".to_string(), valid_claim(70_000)),
            Err(FinishError::UnknownPlayer("ghost".to_string()))
        );
    }

    /// Ties in validated time are broken by join order, server-side.
    #[test]
    fn ties_break_by_join_order() {
        let mut session = RaceSession::new(track(), 8);
        session.join("first".to_string()).unwrap();
        session.join("second".to_string()).unwrap();
        session.start().unwrap();

        session
            .submit_finish(&"second".to_string(), valid_claim(70_000))
            .unwrap();
        session
            .submit_finish(&"first".to_string(), valid_claim(70_000))
            .unwrap();

        let results = session.results();
        assert_eq!(results[0].player, "first");
        assert_eq!(results[1].player, "second");
    }
}
