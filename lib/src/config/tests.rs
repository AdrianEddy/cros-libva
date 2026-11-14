// Copyright 2026 The ChromiumOS Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! `Config::query_surface_attributes` against stand-ins for the libva calls it reaches, under
//! Miri, which reports a write through a pointer that does not permit one (such as a pointer made
//! from a shared reference) as undefined behaviour. No device is needed, but the bindings are
//! still generated from libva's headers:
//!
//! `cargo +nightly miri test --target x86_64-unknown-linux-gnu --lib config::tests`

use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::raw::c_uint;

use crate::bindings;
use crate::bindings::VASurfaceAttribType::{
    VASurfaceAttribMaxHeight, VASurfaceAttribMaxWidth, VASurfaceAttribMinWidth,
    VASurfaceAttribPixelFormat,
};
use crate::Config;
use crate::Display;
use crate::GenericValue;

/// The display the stand-ins answer for: an opaque handle, compared and never dereferenced.
const DISPLAY: bindings::VADisplay = std::ptr::dangling_mut();

/// A config whose count query states exactly the number of attributes its fill writes.
const EXACT: bindings::VAConfigID = 1;

/// A config whose count query states more attributes than its fill writes, as va.h allows: on
/// output `num_attribs` is "the number of elements actually filled".
const OVERSTATED: bindings::VAConfigID = 2;

/// The attributes of both configs, as `(type, integer value)`, in the order the fill writes them.
const ATTRIBUTES: [(bindings::VASurfaceAttribType::Type, i32); 4] = [
    (VASurfaceAttribPixelFormat, bindings::VA_FOURCC_NV12 as i32),
    (VASurfaceAttribPixelFormat, bindings::VA_FOURCC_P010 as i32),
    (VASurfaceAttribMinWidth, 16),
    (VASurfaceAttribMaxWidth, 4096),
];

const SUCCESS: bindings::VAStatus = bindings::VA_STATUS_SUCCESS as bindings::VAStatus;

/// `vaQuerySurfaceAttributes` as va.h specifies it: with no list it writes the number of
/// attributes to allocate; with a list it writes the attributes and their number, or the number
/// needed and `VA_STATUS_ERROR_MAX_NUM_EXCEEDED` when the list is too short.
#[no_mangle]
unsafe extern "C" fn vaQuerySurfaceAttributes(
    dpy: bindings::VADisplay,
    config: bindings::VAConfigID,
    attrib_list: *mut bindings::VASurfaceAttrib,
    num_attribs: *mut c_uint,
) -> bindings::VAStatus {
    if dpy != DISPLAY {
        return bindings::VA_STATUS_ERROR_INVALID_DISPLAY as _;
    }
    let filled = ATTRIBUTES.len() as c_uint;
    let stated = match config {
        EXACT => filled,
        OVERSTATED => filled + 3,
        _ => return bindings::VA_STATUS_ERROR_INVALID_CONFIG as _,
    };
    if attrib_list.is_null() {
        // SAFETY: the caller hands over `num_attribs` for this call to write.
        unsafe { num_attribs.write(stated) };
        return SUCCESS;
    }
    // SAFETY: as above; on input it holds the number of elements `attrib_list` has room for.
    if unsafe { num_attribs.read() } < filled {
        unsafe { num_attribs.write(filled) };
        return bindings::VA_STATUS_ERROR_MAX_NUM_EXCEEDED as _;
    }
    for (i, &(type_, value)) in ATTRIBUTES.iter().enumerate() {
        let attribute = bindings::VASurfaceAttrib {
            type_,
            flags: bindings::VA_SURFACE_ATTRIB_GETTABLE,
            value: bindings::VAGenericValue::from(value),
        };
        // SAFETY: `attrib_list` has room for `*num_attribs` elements, which is at least `filled`.
        unsafe { attrib_list.add(i).write(attribute) };
    }
    // SAFETY: as for the count query.
    unsafe { num_attribs.write(filled) };
    SUCCESS
}

/// `vaDestroyConfig`, which dropping a `Config` calls.
#[no_mangle]
extern "C" fn vaDestroyConfig(
    dpy: bindings::VADisplay,
    config_id: bindings::VAConfigID,
) -> bindings::VAStatus {
    match (dpy == DISPLAY, config_id) {
        (false, _) => bindings::VA_STATUS_ERROR_INVALID_DISPLAY as _,
        (true, EXACT | OVERSTATED) => SUCCESS,
        (true, _) => bindings::VA_STATUS_ERROR_INVALID_CONFIG as _,
    }
}

/// `vaTerminate`, which dropping the last reference to a `Display` calls.
#[no_mangle]
extern "C" fn vaTerminate(dpy: bindings::VADisplay) -> bindings::VAStatus {
    if dpy == DISPLAY {
        SUCCESS
    } else {
        bindings::VA_STATUS_ERROR_INVALID_DISPLAY as _
    }
}

/// Config `id` of `DISPLAY`. A pipe stands in for the DRM device file the display keeps open.
fn config(id: bindings::VAConfigID) -> Config {
    let (reader, _writer) = std::io::pipe().expect("a pipe");
    let drm_file = File::from(OwnedFd::from(reader));
    Config {
        display: Display::for_mocked_libva(DISPLAY, drm_file),
        id,
    }
}

/// The integer a `GenericValue` holds.
fn integer(value: GenericValue) -> i32 {
    match value {
        GenericValue::Integer(i) => i,
        other => panic!("not an integer: {other:?}"),
    }
}

#[test]
fn the_attributes_are_the_ones_the_driver_fills() {
    let attributes = config(EXACT).query_surface_attributes().unwrap();
    let pairs: Vec<_> = attributes
        .into_iter()
        .map(|a| (a.type_, integer(GenericValue::try_from(a.value).unwrap())))
        .collect();
    assert_eq!(pairs, ATTRIBUTES);
}

#[test]
fn a_count_the_fill_lowers_is_the_number_of_attributes() {
    let attributes = config(OVERSTATED).query_surface_attributes().unwrap();
    assert_eq!(attributes.len(), ATTRIBUTES.len());
}

#[test]
fn attributes_are_read_by_type() {
    let mut config = config(EXACT);
    let mut read = |type_| -> Vec<i32> {
        let values = config.query_surface_attributes_by_type(type_).unwrap();
        values.into_iter().map(integer).collect()
    };
    let formats = [bindings::VA_FOURCC_NV12, bindings::VA_FOURCC_P010].map(|f| f as i32);
    assert_eq!(read(VASurfaceAttribPixelFormat), formats);
    assert_eq!(read(VASurfaceAttribMinWidth), [16]);
    assert!(read(VASurfaceAttribMaxHeight).is_empty());
}
