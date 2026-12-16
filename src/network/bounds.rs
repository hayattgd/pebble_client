/// Wire coordinate bounds for the joined realm.
///
/// Wire positions never carry a negative component: `x`/`z` wrap modulo the
/// realm's size and `y` is capped. **No packet announces the bounds** — they
/// differ per realm, per dimension and even per account (observed: `qwen`'s
/// home realm wraps at 384 while another account can walk past that limit),
/// so the caller supplies them (`--world-size`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RealmBounds {
    /// Horizontal wrap size: wire x lives in `0..size_x`, z in `0..size_z`.
    pub size_x: i32,
    pub size_z: i32,
    /// Inclusive vertical cap; y clamps, never wraps.
    pub max_y: i32,
}

impl RealmBounds {
    /// Square horizontal bounds with the observed y cap of 128.
    pub const fn square(size: i32) -> Self {
        Self {
            size_x: size,
            size_z: size,
            max_y: 128,
        }
    }

    /// Local signed position → wire position.
    ///
    /// Returns `None` when `y` is outside `0..=max_y`: the wire cannot
    /// represent it, so the edit is dropped rather than sent to a wrong cell.
    pub(crate) fn to_wire(self, position: [i32; 3]) -> Option<[i32; 3]> {
        if !(0..=self.max_y).contains(&position[1]) {
            return None;
        }
        Some([
            position[0].rem_euclid(self.size_x),
            position[1],
            position[2].rem_euclid(self.size_z),
        ])
    }

    /// Wire position → local signed position.
    ///
    /// Values past half the wrap are mapped negative, so a cell cluster stays
    /// contiguous around the origin instead of jumping across the world.
    pub(crate) fn from_wire(self, position: [i32; 3]) -> [i32; 3] {
        [
            unwrap_axis(position[0], self.size_x),
            position[1],
            unwrap_axis(position[2], self.size_z),
        ]
    }

    /// Local pose → wire pose: horizontal wrap, vertical clamp.
    pub(crate) fn pose_to_wire(self, position: [f32; 3]) -> [f32; 3] {
        [
            position[0].rem_euclid(self.size_x as f32),
            position[1].clamp(0.0, self.max_y as f32),
            position[2].rem_euclid(self.size_z as f32),
        ]
    }

    /// Wire pose → local pose (the inverse of [`Self::pose_to_wire`] for the
    /// horizontal axes; `y` is authoritative and never wrapped).
    pub(crate) fn pose_from_wire(self, position: [f32; 3]) -> [f32; 3] {
        [
            unwrap_axis_f32(position[0], self.size_x),
            position[1],
            unwrap_axis_f32(position[2], self.size_z),
        ]
    }
}

/// Map a wire axis value into the signed range around the origin.
fn unwrap_axis(value: i32, size: i32) -> i32 {
    if value >= size / 2 {
        value - size
    } else {
        value
    }
}

/// Float variant of [`unwrap_axis`] (poses carry fractional coordinates).
fn unwrap_axis_f32(value: f32, size: i32) -> f32 {
    if value >= size as f32 / 2.0 {
        value - size as f32
    } else {
        value
    }
}
