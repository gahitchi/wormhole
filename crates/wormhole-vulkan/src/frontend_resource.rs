// SPDX-License-Identifier: GPL-3.0-only
//! Common resource identities and view-shape/range checks.
//! These are CPU-side semantic checks, not a backend allocation or ownership
//! protocol. Numeric format tokens must already be in a common namespace.
//! Backend-specific alignment, limits, and binding coordinates stay with the
//! adapter. A generation check does not acquire a lifetime pin.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dimension { D1, D2 }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shape { Image { dimension:Dimension, arrayed: bool, storage_format: Option<u32> }, Uniform, Sampler }
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Resource { pub id: u64, pub generation: u64 }
impl Resource {
    pub(crate) fn valid(self) -> bool { self.id != 0 && self.generation != 0 }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum View {
    Image { resource: Resource, dimension:Dimension, writable: bool, arrayed: bool, format: u32,
            first_mip: u32, mips: u32, total_mips: u32,
            first_layer: u32, layers: u32, total_layers: u32 },
    Uniform { resource: Resource, offset: u64, bytes: u64, resource_bytes: u64 },
    Sampler { resource: Resource },
}
impl View {
    pub fn resource(self) -> Resource {
        match self { Self::Image {resource,..} | Self::Uniform {resource,..}
            | Self::Sampler {resource} => resource }
    }
}


#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewError { Kind, Range, Format }

/// Validate the view against an independently established expected shape.
/// The adapter separately checks resource liveness, binding eligibility,
/// format translation and API/device-specific alignment and range limits.
pub fn validate_shape(shape: Shape, view: View) -> Result<(), ViewError> {
    match (shape, view) {
        (Shape::Uniform, View::Uniform { offset, bytes, resource_bytes, .. }) => {
            if bytes == 0 || offset.checked_add(bytes).is_none_or(|end| end > resource_bytes) {
                return Err(ViewError::Range);
            }
        }
        (Shape::Image { dimension, arrayed, storage_format },
         View::Image { dimension: actual_dimension, writable, arrayed: actual,
                       format, first_mip, mips, total_mips, first_layer, layers,
                       total_layers, .. }) => {
            if dimension != actual_dimension || arrayed != actual || (!arrayed && layers != 1) {
                return Err(ViewError::Kind);
            }
            if mips == 0 || layers == 0
                || first_mip.checked_add(mips).is_none_or(|end| end > total_mips)
                || first_layer.checked_add(layers).is_none_or(|end| end > total_layers) {
                return Err(ViewError::Range);
            }
            if let Some(expected) = storage_format {
                if !writable { return Err(ViewError::Kind); }
                if format != expected { return Err(ViewError::Format); }
                if mips != 1 { return Err(ViewError::Range); }
            }
        }
        (Shape::Sampler, View::Sampler { .. }) => {}
        _ => return Err(ViewError::Kind),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const R: Resource = Resource { id: 1, generation: 1 };
    const IMAGE: Shape = Shape::Image {
        dimension: Dimension::D2, arrayed: true, storage_format: Some(109)
    };
    fn image(first_mip: u32, mips: u32, first_layer: u32, layers: u32,
             writable: bool, format: u32) -> View {
        View::Image { resource: R, dimension: Dimension::D2, writable, arrayed: true,
            format, first_mip, mips, total_mips: 4, first_layer, layers, total_layers: 8 }
    }
    #[test]
    fn uniform_extents_are_checked_without_device_alignment() {
        let v = |offset, bytes| View::Uniform { resource: R, offset, bytes, resource_bytes: 1024 };
        assert_eq!(validate_shape(Shape::Uniform, v(1, 7)), Ok(()));
        assert_eq!(validate_shape(Shape::Uniform, v(1023, 1)), Ok(()));
        for (offset, bytes) in [(0, 0), (1024, 1), (u64::MAX, 2)] {
            assert_eq!(validate_shape(Shape::Uniform, v(offset, bytes)), Err(ViewError::Range));
        }
    }
    #[test]
    fn storage_shape_range_and_format_are_distinct() {
        assert_eq!(validate_shape(IMAGE, image(3, 1, 7, 1, true, 109)), Ok(()));
        assert_eq!(validate_shape(IMAGE, image(0, 1, 0, 1, false, 109)), Err(ViewError::Kind));
        assert_eq!(validate_shape(IMAGE, image(0, 1, 0, 1, true, 37)), Err(ViewError::Format));
        for v in [image(0, 2, 0, 1, true, 109), image(u32::MAX, 2, 0, 1, true, 109),
                  image(0, 1, u32::MAX, 2, true, 109), image(0, 1, 0, 0, true, 109)] {
            assert_eq!(validate_shape(IMAGE, v), Err(ViewError::Range));
        }
    }
    #[test]
    fn mismatched_view_types_and_identity() {
        assert!(R.valid());
        assert!(!Resource { id: 0, generation: 1 }.valid());
        assert!(!Resource { id: 1, generation: 0 }.valid());
        assert_eq!(validate_shape(Shape::Sampler, View::Sampler { resource: R }), Ok(()));
        assert_eq!(validate_shape(IMAGE, View::Sampler { resource: R }), Err(ViewError::Kind));
        let shape = Shape::Image { dimension: Dimension::D1, arrayed: true, storage_format: None };
        assert_eq!(validate_shape(shape, image(0, 1, 0, 1, true, 109)), Err(ViewError::Kind));
    }
}
