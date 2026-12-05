//! Streamline DLSS quality modes and camera Constants builder (no SDK DLL required to test).

use super::abi;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dlaa,
    Quality,
    Balanced,
    Performance,
    UltraPerformance,
}

impl Mode {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "dlaa" | "native" => Self::Dlaa,
            "quality" => Self::Quality,
            "balanced" => Self::Balanced,
            "performance" => Self::Performance,
            "ultraperformance" | "ultra-performance" | "ultra_performance" => Self::UltraPerformance,
            _ => return None,
        })
    }

    pub fn sl_mode(self) -> u32 {
        match self {
            Self::Dlaa => abi::DLSS_DLAA,
            Self::Quality => abi::DLSS_MAX_QUALITY,
            Self::Balanced => abi::DLSS_BALANCED,
            Self::Performance => abi::DLSS_MAX_PERFORMANCE,
            Self::UltraPerformance => abi::DLSS_ULTRA_PERFORMANCE,
        }
    }

    pub fn scale(self) -> f32 {
        match self {
            Self::Dlaa => 1.0,
            Self::Quality => 2.0 / 3.0,
            Self::Balanced => 0.58,
            Self::Performance => 0.5,
            Self::UltraPerformance => 1.0 / 3.0,
        }
    }

    pub fn render_size(self, output: [u32; 2]) -> [u32; 2] {
        output.map(|v| (v as f32 * self.scale()) as u32)
    }

    pub fn of_size(size: [u32; 2], output: [u32; 2]) -> Option<Self> {
        [Self::Dlaa, Self::Quality, Self::Balanced, Self::Performance, Self::UltraPerformance]
            .into_iter()
            .find(|m| m.render_size(output).iter().zip(size).all(|(a, b)| a.abs_diff(b) <= 1))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dlaa => "DLAA",
            Self::Quality => "QUALITY",
            Self::Balanced => "BALANCED",
            Self::Performance => "PERFORMANCE",
            Self::UltraPerformance => "ULTRA PERF",
        }
    }
}

pub fn preset_from_env() -> u32 {
    match std::env::var("VICTORY_DLSS_PRESET").unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "a" => 1,
        "b" => 2,
        "c" => 3,
        "d" => 4,
        "e" => 5,
        "f" => 6,
        "g" => 7,
        "h" => 8,
        "i" => 9,
        "j" => 10,
        "k" => 11,
        "l" => 12,
        "m" => 13,
        _ => 0,
    }
}

pub struct CameraInput {
    pub jitter: [f32; 2],
    pub motion_scale: [f32; 2],
    pub render: [u32; 2],
    pub output: [u32; 2],
    pub near: f32,
    pub far: f32,
    pub fov_y: f32,
    pub reset: bool,
    pub flags: u32,
}

const FLAG_MV_JITTERED: u32 = 1 << 2;
const FLAG_DEPTH_INVERTED: u32 = 1 << 3;
const FLAG_LOW_RES_MV: u32 = 1 << 0;

const EYE4: abi::Float4x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

pub fn build_constants(cam: &CameraInput) -> abi::Constants {
    let rw = cam.render[0].max(1) as f32;
    let rh = cam.render[1].max(1) as f32;
    let ow = cam.output[0].max(1) as f32;
    let oh = cam.output[1].max(1) as f32;
    let mv_scale = [
        if cam.motion_scale[0].abs() > 1e-6 { cam.motion_scale[0] / rw } else { 1.0 },
        if cam.motion_scale[1].abs() > 1e-6 { cam.motion_scale[1] / rh } else { 1.0 },
    ];
    let depth_inverted = cam.flags & FLAG_DEPTH_INVERTED != 0;
    let mv_low_res = cam.flags & FLAG_LOW_RES_MV != 0;
    let mv_jittered = cam.flags & FLAG_MV_JITTERED != 0;
    abi::Constants {
        base: abi::BaseStructure::new(abi::CONSTANTS, 2),
        camera_view_to_clip: EYE4,
        clip_to_camera_view: EYE4,
        clip_to_lens_clip: EYE4,
        clip_to_prev_clip: EYE4,
        prev_clip_to_clip: EYE4,
        jitter_offset: cam.jitter,
        mvec_scale: mv_scale,
        camera_pinhole_offset: [0.0, 0.0],
        camera_pos: [0.0, 0.0, 0.0],
        camera_up: [0.0, 1.0, 0.0],
        camera_right: [1.0, 0.0, 0.0],
        camera_fwd: [0.0, 0.0, 1.0],
        camera_near: cam.near.max(0.01),
        camera_far: cam.far.max(cam.near + 1.0),
        camera_fov: cam.fov_y.max(0.1),
        camera_aspect_ratio: ow / oh,
        motion_vectors_invalid_value: abi::INVALID_FLOAT,
        depth_inverted: abi::boolean(depth_inverted),
        camera_motion_included: abi::FALSE,
        motion_vectors_3d: abi::FALSE,
        reset: abi::boolean(cam.reset),
        orthographic_projection: abi::FALSE,
        motion_vectors_dilated: abi::boolean(!mv_low_res),
        motion_vectors_jittered: abi::boolean(mv_jittered),
        min_relative_linear_depth_object_separation: 40.0,
    }
}
