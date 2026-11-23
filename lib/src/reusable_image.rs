// Copyright 2026 The ChromiumOS Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! A `VAImage` made once and mapped once per use, for a frame loop.
//!
//! [`Image`](crate::Image) maps its buffer when it is made and, for an image made with
//! `vaCreateImage`, reads the surface into it first and writes it back when dropped, without
//! reporting whether that write worked. An upload that runs on every frame wants none of that:
//! a [`ReusableImage`] is made once, its buffer is mapped for writing on each frame, and a made
//! image is written to its surface by [`ReusableImage::put`], which reports the driver's answer.
//! Nothing is allocated past the image's creation.

use std::any::Any;
use std::rc::Rc;

use crate::bindings;
use crate::va_check;
use crate::Display;
use crate::Surface;
use crate::SurfaceMemoryDescriptor;
use crate::VaError;

/// A `VAImage` that outlives any one mapping of its buffer: either made on a display
/// ([`Self::create`], `vaCreateImage`) and written to surfaces with [`Self::put`]
/// (`vaPutImage`), or a view on a surface's own memory ([`Self::derive`], `vaDeriveImage`),
/// which it keeps alive. Destroyed (`vaDestroyImage`) when dropped.
///
/// A derived image's memory is the surface's, so deriving one is `unsafe`: its caller takes on
/// the exclusive access to that memory that a mapping needs ([`Self::derive`]'s `# Safety`).
pub struct ReusableImage {
    display: Rc<Display>,
    image: bindings::VAImage,
    /// The surface a derived image views, held so it outlives the image.
    derived_from: Option<Rc<dyn Any>>,
}

impl ReusableImage {
    /// `vaCreateImage`: an image of `format` at `width` x `height` on `display`, with a buffer of
    /// its own.
    pub fn create(
        display: &Rc<Display>,
        mut format: bindings::VAImageFormat,
        width: u32,
        height: u32,
    ) -> Result<Self, VaError> {
        let width = i32::try_from(width)
            .map_err(|_| va_error(bindings::VA_STATUS_ERROR_INVALID_PARAMETER))?;
        let height = i32::try_from(height)
            .map_err(|_| va_error(bindings::VA_STATUS_ERROR_INVALID_PARAMETER))?;
        // An all-zero byte-pattern is a valid initial value for `VAImage`.
        let mut image: bindings::VAImage = Default::default();
        // Safe because `display` is a valid display and `image` receives the result.
        va_check(unsafe {
            bindings::vaCreateImage(display.handle(), &mut format, width, height, &mut image)
        })?;
        Ok(Self {
            display: Rc::clone(display),
            image,
            derived_from: None,
        })
    }

