// Copyright 2025 The ChromiumOS Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Wrappers around `VAProcPipeline` types.

use crate::bindings;
use std::{marker::PhantomData, ptr};

/// Wrapper over the `VABlendState` ffi type.
pub struct BlendState(bindings::VABlendState);

impl BlendState {
    /// Creates the bindgen field
    pub fn new(flags: u32, global_alpha: f32, min_luma: f32, max_luma: f32) -> Self {
        Self(bindings::VABlendState {
            flags,
            global_alpha,
            min_luma,
            max_luma,
        })
    }
}

/// Wrapper over the `VAProcColorProperties` ffi type.
pub struct ProcColorProperties(bindings::VAProcColorProperties);

impl ProcColorProperties {
    /// Creates the bindgen field
    pub fn new(
        chroma_sample_location: u8,
        color_range: u8,
        colour_primaries: u8,
        transfer_characteristics: u8,
        matrix_coefficients: u8,
    ) -> Self {
        Self(bindings::VAProcColorProperties {
            chroma_sample_location,
            color_range,
            colour_primaries,
            transfer_characteristics,
            matrix_coefficients,
            reserved: Default::default(),
        })
    }
}

impl Default for ProcColorProperties {
    fn default() -> Self {
        Self::new(0, 0, 0, 0, 0)
    }
}

/// An HDR metadata record and the HDR10 metadata it points at, in one allocation.
struct Hdr10Record {
    record: bindings::VAHdrMetaData,
    hdr10: bindings::VAHdrMetaDataHDR10,
}

/// Wrapper over the `VAHdrMetaData` ffi type: an HDR metadata record and the metadata its
/// `metadata` pointer names, in one heap allocation the wrapper owns, so both keep their address
/// for as long as the wrapper lives, wherever the wrapper moves.
///
/// The allocation is held by a raw pointer, not a `Box`: the record points into it, and moving a
/// `Box` asserts unique access to what it owns, which would invalidate that pointer.
pub struct HdrMetaData(ptr::NonNull<Hdr10Record>);

impl HdrMetaData {
    /// An HDR10 record (`VAProcHighDynamicRangeMetadataHDR10`) owning `metadata`: the mastering
    /// display's colour volume (SMPTE ST 2086) and the content's light levels (CTA-861.3). The
    /// chromaticity coordinates are in units of 0.00002 (0 to 50000), the primaries in the order
    /// green, blue, red; the mastering display's luminances in units of 0.0001 cd/m²; the maximum
    /// content and frame-average light levels in cd/m².
    pub fn hdr10(metadata: bindings::VAHdrMetaDataHDR10) -> Self {
        let alloc = ptr::NonNull::from(Box::leak(Box::new(Hdr10Record {
            record: bindings::VAHdrMetaData {
                metadata_type:
                    bindings::_VAProcHighDynamicRangeMetadataType_VAProcHighDynamicRangeMetadataHDR10,
                metadata: ptr::null_mut(),
                metadata_size: std::mem::size_of::<bindings::VAHdrMetaDataHDR10>() as u32,
                reserved: Default::default(),
            },
            hdr10: metadata,
        })));
        let p = alloc.as_ptr();
        // SAFETY: `p` is the allocation just made, which nothing else points at yet.
        unsafe { (*p).record.metadata = (&raw mut (*p).hdr10).cast() };
        Self(alloc)
    }

    /// The record, at the address it keeps while the wrapper lives.
    fn record(&self) -> *mut bindings::VAHdrMetaData {
        // SAFETY: the allocation lives as long as `self`.
        unsafe { &raw mut (*self.0.as_ptr()).record }
    }

    /// Returns the inner FFI type. Useful for testing purposes.
    pub fn inner(&self) -> &bindings::VAHdrMetaData {
        // SAFETY: the allocation lives as long as `self`, and nothing writes to it after `hdr10`.
        unsafe { &*self.record() }
    }
}

impl Drop for HdrMetaData {
    fn drop(&mut self) {
        // SAFETY: the allocation came from `Box::leak` in `hdr10` and is freed only here.
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
    }
}

/// Wrapper over the `VAProcPipelineParameterBuffer` FFI type.
///
/// The structure points at data this wrapper owns (the regions, filters, references, blend
/// states, additional outputs, and the output HDR metadata record with the metadata it owns),
/// which the driver reads when the buffer is rendered: the [`Buffer`](crate::Buffer) made of it
/// keeps it for its own lifetime.
pub struct ProcPipelineParameterBuffer {
    c_params: Box<bindings::VAProcPipelineParameterBuffer>,

