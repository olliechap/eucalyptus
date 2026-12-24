//! Texture views on Vulkan (RHI-12a), with `euc_rhi`'s checks and those `wgpu` makes, so nothing
//! invalid reaches the driver. A view is named by what it shows ([`ViewKey`]); each texture keeps
//! one `VkImageView` per key and destroys them with itself (`resources.rs`), so nothing that names a
//! view needs to track more than its texture.

use ash::vk;
use euc_rhi::{
    Format, RhiError, RhiValidationError, TextureAspect, TextureDesc, TextureDimension,
    TextureViewDesc, ValidationKind, ViewDimension,
};

use crate::barriers::Area;
use crate::copy::whole_image;
use crate::resources::{aspects, vk_format};

/// What a view shows: one per texture and key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ViewKey {
    pub dimension: ViewDimension,
    pub format: Format,
    pub aspect: TextureAspect,
    pub base_mip: u32,
    pub mips: u32,
    pub base_layer: u32,
    pub layers: u32,
}

impl ViewKey {
    /// The subresources it shows.
    pub(crate) fn area(&self) -> Area {
        Area {
            mips: self.base_mip..self.base_mip + self.mips,
            layers: self.base_layer..self.base_layer + self.layers,
        }
    }

    /// Whether it shows one aspect of its format, as a shader binding must.
    pub(crate) fn one_aspect(&self) -> bool {
        self.aspect != TextureAspect::All || !self.format.has_stencil()
    }
}

/// A view that lives as long as its texture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageView {
    pub raw: vk::ImageView,
    pub key: ViewKey,
}

pub(crate) fn refused(message: String) -> RhiError {
    RhiError::Validation(RhiValidationError::new(ValidationKind::Backend, message))
}

/// What a view described by `view` of a `desc` texture shows, or why there can be none.
pub(crate) fn resolve(
    desc: &TextureDesc,
    view: &TextureViewDesc,
    cube_arrays: bool,
) -> Result<ViewKey, RhiError> {
    let label = &desc.label;
    let whole = whole_image(desc);
    let left = |base: u32, count: Option<u32>, all: u32| {
        let count = count.unwrap_or(all.saturating_sub(base));
        let fits = count > 0 && base.checked_add(count).is_some_and(|end| end <= all);
        fits.then_some(count)
    };
    let Some(mips) = left(view.base_mip, view.mip_count, whole.level_count) else {
        return Err(RhiError::Validation(RhiValidationError::new(
            ValidationKind::EncoderState,
            format!("view of {label} mip {} is out of range", view.base_mip),
        )));
    };
    if !desc.usage.has_view_usage() {
        return Err(refused(format!(
            "view of {label}, whose usage {:?} allows no view",
            desc.usage
        )));
    }
    let format = view.format.unwrap_or(desc.format);
    if format != desc.format {
        return Err(refused(format!(
            "view of {label} as {format:?}: it was made as {:?}",
            desc.format
        )));
    }
    let shown = match view.aspect {
        TextureAspect::All => true,
        TextureAspect::DepthOnly => format.is_depth(),
        TextureAspect::StencilOnly => format.has_stencil(),
    };
    if !shown {
        return Err(refused(format!(
            "view of {label}: {format:?} has no {:?} aspect",
            view.aspect
        )));
    }
    let dimension = view.dimension.unwrap_or(match desc.dimension {
        TextureDimension::D1 => ViewDimension::D1,
        TextureDimension::D3 => ViewDimension::D3,
        _ if whole.layer_count == 1 => ViewDimension::D2,
        _ => ViewDimension::D2Array,
    });
    let flat = matches!(
        desc.dimension,
        TextureDimension::D2 | TextureDimension::Cube
    );
    let cube = matches!(dimension, ViewDimension::Cube | ViewDimension::CubeArray);
    let fits = match dimension {
        ViewDimension::D1 => desc.dimension == TextureDimension::D1,
        ViewDimension::D3 => desc.dimension == TextureDimension::D3,
        ViewDimension::D2 | ViewDimension::D2Array => flat,
        // Only an image made for cubes can be seen as one (VUID-VkImageViewCreateInfo-image-01003).
        ViewDimension::Cube => desc.dimension == TextureDimension::Cube,
        ViewDimension::CubeArray => desc.dimension == TextureDimension::Cube && cube_arrays,
    };
    if !fits || (cube && desc.samples > 1) {
        return Err(refused(format!(
            "view of {label}: a {:?} texture cannot be seen as {dimension:?}",
            desc.dimension
        )));
    }
    // One layer, or a cube's six, unless the view is of an array.
    let default_layers = match dimension {
        ViewDimension::D1 | ViewDimension::D2 | ViewDimension::D3 => Some(1),
        ViewDimension::Cube => Some(6),
        ViewDimension::D2Array | ViewDimension::CubeArray => None,
    };
    let layers = left(
        view.base_layer,
        view.layer_count.or(default_layers),
        whole.layer_count,
    );
    let shaped = layers.filter(|layers| match dimension {
        ViewDimension::D1 | ViewDimension::D2 | ViewDimension::D3 => *layers == 1,
        ViewDimension::Cube => *layers == 6,
        ViewDimension::D2Array => true,
        ViewDimension::CubeArray => layers.is_multiple_of(6),
    });
    let Some(layers) = shaped else {
        return Err(refused(format!(
            "view of {label}: layers {} and {:?} on do not make a {dimension:?} view of {}",
            view.base_layer, view.layer_count, whole.layer_count
        )));
    };
    // The one aspect of a format with one, so both ways of naming it share a view.
    let aspect = if format.has_stencil() {
        view.aspect
    } else {
        TextureAspect::All
    };
    Ok(ViewKey {
        dimension,
        format,
        aspect,
        base_mip: view.base_mip,
        mips,
        base_layer: view.base_layer,
        layers,
    })
}

