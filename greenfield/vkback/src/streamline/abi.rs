//! NVIDIA Streamline v2.14.16 Vulkan C ABI structures and SDK offset guarantees.
#![allow(dead_code)]

use std::ffi::{c_char, c_void};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StructType {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> StructType {
    StructType { data1, data2, data3, data4 }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BaseStructure {
    pub next: *mut BaseStructure,
    pub kind: StructType,
    pub version: usize,
}

impl BaseStructure {
    pub const fn new(kind: StructType, version: usize) -> Self {
        Self { next: std::ptr::null_mut(), kind, version }
    }
}

pub const RESOURCE: StructType = guid(0x3a9d_70cf, 0x2418, 0x4b72, [0x83, 0x91, 0x13, 0xf8, 0x72, 0x1c, 0x72, 0x61]);
pub const RESOURCE_TAG: StructType = guid(0x4c6a_5aad, 0xb445, 0x496c, [0x87, 0xff, 0x1a, 0xf3, 0x84, 0x5b, 0xe6, 0x53]);
pub const CONSTANTS: StructType = guid(0xdcd3_5ad7, 0x4e4a, 0x4bad, [0xa9, 0x0c, 0xe0, 0xc4, 0x9e, 0xb2, 0x3a, 0xfe]);
pub const VIEWPORT_HANDLE: StructType = guid(0x171b_6435, 0x9b3c, 0x4fc8, [0x99, 0x94, 0xfb, 0xe5, 0x25, 0x69, 0xaa, 0xa4]);
pub const ADAPTER_INFO: StructType = guid(0x0677_315f, 0xa746, 0x4492, [0x9f, 0x42, 0xcb, 0x61, 0x42, 0xc9, 0xc3, 0xd4]);
pub const DLSS_OPTIONS: StructType = guid(0x6ac8_26e4, 0x4c61, 0x4101, [0xa9, 0x2d, 0x63, 0x8d, 0x42, 0x10, 0x57, 0xb8]);
pub const DLSS_OPTIMAL_SETTINGS: StructType = guid(0xef1d_0957, 0xfd58, 0x4df7, [0xb5, 0x04, 0x8b, 0x69, 0xd8, 0xaa, 0x6b, 0x76]);
pub const VULKAN_INFO: StructType = guid(0x0eed_6fd5, 0x82cd, 0x43a9, [0xbd, 0xb5, 0x47, 0xa5, 0xba, 0x2f, 0x45, 0xd6]);

pub const FEATURE_DLSS: u32 = 0;

pub const BUFFER_DEPTH: u32 = 0;
pub const BUFFER_MOTION_VECTORS: u32 = 1;
pub const BUFFER_SCALING_INPUT_COLOR: u32 = 3;
pub const BUFFER_SCALING_OUTPUT_COLOR: u32 = 4;
pub const BUFFER_EXPOSURE: u32 = 13;
pub const BUFFER_BIAS_CURRENT_COLOR_HINT: u32 = 29;

pub const RESOURCE_TEX2D: u8 = 0;
pub const VALID_UNTIL_EVALUATE: u32 = 2;

pub const FALSE: u8 = 0;
pub const TRUE: u8 = 1;
pub const INVALID_FLOAT: f32 = f32::MAX;

pub const DLSS_OFF: u32 = 0;
pub const DLSS_MAX_PERFORMANCE: u32 = 1;
pub const DLSS_BALANCED: u32 = 2;
pub const DLSS_MAX_QUALITY: u32 = 3;
pub const DLSS_ULTRA_PERFORMANCE: u32 = 4;
pub const DLSS_ULTRA_QUALITY: u32 = 5;
pub const DLSS_DLAA: u32 = 6;

pub const fn boolean(value: bool) -> u8 {
    if value { TRUE } else { FALSE }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Resource {
    pub base: BaseStructure,
    pub kind: u8,
    pub native: *mut c_void,
    pub memory: *mut c_void,
    pub view: *mut c_void,
    pub state: u32,
    pub width: u32,
    pub height: u32,
    pub native_format: u32,
    pub mip_levels: u32,
    pub array_layers: u32,
    pub gpu_virtual_address: u64,
    pub flags: u32,
    pub usage: u32,
    pub internal_flags: u16,
    pub reserved: u16,
}

impl Resource {
    #[allow(clippy::too_many_arguments)]
    pub fn vk_tex2d(
        image: *mut c_void,
        memory: *mut c_void,
        view: *mut c_void,
        layout: u32,
        width: u32,
        height: u32,
        vk_format: u32,
        mips: u32,
        layers: u32,
        usage: u32,
    ) -> Self {
        Self {
            base: BaseStructure::new(RESOURCE, 1),
            kind: RESOURCE_TEX2D,
            native: image,
            memory,
            view,
            state: layout,
            width,
            height,
            native_format: vk_format,
            mip_levels: mips,
            array_layers: layers,
            gpu_virtual_address: 0,
            flags: 0,
            usage,
            internal_flags: 0,
            reserved: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extent {
    pub top: u32,
    pub left: u32,
    pub width: u32,
    pub height: u32,
}

impl Extent {
    pub const fn sized(size: [u32; 2]) -> Self {
        Self { top: 0, left: 0, width: size[0], height: size[1] }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ResourceTag {
    pub base: BaseStructure,
    pub resource: *mut Resource,
    pub kind: u32,
    pub lifecycle: u32,
    pub extent: Extent,
}

impl ResourceTag {
    pub fn new(resource: *mut Resource, kind: u32, lifecycle: u32, extent: Extent) -> Self {
        Self { base: BaseStructure::new(RESOURCE_TAG, 1), resource, kind, lifecycle, extent }
    }
}

pub type Float4x4 = [[f32; 4]; 4];

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Constants {
    pub base: BaseStructure,
    pub camera_view_to_clip: Float4x4,
    pub clip_to_camera_view: Float4x4,
    pub clip_to_lens_clip: Float4x4,
    pub clip_to_prev_clip: Float4x4,
    pub prev_clip_to_clip: Float4x4,
    pub jitter_offset: [f32; 2],
    pub mvec_scale: [f32; 2],
    pub camera_pinhole_offset: [f32; 2],
    pub camera_pos: [f32; 3],
    pub camera_up: [f32; 3],
    pub camera_right: [f32; 3],
    pub camera_fwd: [f32; 3],
    pub camera_near: f32,
    pub camera_far: f32,
    pub camera_fov: f32,
    pub camera_aspect_ratio: f32,
    pub motion_vectors_invalid_value: f32,
    pub depth_inverted: u8,
    pub camera_motion_included: u8,
    pub motion_vectors_3d: u8,
    pub reset: u8,
    pub orthographic_projection: u8,
    pub motion_vectors_dilated: u8,
    pub motion_vectors_jittered: u8,
    pub min_relative_linear_depth_object_separation: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ViewportHandle {
    pub base: BaseStructure,
    pub value: u32,
}

impl ViewportHandle {
    pub const fn new(value: u32) -> Self {
        Self { base: BaseStructure::new(VIEWPORT_HANDLE, 1), value }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DlssOptions {
    pub base: BaseStructure,
    pub mode: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub sharpness: f32,
    pub pre_exposure: f32,
    pub exposure_scale: f32,
    pub color_buffers_hdr: u8,
    pub indicator_invert_axis_x: u8,
    pub indicator_invert_axis_y: u8,
    pub dlaa_preset: u32,
    pub quality_preset: u32,
    pub balanced_preset: u32,
    pub performance_preset: u32,
    pub ultra_performance_preset: u32,
    pub ultra_quality_preset: u32,
    pub use_auto_exposure: u8,
    pub alpha_upscaling_enabled: u8,
}

impl DlssOptions {
    pub fn new(mode: u32, output: [u32; 2], preset: u32) -> Self {
        Self {
            base: BaseStructure::new(DLSS_OPTIONS, 3),
            mode,
            output_width: output[0],
            output_height: output[1],
            sharpness: 0.0,
            pre_exposure: 1.0,
            exposure_scale: 1.0,
            color_buffers_hdr: TRUE,
            indicator_invert_axis_x: FALSE,
            indicator_invert_axis_y: FALSE,
            dlaa_preset: preset,
            quality_preset: preset,
            balanced_preset: preset,
            performance_preset: preset,
            ultra_performance_preset: preset,
            ultra_quality_preset: preset,
            use_auto_exposure: FALSE,
            alpha_upscaling_enabled: FALSE,
        }
    }
}

pub type FrameToken = c_void;
pub type SlFreeResources = unsafe extern "C" fn(u32, *const ViewportHandle) -> i32;
pub type SlEvaluateFeature = unsafe extern "C" fn(u32, *const FrameToken, *const *const BaseStructure, u32, *mut c_void) -> i32;
pub type SlSetTagForFrame = unsafe extern "C" fn(*const FrameToken, *const ViewportHandle, *const ResourceTag, u32, *mut c_void) -> i32;
pub type SlSetConstants = unsafe extern "C" fn(*const Constants, *const FrameToken, *const ViewportHandle) -> i32;
pub type SlGetFeatureFunction = unsafe extern "C" fn(u32, *const c_char, *mut *mut c_void) -> i32;
pub type SlGetNewFrameToken = unsafe extern "C" fn(*mut *mut FrameToken, *const u32) -> i32;
pub type SlDlssSetOptions = unsafe extern "C" fn(*const ViewportHandle, *const DlssOptions) -> i32;

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn vk_streamline_abi_matches_sdk_2_14() {
        assert_eq!(size_of::<BaseStructure>(), 32);
        assert_eq!(size_of::<Resource>(), 112);
        assert_eq!(offset_of!(Resource, view), 56);
        assert_eq!(offset_of!(Resource, state), 64);
        assert_eq!(offset_of!(Resource, internal_flags), 104);
        assert_eq!(size_of::<ResourceTag>(), 64);
        assert_eq!(offset_of!(ResourceTag, extent), 48);
        assert_eq!(size_of::<Constants>(), 456);
        assert_eq!(offset_of!(Constants, jitter_offset), 352);
        assert_eq!(offset_of!(Constants, motion_vectors_jittered), 450);
        assert_eq!(size_of::<DlssOptions>(), 88);
        assert_eq!(offset_of!(DlssOptions, dlaa_preset), 60);
    }
}