    // Fields that own the data for the pointers in `c_params`.
    surface_region: Option<Box<bindings::VARectangle>>,
    output_region: Option<Box<bindings::VARectangle>>,
    filters: Option<Vec<bindings::VABufferID>>,
    forward_references: Option<Vec<bindings::VASurfaceID>>,
    backward_references: Option<Vec<bindings::VASurfaceID>>,
    blend_state: Option<Vec<BlendState>>,
    additional_outputs: Option<Vec<bindings::VASurfaceID>>,
    output_hdr_metadata: Option<HdrMetaData>,
}

impl ProcPipelineParameterBuffer {
    /// Creates the wrapper.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        surface: bindings::VASurfaceID,
        surface_region: Option<bindings::VARectangle>,
        surface_color_standard: u8,
        output_region: Option<bindings::VARectangle>,
        output_background_color: u32,
        output_color_standard: u8,
        pipeline_flags: u32,
        filter_flags: u32,
        filters: Option<Vec<bindings::VABufferID>>,
        forward_references: Option<Vec<bindings::VASurfaceID>>,
        backward_references: Option<Vec<bindings::VASurfaceID>>,
        rotation_state: u32,
        blend_state: Option<Vec<BlendState>>,
        mirror_state: u32,
        additional_outputs: Option<Vec<bindings::VASurfaceID>>,
        input_surface_flag: u32,
        output_surface_flag: u32,
        input_color_properties: ProcColorProperties,
        output_color_properties: ProcColorProperties,
        processing_mode: u32,
        output_hdr_metadata: Option<HdrMetaData>,
    ) -> Self {
        let mut slf = Self {
            // SAFETY: The VA-API structures are C-compatible so zeroing is safe.
            c_params: Box::new(unsafe { std::mem::zeroed() }),
            surface_region: surface_region.map(Box::new),
            output_region: output_region.map(Box::new),
            filters,
            forward_references,
            backward_references,
            blend_state,
            additional_outputs,
            output_hdr_metadata,
        };

        slf.c_params = Box::new(bindings::VAProcPipelineParameterBuffer {
            surface,
            surface_region: slf
                .surface_region
                .as_deref()
                .map_or(ptr::null_mut(), |r| r as *const _ as *mut _),
            surface_color_standard: surface_color_standard as _,
            output_region: slf
                .output_region
                .as_deref()
                .map_or(ptr::null_mut(), |r| r as *const _ as *mut _),
            output_background_color,
            output_color_standard: output_color_standard as _,
            pipeline_flags,
            filter_flags,
            filters: slf
                .filters
                .as_deref()
                .map_or(ptr::null_mut(), |f| f.as_ptr() as *mut _),
            num_filters: slf.filters.as_ref().map_or(0, |f| f.len() as u32),
            forward_references: slf
                .forward_references
                .as_deref()
                .map_or(ptr::null_mut(), |r| r.as_ptr() as *mut _),
            num_forward_references: slf
                .forward_references
                .as_ref()
                .map_or(0, |f| f.len() as u32),
            backward_references: slf
                .backward_references
                .as_deref()
                .map_or(ptr::null_mut(), |r| r.as_ptr() as *mut _),
            num_backward_references: slf
                .backward_references
                .as_ref()
                .map_or(0, |b| b.len() as u32),
            rotation_state,
            blend_state: slf
                .blend_state
                .as_deref()
                .map_or(ptr::null(), |b| b.as_ptr() as *const bindings::VABlendState),
            mirror_state,
            additional_outputs: slf
                .additional_outputs
                .as_deref()
                .map_or(ptr::null_mut(), |a| a.as_ptr() as *mut _),
            num_additional_outputs: slf
                .additional_outputs
                .as_ref()
                .map_or(0, |a| a.len() as u32),
            input_surface_flag,
            output_surface_flag,
            input_color_properties: input_color_properties.0,
            output_color_properties: output_color_properties.0,
            processing_mode,
            // One record: libva reads `output_hdr_metadata` as a single `VAHdrMetaData`.
            output_hdr_metadata: slf
                .output_hdr_metadata
                .as_ref()
                .map_or(ptr::null_mut(), HdrMetaData::record),
            va_reserved: Default::default(),
        });

        slf
    }

    pub(crate) fn inner_mut(&mut self) -> &mut bindings::VAProcPipelineParameterBuffer {
        self.c_params.as_mut()
    }

    /// Returns the inner FFI type. Useful for testing purposes.
    pub fn inner(&self) -> &bindings::VAProcPipelineParameterBuffer {
        self.c_params.as_ref()
    }
}

#[cfg(test)]
mod tests;