/// Makes the view of `image` that `key` names.
///
/// # Safety
/// `image` is a live image of `raw`, and [`resolve`] gave `key` from its description.
pub(crate) unsafe fn create(
    raw: &ash::Device,
    image: vk::Image,
    key: ViewKey,
    depth24_stencil8: vk::Format,
) -> Result<vk::ImageView, RhiError> {
    let aspect_mask = match key.aspect {
        TextureAspect::All => aspects(key.format),
        TextureAspect::DepthOnly => vk::ImageAspectFlags::DEPTH,
        TextureAspect::StencilOnly => vk::ImageAspectFlags::STENCIL,
    };
    let info = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(match key.dimension {
            ViewDimension::D1 => vk::ImageViewType::TYPE_1D,
            ViewDimension::D2 => vk::ImageViewType::TYPE_2D,
            ViewDimension::D2Array => vk::ImageViewType::TYPE_2D_ARRAY,
            ViewDimension::Cube => vk::ImageViewType::CUBE,
            ViewDimension::CubeArray => vk::ImageViewType::CUBE_ARRAY,
            ViewDimension::D3 => vk::ImageViewType::TYPE_3D,
        })
        .format(vk_format(key.format, depth24_stencil8))
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask,
            base_mip_level: key.base_mip,
            level_count: key.mips,
            base_array_layer: key.base_layer,
            layer_count: key.layers,
        });
    // SAFETY: the caller's contract. `resolve` checked that the image has a usage a view may have
    // (VUID-VkImageViewCreateInfo-image-04441), that the format is the image's (-image-01762), that
    // the type suits the image's (-subResourceRange-01021, -image-01003, -viewType-01004: the cube
    // array feature is on), and that the range lies in it with the layers its type needs
    // (-subresourceRange-01478, -01718, -06724, -06725, -viewType-02960, -02961, -imageViewType-04973).
    unsafe { raw.create_image_view(&info, None) }
        .map_err(|err| RhiError::Device(format!("vkCreateImageView: {err}")))
}

#[cfg(test)]
mod tests {
    use euc_rhi::TextureUsage;

    use super::*;

    fn d2(layers: u16) -> TextureDesc {
        TextureDesc::d2("unit", 8, 8, Format::Rgba8Unorm, TextureUsage::SAMPLED)
            .with_mips(3)
            .with_layers(layers)
    }

    #[test]
    fn a_view_defaults_to_the_whole_texture() {
        let whole = TextureViewDesc::default();
        let one = resolve(&d2(1), &whole, true).unwrap();
        assert_eq!(
            (one.dimension, one.mips, one.layers),
            (ViewDimension::D2, 3, 1)
        );
        let array = resolve(&d2(4), &whole, true).unwrap();
        assert_eq!((array.dimension, array.layers), (ViewDimension::D2Array, 4));
        let tail = TextureViewDesc {
            base_mip: 1,
            base_layer: 3,
            ..whole
        };
        let tail = resolve(&d2(4), &tail, true).unwrap();
        assert_eq!(
            tail.area(),
            Area {
                mips: 1..3,
                layers: 3..4
            }
        );
    }

    #[test]
    fn a_view_the_image_cannot_have_is_refused() {
        let refused = |desc: &TextureDesc, view: TextureViewDesc| {
            assert!(resolve(desc, &view, false).is_err(), "{view:?} of {desc:?}");
        };
        let as_a = |dimension| TextureViewDesc {
            dimension: Some(dimension),
            ..TextureViewDesc::default()
        };
        // Not made as a cube, as a volume, or in that format.
        refused(&d2(6), as_a(ViewDimension::Cube));
        refused(&d2(1), as_a(ViewDimension::D3));
        refused(&d2(1), as_a(ViewDimension::D1));
        let format = Some(Format::Rgba8UnormSrgb);
        refused(
            &d2(1),
            TextureViewDesc {
                format,
                ..TextureViewDesc::default()
            },
        );
        let aspect = TextureAspect::DepthOnly;
        refused(
            &d2(1),
            TextureViewDesc {
                aspect,
                ..TextureViewDesc::default()
            },
        );
        // Empty, past the end, and a count that wraps.
        for (mip_count, layer_count) in [(Some(0), None), (None, Some(0)), (Some(u32::MAX), None)] {
            let view = TextureViewDesc {
                base_mip: 1,
                base_layer: 1,
                mip_count,
                layer_count,
                ..TextureViewDesc::default()
            };
            refused(&d2(2), view);
        }
        // Copies need no view, so a texture for them alone has none.
        let copied = TextureDesc::d2("unit", 8, 8, Format::Rgba8Unorm, TextureUsage::COPY_DST);
        refused(&copied, TextureViewDesc::default());
        // An array of cubes needs whole cubes, and the feature.
        let mut cubes = d2(12);
        cubes.dimension = TextureDimension::Cube;
        refused(&cubes, as_a(ViewDimension::CubeArray));
        assert!(resolve(&cubes, &as_a(ViewDimension::CubeArray), true).is_ok());
        let part = TextureViewDesc {
            layer_count: Some(7),
            ..as_a(ViewDimension::CubeArray)
        };
        assert!(resolve(&cubes, &part, true).is_err());
    }
}
