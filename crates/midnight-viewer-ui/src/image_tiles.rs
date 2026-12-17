//! Immutable Slint textures are reused by ID; panning only changes GPU coordinates.
use crate::{ViewerImageTile, image_camera::grid_bounds};
use midnight_core::{ViewerImageInfo, ViewerSurfaceId, ViewerTile, ViewerTileId};
use slint::{Image, Model, ModelRc, SharedPixelBuffer, VecModel};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

// Images and documents are rendered at physical resolution, so the cache/model keeps the
// budget of their raster view (`viewer_document_tile_cache_bytes`: the shown and
// prefetched tiles and a bounded margin, at least 32 MiB, 121.5 MiB for a 4000 x 2600
// view), and the previous Slint model as much again while a repaint replaces its items.
// Driver-deferred GPU releases are separate. The engine's tile cache uses the same bounds;
// a larger working set is refused here.
const EDGE: f64 = 256.0;

/// The tiles and bytes this cache keeps for `info`: the budget of its raster view, computed
/// as the engine computes it.
fn budget(info: &ViewerImageInfo) -> (usize, usize) {
    let view = info.visible_source.map(|extent| {
        (extent * info.raster_scale)
            .round()
            .clamp(1.0, f64::from(u32::MAX)) as u32
    });
    let bytes = midnight_core::viewer_document_tile_cache_bytes(view);
    (bytes / midnight_core::VIEWER_TILE_BYTES, bytes)
}

struct Texture {
    // Proven-transparent coverage has no Slint image or uploaded pixel storage.
    image: Option<Image>,
    touched: u64,
    bytes: usize,
    width: u32,
    height: u32,
}

#[derive(Default)]
pub(super) struct Textures {
    textures: HashMap<ViewerTileId, Texture>,
    positions: HashMap<[i32; 2], ViewerTileId>,
    surface: Option<ViewerSurfaceId>,
    clock: u64,
    bytes: usize,
    pub uploads: u64,
    model: Rc<VecModel<ViewerImageTile>>,
    rows: Vec<(ViewerTileId, [i32; 2])>,
    base: Option<[f64; 2]>,
    /// Scale and offset (logical pixels in the canvas) at which a zoom step shows the
    /// retained tiles until tiles of its new surface arrive.
    preview: Option<[f64; 3]>,
}

impl Textures {
    pub fn base(&self) -> Option<[f64; 2]> {
        self.base
    }
    pub fn grid(&self) -> HashSet<[i32; 2]> {
        self.positions.keys().copied().collect()
    }

    /// Show the retained tiles scaled by `factor` around `anchor` (logical pixels in the
    /// canvas) after a zoom step, so the view takes the new zoom at once instead of when
    /// the new surface's tiles are ready. Steps compose; the new surface ends it.
    pub fn preview_zoom(&mut self, factor: f64, anchor: [f64; 2]) -> [f64; 3] {
        let [scale, x, y] = self.preview();
        if self.surface.is_some()
            && factor.is_finite()
            && factor > 0.0
            && anchor.iter().all(|value| value.is_finite())
        {
            self.preview = Some([
                scale * factor,
                anchor[0] * (1.0 - factor) + factor * x,
                anchor[1] * (1.0 - factor) + factor * y,
            ]);
        }
        self.preview()
    }

    /// The zoom preview's scale and offset: `[1, 0, 0]` when tiles show at their own zoom.
    pub fn preview(&self) -> [f64; 3] {
        self.preview.unwrap_or([1.0, 0.0, 0.0])
    }

