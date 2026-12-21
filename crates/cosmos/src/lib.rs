//! Arcana Cosmos: the optional hosted-service slice of the platform.
//!
//! Cosmos is the service layer around the portable Arcana project format:
//! publishing and play, cloud saves, multiplayer sessions, community
//! moderation, the asset marketplace and creator monetization. The core
//! logic here is pure and tested — no network, no async — so adapters (and
//! tests) can drive it deterministically.
//!
//! The six phase-6 slices, each a module with its own types and tests:
//!
//! - [`publish_play`]: publish immutable release versions; players discover
//!   compatible releases and launch them through a compatibility gate.
//! - [`cloud_saves`]: versioned cloud save points; two divergent offline
//!   edits produce a recoverable conflict instead of silent loss.
//! - [`multiplayer`]: lobby/race sessions where the server validates every
//!   finish authoritatively.
//! - [`community`]: discovery listings by compatibility and tags; revoked
//!   releases leave discovery and block new installs, existing installs keep
//!   working.
//! - [`marketplace`]: asset listings with license records and export
//!   permissions; purchases import into Studio carrying those permissions.
//! - [`monetization`]: a double-entry sales ledger reconciling checkout →
//!   capture → settle → refund.

pub mod cloud_saves;
pub mod community;
pub mod marketplace;
pub mod monetization;
pub mod multiplayer;
pub mod publish_play;

// Convenience re-exports: the entry types of each slice.
pub use cloud_saves::{Conflict, Resolution, SaveRevision, SaveStore, SyncOutcome};
pub use community::{CommunityIndex, CommunityRelease, Install, Revocation};
pub use marketplace::{
    Entitlement, ExportPolicy, ImportRecord, Listing, Marketplace, StudioProject,
};
pub use monetization::{Account, Entry, Ledger, Memo, Split, State};
pub use multiplayer::{FinishClaim, FinishError, RaceResult, RaceSession, TrackSpec};
pub use publish_play::{
    check_compatibility, DiscoveryHit, GameId, Incompatibility, LaunchReceipt, PlayerProfile,
    PublishService,
};
