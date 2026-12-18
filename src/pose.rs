//! Player poses (`stand`, `sit`, `swim`, `crawl`, `ride`) and the wire
//! `pose_motion.motion` u64.
//!
//! Build 2026121207 packs a 14-byte Motion struct into that u64 (see
//! `pebble-re/client/protocol.py` and `pebble-re/client/README.md`):
//!
//! | bits    | field                                             |
//! | ------- | ------------------------------------------------- |
//! | 0..7    | action/swing counter                              |
//! | 8..15   | primary flags (sneak, sprint, moving, …)          |
//! | 16..23  | signed head pitch in degrees                      |
//! | 24..35  | held-item descriptor nibbles                      |
//! | 36..39  | hurt/event counter                                |
//! | 40      | dead                                              |
//! | 41      | activity                                          |
//! | 42..47  | secondary flags (airborne, flying, swimming, …)   |
//! | 48..63  | `(world_time_ms % 65535) + 1`                     |
//!
//! **There is no sit, crawl or ride bit** in the captured official motion
//! (`world+0x61e8`..`0x61eb`): the official client keeps those in its own
//! simulation state, and minecart riding is carried by `ride_vehicle` /
//! `vehicle_moved`. Only swimming has a verified bit (`MOTION2_SWIMMING`).
//!
//! So that pose changes still reach the server, this client encodes the
//! remaining poses in fields the server relays verbatim:
//!
//! - crawl sets the primary sneak flag (`MOTION_FLAG_SNEAKING`), and
//! - sit/crawl/ride set the 3-bit `pose_stage` field at bits 45..47
//!   (1 = sit, 2 = crawl, 3 = ride; stand/ swim use 0).
//!
//! These stage values are a **client convention** (the official field is the
//! low 3 bits of the item-use stage, `world+0x61eb`); the live server relays
//! `motion` verbatim, so another client can decode them back. See
//! `PROTOCOL.md`, "`pose_motion.motion`".

/// Feet offset: bit 42 of `motion`, set while `on_ground` is false.
pub(crate) const MOTION2_AIRBORNE: u64 = 1 << 0;
/// Bit 43: the client's `pebble_flying` flag.
pub(crate) const MOTION2_FLYING: u64 = 1 << 1;
/// Bit 44: swimming (`world+0xe6e0 == 1 && water depth >= 0.5` in the
/// official binary).
pub(crate) const MOTION2_SWIMMING: u64 = 1 << 2;
/// Where the secondary flags start inside `motion`.
const MOTION2_SHIFT: u64 = 42;
/// Bits 45..47: `pose_stage` (`(motion >> 45) & 0x7`).
pub(crate) const MOTION2_STAGE_SHIFT: u64 = 45;
/// Primary sneak flag at bit 8, used for crawling.
const MOTION_FLAG_SNEAKING: u64 = 1 << 0;

pub(crate) const MOTION_MIN_PITCH: f32 = -90.0;
pub(crate) const MOTION_MAX_PITCH: f32 = 90.0;

/// How the local player is posed. Swimming has a verified wire bit; sit,
/// crawl and ride use the documented `pose_stage` extension in [`pack_motion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Pose {
    #[default]
    Stand,
    Sit,
    Swim,
    Crawl,
    Ride,
}

impl Pose {
    pub(crate) const ALL: [Pose; 5] = [Pose::Stand, Pose::Sit, Pose::Swim, Pose::Crawl, Pose::Ride];

