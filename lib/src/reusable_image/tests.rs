// Copyright 2026 The ChromiumOS Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! [`ReusableImage`] against a VA-API device: what a written and put image delivers to its
//! surface, and which surfaces `put` refuses. Ignored by default, as the crate's other hardware
//! tests are:
//!
//! `cargo test --lib reusable_image::tests -- --ignored`

use std::rc::Rc;

use crate::bindings;
use crate::Display;
use crate::Image;
use crate::ReusableImage;
use crate::Surface;

/// The size of every surface and image here.
const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;

/// A display of its own on the first DRM device that opens: each call opens another.
fn open_display() -> Rc<Display> {
    Display::open().expect("a VA-API device")
}

/// The display's NV12 image format.
fn nv12_format(display: &Display) -> bindings::VAImageFormat {
    display
        .query_image_formats()
        .unwrap()
        .into_iter()
        .find(|f| f.fourcc == bindings::VA_FOURCC_NV12)
        .expect("the NV12 image format")
}

/// An NV12 surface of `display`.
fn nv12_surface(display: &Rc<Display>) -> Surface<()> {
    let mut surfaces = display
        .create_surfaces(
            bindings::VA_RT_FORMAT_YUV420,
            Some(bindings::VA_FOURCC_NV12),
            WIDTH,
            HEIGHT,
            None,
            vec![()],
        )
        .unwrap();
    surfaces.pop().unwrap()
}

/// The byte the test writes at `(x, y)` of NV12 plane `plane` (luma 0, interleaved chroma 1):
/// different in every row, column and plane, so a plane or row left unwritten or misplaced
/// shows.
fn pattern(plane: usize, x: usize, y: usize) -> u8 {
    (x * 7 + y * 13 + plane * 101) as u8
}

/// The bytes per row and the rows of each NV12 plane at the test's size.
const PLANES: [(usize, usize); 2] = [
    (WIDTH as usize, HEIGHT as usize),
    (WIDTH as usize, HEIGHT as usize / 2),
];

#[test]
// Ignore this test by default as it requires libva-compatible hardware.
#[ignore]
fn a_written_image_put_into_its_surface_reads_back() {
    let display = open_display();
    let format = nv12_format(&display);
    let surface = nv12_surface(&display);
    let mut image = ReusableImage::create(&display, format, WIDTH, HEIGHT).unwrap();
    let layout = *image.image();

    let mut mapping = image.map_write().unwrap();
    let data = mapping.as_mut();
    for (plane, &(row_bytes, rows)) in PLANES.iter().enumerate() {
        let (offset, pitch) = (
            layout.offsets[plane] as usize,
            layout.pitches[plane] as usize,
        );
        for y in 0..rows {
            let row = &mut data[offset + y * pitch..][..row_bytes];
            for (x, byte) in row.iter_mut().enumerate() {
                *byte = pattern(plane, x, y);
            }
        }
    }
    mapping.unmap().unwrap();
    image.put(&surface).unwrap();
    surface.sync().unwrap();

    let read = Image::create_from(&surface, format, (WIDTH, HEIGHT), (WIDTH, HEIGHT)).unwrap();
    let read_layout = *read.image();
    let data = read.as_ref();
    for (plane, &(row_bytes, rows)) in PLANES.iter().enumerate() {
        let (offset, pitch) = (
            read_layout.offsets[plane] as usize,
            read_layout.pitches[plane] as usize,
        );
        for y in 0..rows {
            let row = &data[offset + y * pitch..][..row_bytes];
            for (x, &byte) in row.iter().enumerate() {
                assert_eq!(byte, pattern(plane, x, y), "plane {plane}, x {x}, y {y}");
            }
        }
    }
}

#[test]
// Ignore this test by default as it requires libva-compatible hardware.
#[ignore]
fn put_refuses_a_surface_of_another_display() {
    let first = open_display();
    let second = open_display();
    // A driver numbers each display's objects on their own, so the first surface of each
    // display is apt to have the same ID: without the check, the put into `other` would reach
    // the driver as one into `own` (or into another object of `first` with that ID).
    let own = nv12_surface(&first);
    let other = nv12_surface(&second);
    eprintln!("surface IDs: own {}, other {}", own.id(), other.id());
    let image = ReusableImage::create(&first, nv12_format(&first), WIDTH, HEIGHT).unwrap();

    image
        .put(&own)
        .expect("a surface of the image's own display");
    let refused = image.put(&other).expect_err("a surface of another display");
    assert_eq!(
        refused.va_status(),
        bindings::VA_STATUS_ERROR_INVALID_SURFACE as bindings::VAStatus
    );
}
