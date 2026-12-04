// Copyright 2025 The ChromiumOS Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! An HDR metadata record owns the metadata it points at, and a video-processing pipeline's
//! parameters point at the record they own. Host tests: no VA display.

use super::*;

/// HDR10 static metadata as SMPTE ST 2086 and CTA-861.3 state it: BT.2020 primaries (green,
/// blue, red) and the D65 white point in units of 0.00002, a 1000 cd/m² mastering display down
/// to 0.005 cd/m² in units of 0.0001 cd/m², MaxCLL 1000 and MaxFALL 400.
fn bt2020_hdr10() -> bindings::VAHdrMetaDataHDR10 {
    bindings::VAHdrMetaDataHDR10 {
        display_primaries_x: [8500, 6550, 35400],
        display_primaries_y: [39850, 2300, 14600],
        white_point_x: 15635,
        white_point_y: 16450,
        max_display_mastering_luminance: 10_000_000,
        min_display_mastering_luminance: 50,
        max_content_light_level: 1000,
        max_pic_average_light_level: 400,
        ..Default::default()
    }
}

const HDR10: bindings::VAProcHighDynamicRangeMetadataType =
    bindings::_VAProcHighDynamicRangeMetadataType_VAProcHighDynamicRangeMetadataHDR10;

/// The HDR10 metadata `record` points at.
fn hdr10_of(record: &bindings::VAHdrMetaData) -> &bindings::VAHdrMetaDataHDR10 {
    assert_eq!(record.metadata_type, HDR10);
    assert_eq!(
        record.metadata_size as usize,
        std::mem::size_of::<bindings::VAHdrMetaDataHDR10>()
    );
    assert!(!record.metadata.is_null());
    // SAFETY: an HDR10 record's `metadata` points at the `VAHdrMetaDataHDR10` its wrapper owns,
    // and the caller holds the wrapper for as long as it reads the result.
    unsafe { &*(record.metadata as *const bindings::VAHdrMetaDataHDR10) }
}

fn assert_bt2020_hdr10(metadata: &bindings::VAHdrMetaDataHDR10) {
    assert_eq!(metadata.display_primaries_x, [8500, 6550, 35400]);
    assert_eq!(metadata.display_primaries_y, [39850, 2300, 14600]);
    assert_eq!(
        (metadata.white_point_x, metadata.white_point_y),
        (15635, 16450)
    );
    assert_eq!(metadata.max_display_mastering_luminance, 10_000_000);
    assert_eq!(metadata.min_display_mastering_luminance, 50);
    assert_eq!(metadata.max_content_light_level, 1000);
    assert_eq!(metadata.max_pic_average_light_level, 400);
}

/// The record names the metadata the wrapper owns, before and after the wrapper moves, and keeps
/// its address when the wrapper moves (the pipeline parameters point at it): no caller-held bytes
/// are left to free before the driver reads them.
#[test]
fn an_hdr10_record_points_at_the_metadata_it_owns() {
    let metadata = HdrMetaData::hdr10(bt2020_hdr10());
    assert_bt2020_hdr10(hdr10_of(metadata.inner()));
    let record: *const bindings::VAHdrMetaData = metadata.inner();
    let moved = Box::new(metadata);
    assert!(
        ptr::eq(record, moved.inner()),
        "the record moved with the wrapper"
    );
    assert_bt2020_hdr10(hdr10_of(moved.inner()));
}

/// The pipeline parameters' `output_hdr_metadata` is the one record they were given, kept by
/// the parameters wherever they move (a `Buffer` keeps them until the render); none given is
/// SDR output, a null pointer.
#[test]
fn the_pipeline_parameters_point_at_the_output_record_they_own() {
    let params = |output_hdr_metadata| {
        ProcPipelineParameterBuffer::new(
            0,
            None,
            0,
            None,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            0,
            None,
            0,
            None,
            0,
            0,
            ProcColorProperties::default(),
            ProcColorProperties::default(),
            0,
            output_hdr_metadata,
        )
    };
    let hdr = Box::new(params(Some(HdrMetaData::hdr10(bt2020_hdr10()))));
    let record = hdr.inner().output_hdr_metadata;
    assert!(!record.is_null());
    // SAFETY: the record is the one the boxed parameters own, read while they live.
    assert_bt2020_hdr10(hdr10_of(unsafe { &*record }));

    assert!(params(None).inner().output_hdr_metadata.is_null());
}