    /// Parse a pose name. `none`/`off`/`stand` all return to standing.
    pub(crate) fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "stand" | "none" | "off" | "up" => Some(Pose::Stand),
            "sit" | "sitting" => Some(Pose::Sit),
            "swim" | "swimming" => Some(Pose::Swim),
            "crawl" | "crawling" => Some(Pose::Crawl),
            "ride" | "riding" => Some(Pose::Ride),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Pose::Stand => "stand",
            Pose::Sit => "sit",
            Pose::Swim => "swim",
            Pose::Crawl => "crawl",
            Pose::Ride => "ride",
        }
    }

    pub(crate) fn names() -> String {
        Self::ALL
            .iter()
            .map(|pose| pose.label())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Camera height above the feet. Crawling keeps the same collision box but
    /// drops the eye, which is the visible part of the pose. Values follow the
    /// reference client's eye heights.
    pub(crate) fn eye_height(self) -> f32 {
        match self {
            Pose::Stand => 1.62,
            Pose::Sit => 0.72,
            Pose::Swim => 0.95,
            Pose::Crawl => 0.65,
            Pose::Ride => 1.35,
        }
    }

    /// Collision body height; lowering the body lets crawl/sit fit under
    /// low openings.
    pub(crate) fn body_height(self) -> f32 {
        match self {
            Pose::Stand | Pose::Ride => 1.8,
            Pose::Swim => 1.5,
            Pose::Sit => 1.3,
            Pose::Crawl => 0.9,
        }
    }

    /// Scale factor for a remote player's capsule marker.
    pub(crate) fn body_scale(self) -> f32 {
        match self {
            Pose::Stand => 1.0,
            Pose::Ride => 0.9,
            Pose::Swim => 0.78,
            Pose::Sit => 0.7,
            Pose::Crawl => 0.55,
        }
    }

    /// Horizontal movement multiplier.
    pub(crate) fn speed_scale(self) -> f32 {
        match self {
            Pose::Stand => 1.0,
            Pose::Swim => 0.55,
            Pose::Crawl => 0.35,
            // Sitting and riding hold the player in place.
            Pose::Sit | Pose::Ride => 0.0,
        }
    }

    /// Poses that pin the player: no walking and no jumping.
    pub(crate) fn is_seated(self) -> bool {
        matches!(self, Pose::Sit | Pose::Ride)
    }

    /// `pose_stage` value sent in `motion` bits 45..47.
    pub(crate) fn stage(self) -> u64 {
        match self {
            Pose::Stand | Pose::Swim => 0,
            Pose::Sit => 1,
            Pose::Crawl => 2,
            Pose::Ride => 3,
        }
    }

    /// Primary flags (bits 8..15) for the pose.
    fn primary_flags(self) -> u64 {
        match self {
            // Sneaking is the verified wire flag that lowers the body; crawl
            // uses it so clients that only know the official flags still see
            // a difference.
            Pose::Crawl => MOTION_FLAG_SNEAKING,
            _ => 0,
        }
    }

    /// Decode a relayed `motion` u64 back into a pose, inverting
    /// [`pack_motion`]. Unknown/zero motions decode as standing.
    pub(crate) fn from_motion(motion: u64) -> Self {
        let flags = (motion >> 8) & 0xFF;
        let flags2 = (motion >> MOTION2_SHIFT) & 0x3F;
        let stage = (flags2 >> (MOTION2_STAGE_SHIFT - MOTION2_SHIFT)) & 0x7;
        match stage {
            1 => Pose::Sit,
            2 => Pose::Crawl,
            3 => Pose::Ride,
            _ if flags2 & MOTION2_SWIMMING != 0 => Pose::Swim,
            _ if flags & MOTION_FLAG_SNEAKING != 0 => Pose::Crawl,
            _ => Pose::Stand,
        }
    }
}

/// Encode elapsed milliseconds the way the official encoder does:
/// `(ms % 65535) + 1` in the high 16 bits.
pub(crate) fn motion_time_code(elapsed_ms: f64) -> u64 {
    let ms = elapsed_ms.max(0.0) as u64;
    (ms % 65535) + 1
}

