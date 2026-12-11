//! The command groups about what the player sees and what stays on disk: the camera, shapes on the ground and the
//! records saved with the city.

use std::borrow::Cow;

use crate::attachment::Holder;
use crate::camera::{CameraLens, CameraLimits, CameraMode, CameraPose, SunPath};
use crate::ground::GroundShape;
use crate::render::RenderHint;
use crate::wire::{Wire, WireError, wire_enum};

/// The free camera, the inputs of the mod shaders, the cursor and the render hints.
#[derive(Clone, PartialEq, Debug)]
pub enum CameraCommand {
    /// Switches the city view between the game's camera and the free 3D camera. Needs the `camera` capability.
    /// When the mod that turned the free camera on is disabled or unloaded, the host turns the game's camera back.
    SetMode(CameraMode),
    /// Sets the free camera's pose (cancels a running animation). Needs `camera`; a pose that is not a number is
    /// dropped and the renderer clamps the rest to its limits.
    SetPose(CameraPose),
    /// Sets the free camera's lens. Needs `camera`; dropped when not a number.
    SetLens(CameraLens),
    /// Sets the free camera's pose limits. Needs `camera`; dropped when not a number.
    SetLimits(CameraLimits),
    /// Moves the free camera to `pose` over `seconds` (eased). Needs `camera`; the host pulls `seconds` into
    /// `0..=camera::CAMERA_ANIMATION_SECONDS` and drops a value that is not a number.
    AnimateTo { pose: CameraPose, seconds: f32 },
    /// Sets one of the 16 parameters (`index`) the mod shaders read in the frame block; `slot` is the
    /// `[[shader]]` slot it is meant for (`camera::SHADER_SLOTS`). Needs the `shaders` capability; dropped when
    /// out of range or not a number.
    SetShaderParam { slot: u8, index: u8, value: [f32; 4] },
    /// Puts the sun of the mod shaders and of their shadow map on a daily path the host follows by the game's
    /// visual clock ([`SunPath`]); `None` gives back the game's own fixed sun. Needs the `shaders` capability; the
    /// host drops a path with a value that is not a number and clamps the rest ([`SunPath::clamped`]), and gives the
    /// game's sun back when the mod that set the path is disabled or unloaded.
    SetSunPath(Option<SunPath>),
    /// Locks and hides the cursor over the city view (a middle-drag orbit) or gives it back. Needs `camera` or
    /// `ui`; the host gives the cursor back by itself when the mod that captured it is disabled or unloaded.
    SetCursorCapture(bool),
    /// A hint about drawing and pacing; the host checks the mod's `render-hints` capability and clamps the value
    /// ([`RenderHint::clamped`]) before anything uses it.
    SetRenderHint(RenderHint),
}

/// Shapes painted on the ground. Needs the `terrain` capability.
#[derive(Clone, PartialEq, Debug)]
pub enum GroundCommand {
    /// Adds or replaces (same `id`, the mod's own numbering) a shape; the host drops a shape that fails
    /// [`GroundShape::check`] or passes a per-mod limit ([`crate::ground::MAX_GROUND_SHAPES`],
    /// [`crate::ground::MAX_MOD_VERTICES`]), and removes the mod's shapes when the mod is disabled or unloaded and
    /// when the city closes.
    SetShape { id: u32, shape: GroundShape },
    /// Removes one of the mod's shapes; nothing happens for an `id` it does not have.
    ClearShape { id: u32 },
    /// Removes all of the mod's shapes.
    ClearShapes,
}

/// Records saved with the city. Needs the `persistence` capability.
#[derive(Clone, PartialEq, Debug)]
pub enum StorageCommand {
    /// Saves a record of the calling mod on a holder, replacing the one it had.
    ///
    /// The name is borrowed when a native mod's `AttachmentType` (a `static`) queues it, and owned when it comes
    /// off the wire from a guest: the host never makes a guest-chosen string `'static`, so a guest cannot grow
    /// the host's memory by sending names.
    SetAttachment { holder: Holder, name: Cow<'static, str>, bytes: Vec<u8> },
    /// Removes the record of the calling mod on a holder.
    ClearAttachment { holder: Holder, name: Cow<'static, str> },
    /// Asks the game to save the open city in place, atomically, without leaving it. Honoured in live play only:
    /// a deterministic run ignores it.
    RequestAutoSave,
}

wire_enum!(CameraCommand {
    0 => SetMode(mode),
    1 => SetPose(pose),
    2 => SetLens(lens),
    3 => SetLimits(limits),
    4 => AnimateTo { pose, seconds },
    5 => SetShaderParam { slot, index, value },
    6 => SetSunPath(path),
    7 => SetCursorCapture(on),
    8 => SetRenderHint(hint),
});
wire_enum!(GroundCommand { 0 => SetShape { id, shape }, 1 => ClearShape { id }, 2 => ClearShapes });

impl Wire for StorageCommand {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            StorageCommand::SetAttachment { holder, name, bytes } => {
                out.push(0);
                holder.encode(out);
                crate::wire::encode_str(name, out);
                bytes.encode(out);
            }
            StorageCommand::ClearAttachment { holder, name } => {
                out.push(1);
                holder.encode(out);
                crate::wire::encode_str(name, out);
            }
            StorageCommand::RequestAutoSave => out.push(2),
        }
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        match u8::decode(input)? {
            0 => {
                let holder = Holder::decode(input)?;
                // Owned: the name lives as long as the command and no longer (no intern table to grow).
                let name = Cow::Owned(String::decode(input)?);
                Ok(StorageCommand::SetAttachment { holder, name, bytes: Vec::decode(input)? })
            }
            1 => {
                let holder = Holder::decode(input)?;
                Ok(StorageCommand::ClearAttachment { holder, name: Cow::Owned(String::decode(input)?) })
            }
            2 => Ok(StorageCommand::RequestAutoSave),
            tag => Err(WireError::BadTag(tag)),
        }
    }
}
