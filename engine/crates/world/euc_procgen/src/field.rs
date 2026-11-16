//! Scalar fields on the sample lattice: height fields and masks.

use crate::{GridRect, ProcError};

/// The most samples one field may hold (1 GiB of `f32`). A request that would need more is
/// refused before anything is allocated; cut the region or the halo, or raise the resolution.
pub const MAX_FIELD_SAMPLES: u64 = 1 << 28;

/// One `f32` per lattice sample of a rectangle, row by row (z, then x). A height field holds
/// metres; a mask holds weights, by convention 0 to 1.
#[derive(Clone, PartialEq, Debug)]
pub struct Field {
    rect: GridRect,
    data: Vec<f32>,
}

impl Field {
    /// A field over `rect` with every sample `fill`.
    ///
    /// # Panics
    ///
    /// If `rect` holds more than [`MAX_FIELD_SAMPLES`]. The evaluator checks every region it
    /// hands a node, so a node that makes fields over `ctx.region` or its inputs never does.
    pub fn new(rect: GridRect, fill: f32) -> Self {
        assert!(
            rect.sample_count() <= MAX_FIELD_SAMPLES,
            "a field of {} samples is over the limit of {MAX_FIELD_SAMPLES}",
            rect.sample_count()
        );
        Self {
            rect,
            data: vec![fill; rect.sample_count() as usize],
        }
    }

    /// A field over `rect` whose sample at lattice `(x, z)` is `f(x, z)`, filled row by row.
    pub fn from_fn(rect: GridRect, mut f: impl FnMut(i64, i64) -> f32) -> Self {
        let mut field = Self::new(rect, 0.0);
        let mut at = 0;
        for z in rect.z..rect.z + i64::from(rect.h) {
            for x in rect.x..rect.x + i64::from(rect.w) {
                field.data[at] = f(x, z);
                at += 1;
            }
        }
        field
    }

    /// A field over `rect` from its samples, row by row.
    pub fn from_data(rect: GridRect, data: Vec<f32>) -> Result<Self, ProcError> {
        if rect.sample_count() != data.len() as u64 {
            return Err(ProcError::Field(format!(
                "{} values for a rectangle of {} samples",
                data.len(),
                rect.sample_count()
            )));
        }
        Ok(Self { rect, data })
    }

    pub fn rect(&self) -> GridRect {
        self.rect
    }

    /// The samples, row by row (z, then x).
    pub fn data(&self) -> &[f32] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [f32] {
        &mut self.data
    }

    fn offset(&self, x: i64, z: i64) -> Option<usize> {
        self.rect
            .contains(x, z)
            .then(|| (z - self.rect.z) as usize * self.rect.w as usize + (x - self.rect.x) as usize)
    }

    /// The sample at lattice `(x, z)`; `None` outside the field.
    pub fn get(&self, x: i64, z: i64) -> Option<f32> {
        self.offset(x, z).map(|at| self.data[at])
    }

    /// The sample at lattice `(x, z)`.
    ///
    /// # Panics
    ///
    /// Outside the field. A node that reads beyond the region it was asked for must declare
    /// the halo it needs; the evaluator turns the panic into the node's failure.
    pub fn at(&self, x: i64, z: i64) -> f32 {
        match self.offset(x, z) {
            Some(at) => self.data[at],
            None => panic!(
                "read at ({x}, {z}) outside the field {:?}: the node needs a larger halo",
                self.rect
            ),
        }
    }

    /// Sets the sample at lattice `(x, z)`; does nothing outside the field.
    pub fn set(&mut self, x: i64, z: i64, value: f32) {
        if let Some(at) = self.offset(x, z) {
            self.data[at] = value;
        }
    }

    /// The part of this field over `rect`; `None` unless `rect` lies inside it.
    pub fn crop(&self, rect: GridRect) -> Option<Field> {
        if !self.rect.contains_rect(rect) {
            return None;
        }
        let mut out = Field::new(rect, 0.0);
        out.copy_from(self);
        Some(out)
    }