/// Pack the parts of the Motion struct this client knows into `motion`.
///
/// `pitch` is the camera pitch in radians; it is rounded and clamped to
/// -90..90 degrees for the signed byte at bits 16..23.
pub(crate) fn pack_motion(
    pose: Pose,
    pitch: f32,
    flying: bool,
    on_ground: bool,
    elapsed_ms: f64,
) -> u64 {
    let pitch_deg = pitch
        .to_degrees()
        .round()
        .clamp(MOTION_MIN_PITCH, MOTION_MAX_PITCH) as i8 as u8;

    let mut flags2 = 0u64;
    if !on_ground {
        flags2 |= MOTION2_AIRBORNE;
    }
    if flying {
        flags2 |= MOTION2_FLYING;
    }
    if pose == Pose::Swim {
        flags2 |= MOTION2_SWIMMING;
    }
    flags2 |= (pose.stage() & 0x7) << (MOTION2_STAGE_SHIFT - MOTION2_SHIFT);

    (motion_time_code(elapsed_ms) << 48)
        | (pose.primary_flags() << 8)
        | (u64::from(pitch_deg) << 16)
        | ((flags2 & 0x3F) << MOTION2_SHIFT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_pose_and_aliases() {
        assert_eq!(Pose::parse("stand"), Some(Pose::Stand));
        assert_eq!(Pose::parse(" OFF "), Some(Pose::Stand));
        assert_eq!(Pose::parse("sit"), Some(Pose::Sit));
        assert_eq!(Pose::parse("Swimming"), Some(Pose::Swim));
        assert_eq!(Pose::parse("crawl"), Some(Pose::Crawl));
        assert_eq!(Pose::parse("riding"), Some(Pose::Ride));
        assert_eq!(Pose::parse("dance"), None);
        assert_eq!(Pose::names(), "stand sit swim crawl ride");
    }

    #[test]
    fn seated_poses_stop_movement() {
        assert!(Pose::Sit.is_seated());
        assert!(Pose::Ride.is_seated());
        assert!(!Pose::Stand.is_seated());
        assert_eq!(Pose::Sit.speed_scale(), 0.0);
        assert!(Pose::Crawl.speed_scale() < Pose::Stand.speed_scale());
        assert!(Pose::Crawl.eye_height() < Pose::Stand.eye_height());
    }

    #[test]
    fn time_code_wraps_and_never_underflows() {
        assert_eq!(motion_time_code(0.0), 1);
        assert_eq!(motion_time_code(1234.9), 1235);
        assert_eq!(motion_time_code(65535.0), 1);
        assert_eq!(motion_time_code(-5.0), 1);
    }

    #[test]
    fn motion_packs_pitch_and_flags() {
        let standing = pack_motion(Pose::Stand, 0.0, false, true, 0.0);
        assert_eq!(standing >> 48, 1, "time code lives in bits 48..63");
        assert_eq!((standing >> 42) & 0x3F, 0, "no flags while standing");

        let airborne = pack_motion(Pose::Stand, 0.0, false, false, 0.0);
        assert_eq!(airborne & (MOTION2_AIRBORNE << MOTION2_SHIFT), 1 << 42);

        let flying = pack_motion(Pose::Stand, 0.0, true, false, 0.0);
        assert_ne!(flying & (MOTION2_FLYING << MOTION2_SHIFT), 0);

        let swimming = pack_motion(Pose::Swim, 0.0, false, true, 0.0);
        assert_ne!(swimming & (MOTION2_SWIMMING << MOTION2_SHIFT), 0);

        // Sit/crawl/ride have no official bit, so they travel in the
        // documented stage extension (and crawl also sets the sneak flag).
        let stage = |pose| (pack_motion(pose, 0.0, false, false, 0.0) >> MOTION2_STAGE_SHIFT) & 0x7;
        assert_eq!(stage(Pose::Stand), 0);
        assert_eq!(stage(Pose::Swim), 0);
        assert_eq!(stage(Pose::Sit), 1);
        assert_eq!(stage(Pose::Crawl), 2);
        assert_eq!(stage(Pose::Ride), 3);
        let crawl = pack_motion(Pose::Crawl, 0.0, false, true, 0.0);
        assert_ne!(crawl & (MOTION_FLAG_SNEAKING << 8), 0);
        assert_eq!(standing & (MOTION_FLAG_SNEAKING << 8), 0);

        // Every pose produces a distinct wire motion and decodes back.
        let mut seen = std::collections::BTreeSet::new();
        for pose in Pose::ALL {
            let motion = pack_motion(pose, 0.0, false, true, 0.0);
            assert!(seen.insert(motion));
            assert_eq!(Pose::from_motion(motion), pose);
        }
        assert_eq!(
            Pose::from_motion(pack_motion(Pose::Crawl, 0.0, false, true, 0.0)),
            Pose::Crawl
        );
        assert_eq!(Pose::from_motion(0), Pose::Stand);

        // Pitch is stored as a signed degree byte at bits 16..23.
        let level = pack_motion(Pose::Stand, 0.0, false, true, 0.0);
        assert_eq!((level >> 16) & 0xFF, 0);
        let down = pack_motion(Pose::Stand, -1.0, false, true, 0.0);
        assert_eq!((down >> 16) & 0xFF, (-57i8) as u8 as u64);
        let clamped = pack_motion(Pose::Stand, 3.0, false, true, 0.0);
        assert_eq!((clamped >> 16) & 0xFF, 90);
    }
}