    pub fn receive(
        &mut self,
        tiles: &[ViewerTile],
        info: &ViewerImageInfo,
        displayed: [f64; 2],
        replace_camera: bool,
    ) -> Result<ModelRc<ViewerImageTile>, String> {
        // Engine scenes (visible tiles plus their guard frontier) fit the same entry bound.
        let (max_entries, max_bytes) = budget(info);
        if tiles.len() > max_entries {
            return Err("Image scene exceeds its tile bound.".into());
        }
        let same_surface = self.surface == Some(info.surface);
        if !same_surface || replace_camera {
            self.positions.clear();
            self.surface = Some(info.surface);
        }
        if !same_surface {
            self.preview = None;
        }
        let rebase = !same_surface
            || self.base.is_none_or(|base| {
                (0..2).any(|axis| {
                    ((displayed[axis] - base[axis]) / info.visible_source[axis]).abs() > 64.0
                })
            });
        if rebase {
            self.base = Some(info.origin);
        }
        let (low, high) = grid_bounds(displayed, info);
        let mut protected: HashSet<_> = self
            .positions
            .iter()
            .filter(|(position, _)| {
                position[0] >= low[0]
                    && position[0] < high[0]
                    && position[1] >= low[1]
                    && position[1] < high[1]
            })
            .map(|(_, id)| *id)
            .collect();
        let (next_low, next_high) = grid_bounds(info.origin, info);
        protected.extend(
            tiles
                .iter()
                .filter(|tile| {
                    let position = coordinate(tile, info);
                    position[0] >= next_low[0]
                        && position[0] < next_high[0]
                        && position[1] >= next_low[1]
                        && position[1] < next_high[1]
                })
                .map(|tile| tile.id),
        );
        for tile in tiles {
            tile.validate().map_err(str::to_owned)?;
            if tile.width != 256 || tile.height != 256 {
                return Err("Unexpected image tile dimensions.".into());
            }
            self.clock = self.clock.saturating_add(1);
            let transparent = tile.pixels.is_known_transparent();
            if let Some(texture) = self.textures.get_mut(&tile.id) {
                if texture.width != tile.width
                    || texture.height != tile.height
                    || texture.image.is_none() != transparent
                {
                    return Err("Image tile identity changed.".into());
                }
                texture.touched = self.clock;
            } else {
                let bytes = if transparent {
                    0
                } else {
                    tile.pixels.rgba().len()
                };
                while self.textures.len() >= max_entries || self.bytes + bytes > max_bytes {
                    let oldest = self
                        .textures
                        .iter()
                        .filter(|(id, _)| !protected.contains(id))
                        .min_by_key(|(_, texture)| texture.touched)
                        .map(|(id, _)| *id);
                    let Some(oldest) = oldest else {
                        return Err("Image texture working set exceeds its budget.".into());
                    };
                    if let Some(old) = self.textures.remove(&oldest) {
                        self.bytes -= old.bytes;
                    }
                }
                let image = if transparent {
                    None
                } else {
                    let pixels = SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        tile.pixels.rgba(),
                        tile.width,
                        tile.height,
                    );
                    self.uploads = self.uploads.saturating_add(1);
                    Some(Image::from_rgba8_premultiplied(pixels))
                };
                self.textures.insert(
                    tile.id,
                    Texture {
                        image,
                        touched: self.clock,
                        bytes,
                        width: tile.width,
                        height: tile.height,
                    },
                );
                self.bytes += bytes;
            }
            let position = coordinate(tile, info);
            self.positions.insert(position, tile.id);
        }
        self.positions
            .retain(|_, id| self.textures.contains_key(id));
        let dimensions = info.visible_source.map(|extent| extent * info.raster_scale);
        // Coverage includes transparent cells, but only drawable entries belong
        // in the Slint repeater. Replacing visible pixels with a blank cell must
        // remove the previous row while retaining camera coverage.
        let wanted: HashSet<_> = self
            .positions
            .values()
            .filter(|id| {
                self.textures
                    .get(*id)
                    .is_some_and(|texture| texture.image.is_some())
            })
            .copied()
            .collect();
        for index in (0..self.rows.len()).rev() {
            if !wanted.contains(&self.rows[index].0) {
                self.rows.remove(index);
                self.model.remove(index);
            }
        }
        let base = self.base.unwrap_or(info.origin);
        let mut positions: Vec<_> = self
            .positions
            .iter()
            .filter_map(|(position, id)| wanted.contains(id).then_some((*id, *position)))
            .collect();
        positions.sort_unstable_by_key(|(id, _)| id.0);
        for (id, position) in positions {
            let previous = self.rows.iter().position(|(old, _)| *old == id);
            if previous.is_some_and(|index| !rebase && self.rows[index].1 == position) {
                continue;
            }
            if let Some(texture) = self.textures.get(&id)
                && let Some(image) = &texture.image
            {
                // A far edge is computed exactly as the next tile's near edge: the same
                // float rounds to the same physical pixel, so neighbours always meet.
                let edge = |axis: usize, cell: i32| {
                    ((f64::from(cell) * EDGE - base[axis] * info.raster_scale) / dimensions[axis])
                        as f32
                };
                let row = ViewerImageTile {
                    image: image.clone(),
                    x: edge(0, position[0]),
                    y: edge(1, position[1]),
                    right: edge(0, position[0] + 1),
                    bottom: edge(1, position[1] + 1),
                };
                if let Some(index) = previous {
                    self.rows[index] = (id, position);
                    self.model.set_row_data(index, row);
                } else {
                    self.rows.push((id, position));
                    self.model.push(row);
                }
            }
        }
        Ok(self.model.clone().into())
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

fn coordinate(tile: &ViewerTile, info: &ViewerImageInfo) -> [i32; 2] {
    std::array::from_fn(|axis| {
        ((f64::from(tile.position[axis]) + info.origin[axis] * info.raster_scale) / EDGE).round()
            as i32
    })
}

#[cfg(test)]
#[path = "image_tile_cache_tests.rs"]
mod tests;