    /// Copies the samples the two fields share from `other` into this one.
    pub fn copy_from(&mut self, other: &Field) {
        let shared = self.rect.intersect(other.rect);
        if shared.is_empty() {
            return;
        }
        let width = shared.w as usize;
        for z in shared.z..shared.z + i64::from(shared.h) {
            let from = other.offset(shared.x, z).expect("inside other");
            let to = self.offset(shared.x, z).expect("inside self");
            self.data[to..to + width].copy_from_slice(&other.data[from..from + width]);
        }
    }

    /// True when both fields cover the same rectangle with the same bits: the comparison the
    /// determinism gates use (`==` on floats would call two NaNs different and −0 equal to 0).
    pub fn same_bits(&self, other: &Field) -> bool {
        self.rect == other.rect
            && self
                .data
                .iter()
                .zip(&other.data)
                .all(|(a, b)| a.to_bits() == b.to_bits())
    }

    /// BLAKE3 over the rectangle and the samples' bits, for goldens and cache checks.
    pub fn content_hash(&self) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&self.rect.x.to_le_bytes());
        hasher.update(&self.rect.z.to_le_bytes());
        hasher.update(&self.rect.w.to_le_bytes());
        hasher.update(&self.rect.h.to_le_bytes());
        for value in &self.data {
            hasher.update(&value.to_bits().to_le_bytes());
        }
        *hasher.finalize().as_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_are_addressed_by_lattice_coordinates() {
        let rect = GridRect::new(-2, 3, 3, 2);
        let field = Field::from_fn(rect, |x, z| (x * 10 + z) as f32);
        assert_eq!(field.data(), [-17.0, -7.0, 3.0, -16.0, -6.0, 4.0]);
        assert_eq!(field.get(-2, 3), Some(-17.0));
        assert_eq!(field.at(0, 4), 4.0);
        assert_eq!(field.get(1, 3), None);
        assert_eq!(field.get(-2, 5), None);
        let mut edited = field.clone();
        edited.set(0, 3, 9.0);
        edited.set(50, 50, 1.0);
        assert_eq!(edited.at(0, 3), 9.0);
        assert!(!edited.same_bits(&field));
        assert_ne!(edited.content_hash(), field.content_hash());
    }

    #[test]
    #[should_panic(expected = "needs a larger halo")]
    fn reading_outside_panics_with_the_reason() {
        Field::new(GridRect::new(0, 0, 2, 2), 0.0).at(2, 0);
    }

    #[test]
    fn crop_and_copy_keep_positions() {
        let field = Field::from_fn(GridRect::new(0, 0, 4, 4), |x, z| (x + 4 * z) as f32);
        let part = field.crop(GridRect::new(1, 2, 2, 2)).expect("inside");
        assert_eq!(part.data(), [9.0, 10.0, 13.0, 14.0]);
        assert!(field.crop(GridRect::new(3, 3, 2, 1)).is_none());
        let mut wide = Field::new(GridRect::new(-1, 1, 4, 2), -1.0);
        wide.copy_from(&field);
        assert_eq!(wide.data(), [-1.0, 4.0, 5.0, 6.0, -1.0, 8.0, 9.0, 10.0]);
        // Fields that do not meet leave each other alone.
        wide.copy_from(&Field::new(GridRect::new(40, 40, 2, 2), 7.0));
        assert_eq!(wide.at(0, 1), 4.0);
    }

    #[test]
    fn from_data_checks_the_length_and_same_bits_tells_zeros_apart() {
        let rect = GridRect::new(0, 0, 2, 1);
        assert!(Field::from_data(rect, vec![0.0; 3]).is_err());
        let a = Field::from_data(rect, vec![0.0, f32::NAN]).expect("fits");
        let b = Field::from_data(rect, vec![-0.0, f32::NAN]).expect("fits");
        assert!(a.same_bits(&a.clone()));
        assert!(!a.same_bits(&b));
    }
}