    /// `vaDeriveImage`: a view on `surface`'s own memory, which the image keeps alive. Fails
    /// (`VA_STATUS_ERROR_OPERATION_FAILED`, by `va.h`) where the driver cannot express the
    /// surface's memory as an image; put through a [created](Self::create) image there.
    ///
    /// # Safety
    ///
    /// A mapping of the returned image ([`Self::map_write`]) is a `&mut [u8]` over the surface's
    /// own memory, and nothing stops the surface, another image derived from it or an export of
    /// it from reaching that memory meanwhile. So while any mapping of the returned image lives,
    /// the caller ensures that:
    ///
    /// - no other CPU mapping of the surface's memory exists: no mapping of another image derived
    ///   from it (a `ReusableImage` or an [`Image`](crate::Image)), and no mapping of a DMA-BUF
    ///   exported from it;
    /// - nothing else reads or writes the surface's memory: no VA operation on the surface, and
    ///   no other device or API through an import of its export, is pending or runs. `va.h` asks
    ///   a client that accesses a surface directly to make sure it is not the target of
    ///   concurrent rendering, so before mapping, the caller syncs the surface
    ///   ([`Surface::sync`]) or otherwise knows that its last operation has completed; and it
    ///   unmaps before the surface is used again.
    pub unsafe fn derive<D: SurfaceMemoryDescriptor + 'static>(
        surface: &Rc<Surface<D>>,
    ) -> Result<Self, VaError> {
        let display = Rc::clone(surface.display());
        // An all-zero byte-pattern is a valid initial value for `VAImage`.
        let mut image: bindings::VAImage = Default::default();
        // Safe because `surface` is a valid surface of `display`.
        va_check(unsafe { bindings::vaDeriveImage(display.handle(), surface.id(), &mut image) })?;
        let derived_from: Rc<dyn Any> = Rc::clone(surface) as Rc<dyn Any>;
        Ok(Self {
            display,
            image,
            derived_from: Some(derived_from),
        })
    }

    /// The `VAImage`: its format, size, plane pitches and offsets.
    pub fn image(&self) -> &bindings::VAImage {
        &self.image
    }

    /// Whether this is a view on a surface's memory ([`Self::derive`]).
    pub fn is_derived(&self) -> bool {
        self.derived_from.is_some()
    }

    /// Map the image's buffer for writing. With libva 2.21 and up the driver is told
    /// (`vaMapBuffer2` with `VA_MAPBUFFER_FLAG_WRITE`), so a mapping of a surface's memory need
    /// not read it back first; below that, `vaMapBuffer` maps it for reading and writing. The
    /// buffer's earlier contents are therefore unspecified until written. The mapping unmaps
    /// when dropped; [`ImageWriteMapping::unmap`] does it and reports the driver's answer.
    pub fn map_write(&mut self) -> Result<ImageWriteMapping<'_>, VaError> {
        let mut addr = std::ptr::null_mut();
        let dpy = self.display.handle();
        #[cfg(libva_1_21_or_higher)]
        {
            let flags = bindings::VA_MAPBUFFER_FLAG_WRITE;
            // Safe because `self.image.buf` is the image's buffer, valid while `self` lives.
            va_check(unsafe { bindings::vaMapBuffer2(dpy, self.image.buf, &mut addr, flags) })?;
        }
        #[cfg(not(libva_1_21_or_higher))]
        {
            // Safe because `self.image.buf` is the image's buffer, valid while `self` lives.
            va_check(unsafe { bindings::vaMapBuffer(dpy, self.image.buf, &mut addr) })?;
        }
        // Safe because the driver mapped `data_size` bytes at `addr`, which stay mapped until
        // the mapping, which borrows `self` mutably, unmaps them. Nothing else reaches them: a
        // made image's buffer is its own, and for a derived one the caller of `derive` keeps
        // every other access to the surface's memory away while a mapping lives.
        let data = unsafe {
            std::slice::from_raw_parts_mut(addr as *mut u8, self.image.data_size as usize)
        };
        Ok(ImageWriteMapping {
            display: Rc::clone(&self.display),
            buf: self.image.buf,
            data,
            mapped: true,
        })
    }

    /// `vaPutImage`: the whole image, written to `surface` at its origin, scaled by nothing. The
    /// image must not be mapped, which the borrow of `self` ensures.
    ///
    /// `surface` must be a surface of the image's display: surface IDs are per display, so one of
    /// another display is refused with `VA_STATUS_ERROR_INVALID_SURFACE` before the driver sees
    /// it. A derived image may be put into another surface; put into the surface it views, the
    /// driver answers `VA_STATUS_ERROR_SURFACE_BUSY` (`va.h`).
    pub fn put<D: SurfaceMemoryDescriptor>(&self, surface: &Surface<D>) -> Result<(), VaError> {
        if surface.display().handle() != self.display.handle() {
            return Err(va_error(bindings::VA_STATUS_ERROR_INVALID_SURFACE));
        }
        let (width, height) = (u32::from(self.image.width), u32::from(self.image.height));
        // Safe because the image is a valid image of `self.display`, and `surface`, checked
        // above to be of the same display, a valid surface of it.
        va_check(unsafe {
            bindings::vaPutImage(
                self.display.handle(),
                surface.id(),
                self.image.image_id,
                0,
                0,
                width,
                height,
                0,
                0,
                width,
                height,
            )
        })
    }
}

impl Drop for ReusableImage {
    fn drop(&mut self) {
        // Safe because `self.image` is a valid image of `self.display`; a derived image is
        // destroyed before the surface it views is released.
        let status =
            unsafe { bindings::vaDestroyImage(self.display.handle(), self.image.image_id) };
        if let Err(e) = va_check(status) {
            log::warn!("vaDestroyImage({}) failed: {e}", self.image.image_id);
        }
    }
}

/// A mapping of a [`ReusableImage`]'s buffer for writing ([`ReusableImage::map_write`]): its
/// bytes, laid out as the image's `pitches` and `offsets` state. They are unspecified until
/// written, since the driver was told only of writes.
pub struct ImageWriteMapping<'a> {
    display: Rc<Display>,
    buf: bindings::VABufferID,
    data: &'a mut [u8],
    mapped: bool,
}

impl ImageWriteMapping<'_> {
    /// `vaUnmapBuffer`, reporting the driver's answer; for a derived image this is where the
    /// writes reach the surface on a driver that maps through a staging copy.
    pub fn unmap(mut self) -> Result<(), VaError> {
        self.mapped = false;
        // Safe because `self.buf` is mapped and is unmapped once.
        va_check(unsafe { bindings::vaUnmapBuffer(self.display.handle(), self.buf) })
    }
}

impl AsMut<[u8]> for ImageWriteMapping<'_> {
    fn as_mut(&mut self) -> &mut [u8] {
        self.data
    }
}

impl Drop for ImageWriteMapping<'_> {
    fn drop(&mut self) {
        if self.mapped {
            // Safe because `self.buf` is mapped and is unmapped once.
            let status = unsafe { bindings::vaUnmapBuffer(self.display.handle(), self.buf) };
            if let Err(e) = va_check(status) {
                log::warn!("vaUnmapBuffer({}) failed: {e}", self.buf);
            }
        }
    }
}

/// The error for `status`, a `VA_STATUS_ERROR_*` code this module answers with itself: a size
/// the call cannot carry, a surface of another display.
fn va_error(status: u32) -> VaError {
    match va_check(status as bindings::VAStatus) {
        Err(e) => e,
        Ok(()) => unreachable!("{status:#x} is a VA_STATUS_ERROR_* code, not VA_STATUS_SUCCESS"),
    }
}

#[cfg(test)]
mod tests;
