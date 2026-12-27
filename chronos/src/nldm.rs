//! NLDM lookup tables: one- and two-dimensional interpolation with linear
//! extrapolation.
//!
//! The layout follows the indexed scalar tables of the Liberty format
//! (`lu_table_template`, `index_1`, `index_2` and `values`; Liberty User
//! Guide, SI2 Liberty reference), evaluated with the published piecewise-linear
//! and bilinear equations:
//!
//! * [`Table1d`] is linear between consecutive axis points.
//! * [`Table2d`] is bilinear inside a grid cell. `values` is row-major:
//!   `values[i * axis2.len() + j]` is the value at `(axis1[i], axis2[j])`, so
//!   one row spans all of `axis2` at a single `axis1` point.
//!
//! Beyond either end of an axis, both tables extrapolate along the nearest end
//! segment with the same formula used inside it. Nothing here reads `.lib`
//! text or knows about units; that belongs to the Liberty front end.

use std::fmt;

/// A table rejected by [`Table1d::new`] or [`Table2d::new`].
///
/// `axis` is the 1-based axis number, always 1 for a [`Table1d`]; `index` is
/// the 0-based position of the offending point or value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NldmError {
    /// An axis has fewer than two points, so it has no segment to interpolate
    /// over. A single-point axis is rejected rather than treated as constant.
    AxisTooShort { axis: usize, len: usize },
    /// The number of values differs from the number the axes require.
    /// `expected` saturates to `usize::MAX` when that number overflows.
    LengthMismatch { expected: usize, found: usize },
    /// An axis point is NaN or infinite.
    NonFiniteAxis { axis: usize, index: usize },
    /// A table value is NaN or infinite.
    NonFiniteValue { index: usize },
    /// An axis point is not strictly greater than the one before it.
    NonIncreasingAxis { axis: usize, index: usize },
}

impl fmt::Display for NldmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AxisTooShort { axis, len } => {
                let plural = if *len == 1 { "" } else { "s" };
                write!(
                    f,
                    "axis {axis} has {len} point{plural}; at least 2 are required"
                )
            }
            Self::LengthMismatch { expected, found } => {
                write!(f, "expected {expected} values, found {found}")
            }
            Self::NonFiniteAxis { axis, index } => {
                write!(f, "axis {axis} point {index} is not finite")
            }
            Self::NonFiniteValue { index } => write!(f, "value {index} is not finite"),
            Self::NonIncreasingAxis { axis, index } => write!(
                f,
                "axis {axis} point {index} is not greater than its predecessor"
            ),
        }
    }
}

impl std::error::Error for NldmError {}

/// A one-dimensional table: `values[i]` is the value at `axis[i]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Table1d {
    axis: Vec<f64>,
    values: Vec<f64>,
}

impl Table1d {
    /// Validates `axis` and `values` and builds the table.
    ///
    /// The axis needs at least two strictly increasing finite points, and
    /// `values` needs one finite entry per axis point. Validation runs in that
    /// order: axis length, axis finiteness, strict increase, value count, value
    /// finiteness.
    pub fn new(axis: Vec<f64>, values: Vec<f64>) -> Result<Self, NldmError> {
        validate_axis(&axis, 1)?;
        if values.len() != axis.len() {
            return Err(NldmError::LengthMismatch {
                expected: axis.len(),
                found: values.len(),
            });
        }
        validate_values(&values)?;
        Ok(Self { axis, values })
    }

    /// The axis points, strictly increasing.
    pub fn axis(&self) -> &[f64] {
        &self.axis
    }

    /// The table values, one per axis point.
    pub fn values(&self) -> &[f64] {
        &self.values
    }

    /// Evaluates the table at `x`.
    ///
    /// Inside the axis, the result is linear between the two bracketing points;
    /// outside it, the nearest end segment is extended linearly. A query
    /// exactly on an axis point returns its stored value unchanged. A NaN query
    /// returns NaN; an infinite query returns the infinity the end segment
    /// points to, or NaN when that segment is flat.
    pub fn eval(&self, x: f64) -> f64 {
        let (i, t) = bracket(&self.axis, x);
        lerp(self.values[i], self.values[i + 1], t)
    }
}

/// A two-dimensional table: `values[i * axis2.len() + j]` is the value at
/// `(axis1[i], axis2[j])`, row-major with one row per `axis1` point.
#[derive(Debug, Clone, PartialEq)]
pub struct Table2d {
    axis1: Vec<f64>,
    axis2: Vec<f64>,
    values: Vec<f64>,
}

impl Table2d {
    /// Validates both axes and `values` and builds the table.
    ///
    /// Each axis needs at least two strictly increasing finite points, and
    /// `values` needs one finite entry per `(axis1, axis2)` pair, row-major.
    /// Validation runs in that order: axis 1, axis 2 (each length, finiteness,
    /// strict increase), value count, value finiteness.
    pub fn new(axis1: Vec<f64>, axis2: Vec<f64>, values: Vec<f64>) -> Result<Self, NldmError> {
        validate_axis(&axis1, 1)?;
        validate_axis(&axis2, 2)?;
        if axis1.len().checked_mul(axis2.len()) != Some(values.len()) {
            return Err(NldmError::LengthMismatch {
                expected: axis1.len().saturating_mul(axis2.len()),
                found: values.len(),
            });
        }
        validate_values(&values)?;
        Ok(Self {
            axis1,
            axis2,
            values,
        })
    }

    /// The first-axis points, strictly increasing.
    pub fn axis1(&self) -> &[f64] {
        &self.axis1
    }

    /// The second-axis points, strictly increasing.
    pub fn axis2(&self) -> &[f64] {
        &self.axis2
    }

    /// The table values, row-major: `values()[i * axis2().len() + j]` belongs
    /// to `(axis1()[i], axis2()[j])`.
    pub fn values(&self) -> &[f64] {
        &self.values
    }

    /// Evaluates the table at `(x, y)`, with `x` along [`axis1`](Self::axis1)
    /// and `y` along [`axis2`](Self::axis2).
    ///
    /// Each axis is located independently, so the result is bilinear inside the
    /// grid and linearly extrapolated along whichever axes are out of range,
    /// with the same formula as inside. A query exactly on a grid point returns
    /// its stored value unchanged. A NaN query on either axis returns NaN; an
    /// infinite query returns a non-finite result.
    pub fn eval(&self, x: f64, y: f64) -> f64 {
        let (i, tx) = bracket(&self.axis1, x);
        let (j, ty) = bracket(&self.axis2, y);
        let at = |row, col| self.values[row * self.axis2.len() + col];
        let lo = lerp(at(i, j), at(i + 1, j), tx);
        let hi = lerp(at(i, j + 1), at(i + 1, j + 1), tx);
        lerp(lo, hi, ty)
    }
}

fn validate_axis(axis: &[f64], which: usize) -> Result<(), NldmError> {
    if axis.len() < 2 {
        return Err(NldmError::AxisTooShort {
            axis: which,
            len: axis.len(),
        });
    }
    if let Some(index) = first_non_finite(axis) {
        return Err(NldmError::NonFiniteAxis { axis: which, index });
    }
    if let Some(index) = axis.windows(2).position(|w| w[0] >= w[1]) {
        return Err(NldmError::NonIncreasingAxis {
            axis: which,
            index: index + 1,
        });
    }
    Ok(())
}

fn validate_values(values: &[f64]) -> Result<(), NldmError> {
    match first_non_finite(values) {
        Some(index) => Err(NldmError::NonFiniteValue { index }),
        None => Ok(()),
    }
}

fn first_non_finite(values: &[f64]) -> Option<usize> {
    values.iter().position(|v| !v.is_finite())
}

/// Locates the segment `[axis[i], axis[i + 1]]` that contains `x` and returns
/// `(i, t)`, where `t = (x - axis[i]) / (axis[i + 1] - axis[i])` lies in
/// `[0, 1]` inside the segment and extends below 0 or above 1 outside it.
///
/// Requires a validated axis: at least two strictly increasing finite points.
/// A query below the first or above the last point reuses that end's segment.
///
/// A segment wider than `f64::MAX`, so that `axis[i + 1] - axis[i]` overflows,
/// is still accepted: each term is halved before the subtractions, which keeps
/// `t` finite for a finite `x` and exact at both endpoints. Segments of
/// ordinary width use the formula above unchanged.
pub(crate) fn bracket(axis: &[f64], x: f64) -> (usize, f64) {
    let last = axis.len() - 2;
    let i = axis.partition_point(|&a| a < x).saturating_sub(1).min(last);
    let (lo, hi) = (axis[i], axis[i + 1]);
    let width = hi - lo;
    let t = if width.is_finite() {
        (x - lo) / width
    } else {
        (x / 2.0 - lo / 2.0) / (hi / 2.0 - lo / 2.0)
    };
    (i, t)
}

/// The point a fraction `t` of the way from `a` to `b`, linear beyond `[0, 1]`
/// and exact at both ends.
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    if t == 0.0 {
        a
    } else if t == 1.0 {
        b
    } else {
        a + t * (b - a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 1e-9;

    fn assert_close(got: f64, want: f64, what: &str) {
        let rel_err = (got - want).abs() / want.abs();
        assert!(
            rel_err < TOL,
            "{what}: got {got}, want {want} (rel err {rel_err:e})"
        );
    }

    fn surface(x: f64, y: f64) -> f64 {
        2.0 - 0.5 * x + 1.25 * y + 0.75 * x * y
    }

    fn linear_table() -> Table1d {
        let axis = vec![0.0, 1.0, 2.5, 4.0, 7.0, 12.0];
        let values = axis.iter().map(|&x| 3.0 - 2.5 * x).collect();
        Table1d::new(axis, values).expect("linear table is valid")
    }

    fn bilinear_table() -> Table2d {
        let axis1 = [-2.0, -0.5, 0.25, 1.0, 4.0];
        let axis2 = [0.0, 0.1, 0.3, 1.0, 2.5];
        let mut values = Vec::new();
        for &x in &axis1 {
            for &y in &axis2 {
                values.push(surface(x, y));
            }
        }
        Table2d::new(axis1.to_vec(), axis2.to_vec(), values).expect("bilinear table is valid")
    }

    fn quadratic_table() -> Table2d {
        let axis = [0.0, 1.0, 2.0, 4.0];
        let mut values = Vec::new();
        for &x in &axis {
            for &y in &axis {
                values.push(x * x + y * y);
            }
        }
        Table2d::new(axis.to_vec(), axis.to_vec(), values).expect("quadratic table is valid")
    }

    fn deterministic_values(n: usize) -> Vec<f64> {
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        (0..n)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((state >> 11) as f64 / (1u64 << 53) as f64) * 20.0 - 10.0
            })
            .collect()
    }

    fn assert_near(got: f64, want: f64, what: &str) {
        assert!(
            (got - want).abs() <= 1e-12 * (1.0 + want.abs()),
            "{what}: got {got}, want {want}"
        );
    }

    fn linear_scan_segment(axis: &[f64], x: f64) -> (usize, f64) {
        let i = (0..axis.len() - 1)
            .find(|&i| x < axis[i + 1])
            .unwrap_or(axis.len() - 2);
        (i, (x - axis[i]) / (axis[i + 1] - axis[i]))
    }

    fn linear_scan_1d(axis: &[f64], values: &[f64], x: f64) -> f64 {
        let (i, t) = linear_scan_segment(axis, x);
        values[i] + t * (values[i + 1] - values[i])
    }

    fn linear_scan_2d(axis1: &[f64], axis2: &[f64], values: &[f64], x: f64, y: f64) -> f64 {
        let (i, tx) = linear_scan_segment(axis1, x);
        let (j, ty) = linear_scan_segment(axis2, y);
        let corner = |row, col| values[row * axis2.len() + col];
        let lo = corner(i, j) + tx * (corner(i + 1, j) - corner(i, j));
        let hi = corner(i, j + 1) + tx * (corner(i + 1, j + 1) - corner(i, j + 1));
        lo + ty * (hi - lo)
    }

    #[test]
    fn table1d_uses_the_bracketing_piece() {
        let table = Table1d::new(vec![0.0, 1.0, 2.0, 4.0], vec![0.0, 1.0, 10.0, 20.0])
            .expect("valid table");
        for (x, want) in [
            (0.5, 0.5),
            (1.5, 5.5),
            (2.25, 11.25),
            (3.0, 15.0),
            (-1.0, -1.0),
            (5.0, 25.0),
        ] {
            assert_close(table.eval(x), want, &format!("x = {x}"));
        }
    }

    #[test]
    fn table2d_uses_the_bracketing_cell() {
        let table = quadratic_table();
        for ((x, y), want) in [
            ((0.5, 0.5), 1.0),
            ((1.5, 0.25), 2.75),
            ((3.0, 3.0), 20.0),
            ((0.5, 3.0), 10.5),
            ((1.0, 0.5), 1.5),
            ((-1.0, 0.5), -0.5),
            ((5.0, 5.0), 44.0),
        ] {
            assert_close(table.eval(x, y), want, &format!("x = {x}, y = {y}"));
        }
    }

    #[test]
    fn table1d_matches_a_linear_scan_reference() {
        let axis = vec![-3.0, -1.5, 0.0, 0.25, 2.0, 5.5];
        let values = deterministic_values(axis.len());
        let table = Table1d::new(axis.clone(), values.clone()).expect("valid table");
        for step in 0..=200 {
            let x = -5.0 + f64::from(step) * 0.06;
            assert_near(
                table.eval(x),
                linear_scan_1d(&axis, &values, x),
                &format!("x = {x}"),
            );
        }
    }

    #[test]
    fn table2d_matches_a_linear_scan_reference() {
        let axis1 = vec![-2.0, -0.5, 0.0, 1.0, 3.0];
        let axis2 = vec![0.0, 0.5, 1.0, 4.0];
        let values = deterministic_values(axis1.len() * axis2.len());
        let table =
            Table2d::new(axis1.clone(), axis2.clone(), values.clone()).expect("valid table");
        for step_x in 0..=32 {
            for step_y in 0..=28 {
                let x = -3.0 + f64::from(step_x) * 0.25;
                let y = -1.0 + f64::from(step_y) * 0.25;
                assert_near(
                    table.eval(x, y),
                    linear_scan_2d(&axis1, &axis2, &values, x, y),
                    &format!("x = {x}, y = {y}"),
                );
            }
        }
    }

    #[test]
    fn table1d_interpolates_linear_surface() {
        let table = linear_table();
        for x in [0.5, 1.0, 1.7, 2.5, 3.3, 5.0, 9.9] {
            assert_close(table.eval(x), 3.0 - 2.5 * x, &format!("x = {x}"));
        }
    }

    #[test]
    fn table1d_grid_points_return_stored_values() {
        let table = linear_table();
        for (i, &x) in table.axis().iter().enumerate() {
            assert_eq!(table.eval(x), table.values()[i], "axis point {i}");
        }
    }

    #[test]
    fn table1d_extrapolates_beyond_each_end() {
        let table = linear_table();
        for x in [-10.0, -0.5, 13.0, 20.5, 1e6, -1e6] {
            assert_close(table.eval(x), 3.0 - 2.5 * x, &format!("x = {x}"));
        }
    }

    #[test]
    fn table1d_two_point_table_extrapolates_from_its_only_segment() {
        let table = Table1d::new(vec![1.0, 2.0], vec![10.0, 30.0]).expect("two points suffice");
        assert_eq!(table.eval(2.0), 30.0);
        assert_close(table.eval(1.5), 20.0, "x = 1.5");
        assert_close(table.eval(0.0), -10.0, "x = 0");
        assert_close(table.eval(5.0), 90.0, "x = 5");
    }

    #[test]
    fn table1d_exposes_axis_and_values() {
        let table = linear_table();
        let axis = [0.0, 1.0, 2.5, 4.0, 7.0, 12.0];
        let values = [3.0, 0.5, -3.25, -7.0, -14.5, -27.0];
        assert_eq!(table.axis(), axis.as_slice());
        assert_eq!(table.values(), values.as_slice());
    }

    #[test]
    fn table1d_rejects_invalid_tables() {
        use NldmError::*;
        let cases = vec![
            (vec![], vec![], AxisTooShort { axis: 1, len: 0 }),
            (vec![], vec![0.0; 5], AxisTooShort { axis: 1, len: 0 }),
            (vec![1.0], vec![2.0], AxisTooShort { axis: 1, len: 1 }),
            (
                vec![0.0, 1.0, 2.0],
                vec![0.0, 1.0],
                LengthMismatch {
                    expected: 3,
                    found: 2,
                },
            ),
            (
                vec![0.0, 1.0],
                vec![0.0, 1.0, 2.0],
                LengthMismatch {
                    expected: 2,
                    found: 3,
                },
            ),
            (
                vec![0.0, 1.0, 1.0, 2.0],
                vec![0.0; 4],
                NonIncreasingAxis { axis: 1, index: 2 },
            ),
            (
                vec![2.0, 1.0, 0.0],
                vec![0.0; 3],
                NonIncreasingAxis { axis: 1, index: 1 },
            ),
            (
                vec![0.0, f64::NAN, 2.0],
                vec![0.0; 3],
                NonFiniteAxis { axis: 1, index: 1 },
            ),
            (
                vec![0.0, f64::NAN],
                vec![0.0],
                NonFiniteAxis { axis: 1, index: 1 },
            ),
            (
                vec![0.0, f64::INFINITY],
                vec![0.0; 2],
                NonFiniteAxis { axis: 1, index: 1 },
            ),
            (
                vec![f64::NEG_INFINITY, 0.0],
                vec![0.0; 2],
                NonFiniteAxis { axis: 1, index: 0 },
            ),
            (
                vec![0.0, 1.0, 2.0],
                vec![0.0, f64::NAN, 2.0],
                NonFiniteValue { index: 1 },
            ),
            (
                vec![0.0, 1.0, 2.0],
                vec![0.0, 1.0, f64::INFINITY],
                NonFiniteValue { index: 2 },
            ),
        ];
        for (axis, values, want) in cases {
            assert_eq!(Table1d::new(axis, values), Err(want));
        }
    }

    #[test]
    fn table1d_non_finite_query_propagates() {
        let table = linear_table();
        assert!(table.eval(f64::NAN).is_nan());
        assert_eq!(table.eval(f64::INFINITY), f64::NEG_INFINITY);
        assert_eq!(table.eval(f64::NEG_INFINITY), f64::INFINITY);
        let flat = Table1d::new(vec![0.0, 1.0], vec![5.0, 5.0]).expect("flat table is valid");
        assert!(flat.eval(f64::INFINITY).is_nan());
        assert!(flat.eval(f64::NEG_INFINITY).is_nan());
    }

    #[test]
    fn table1d_interpolates_across_a_segment_wider_than_f64() {
        let table =
            Table1d::new(vec![-1e308, 1e308], vec![1.0, 2.0]).expect("wide segment is valid");
        assert_eq!(table.eval(-1e308), 1.0);
        assert_eq!(table.eval(0.0), 1.5);
        assert_eq!(table.eval(1e308), 2.0);
        assert_close(table.eval(-1.5e308), 0.75, "x = -1.5e308");
    }

    #[test]
    fn table2d_interpolates_bilinear_surface() {
        let table = bilinear_table();
        for (x, y) in [
            (0.0, 0.2),
            (-1.2, 0.05),
            (0.6, 0.7),
            (2.5, 1.4),
            (-0.1, 2.0),
            (3.9, 0.15),
        ] {
            assert_close(
                table.eval(x, y),
                surface(x, y),
                &format!("x = {x}, y = {y}"),
            );
        }
    }

    #[test]
    fn table2d_grid_points_return_stored_values() {
        let table = bilinear_table();
        let n2 = table.axis2().len();
        for (i, &x) in table.axis1().iter().enumerate() {
            for (j, &y) in table.axis2().iter().enumerate() {
                assert_eq!(
                    table.eval(x, y),
                    table.values()[i * n2 + j],
                    "grid point ({i}, {j})"
                );
            }
        }
    }

    #[test]
    fn grid_points_return_stored_values_bit_exactly() {
        let big = 1e16;
        let table = Table1d::new(vec![0.0, 1.0, 2.0], vec![big, 1.0, big]).expect("valid table");
        assert_eq!(table.eval(1.0), 1.0);
        let values = vec![big, big, big, big, 1.0, big, big, big, big];
        let table =
            Table2d::new(vec![0.0, 1.0, 2.0], vec![0.0, 1.0, 2.0], values).expect("valid table");
        assert_eq!(table.eval(1.0, 1.0), 1.0);
    }

    #[test]
    fn table2d_boundary_points_with_interior_other_axis() {
        let table = bilinear_table();
        for (x, y) in [(-2.0, 0.7), (4.0, 0.7), (0.6, 0.0), (0.6, 2.5)] {
            assert_close(
                table.eval(x, y),
                surface(x, y),
                &format!("x = {x}, y = {y}"),
            );
        }
    }

    #[test]
    fn table2d_extrapolates_beyond_each_end() {
        let table = bilinear_table();
        for (x, y) in [
            (-3.0, 0.7),
            (-10.0, 0.7),
            (5.5, 0.7),
            (50.0, 0.7),
            (0.6, -0.4),
            (0.6, 3.0),
            (0.6, 40.0),
        ] {
            assert_close(
                table.eval(x, y),
                surface(x, y),
                &format!("x = {x}, y = {y}"),
            );
        }
    }

    #[test]
    fn table2d_extrapolates_in_corners() {
        let table = bilinear_table();
        for (x, y) in [
            (-3.0, -0.4),
            (-3.0, 3.0),
            (5.5, -0.4),
            (5.5, 3.0),
            (1e3, -1e3),
            (-1e4, 1e4),
        ] {
            assert_close(
                table.eval(x, y),
                surface(x, y),
                &format!("x = {x}, y = {y}"),
            );
        }
    }

    #[test]
    fn table2d_exposes_axes_and_values() {
        let table = bilinear_table();
        let axis1 = [-2.0, -0.5, 0.25, 1.0, 4.0];
        let axis2 = [0.0, 0.1, 0.3, 1.0, 2.5];
        assert_eq!(table.axis1(), axis1.as_slice());
        assert_eq!(table.axis2(), axis2.as_slice());
        assert_eq!(table.values().len(), axis1.len() * axis2.len());
        let (row, col) = (1, 2);
        assert_eq!(
            table.values()[row * axis2.len() + col],
            surface(axis1[row], axis2[col])
        );
    }

    #[test]
    fn table2d_rejects_invalid_tables() {
        use NldmError::*;
        let cases = vec![
            (
                vec![1.0],
                vec![0.0, 1.0],
                vec![0.0; 2],
                AxisTooShort { axis: 1, len: 1 },
            ),
            (
                vec![0.0, 1.0],
                vec![1.0],
                vec![0.0; 2],
                AxisTooShort { axis: 2, len: 1 },
            ),
            (vec![], vec![], vec![], AxisTooShort { axis: 1, len: 0 }),
            (
                vec![0.0, 1.0],
                vec![0.0, 1.0],
                vec![0.0; 3],
                LengthMismatch {
                    expected: 4,
                    found: 3,
                },
            ),
            (
                vec![0.0, 1.0],
                vec![0.0, 1.0],
                vec![0.0; 5],
                LengthMismatch {
                    expected: 4,
                    found: 5,
                },
            ),
            (
                vec![0.0, 2.0, 1.0],
                vec![0.0, 1.0],
                vec![0.0; 6],
                NonIncreasingAxis { axis: 1, index: 2 },
            ),
            (
                vec![0.0, 1.0],
                vec![0.0, 1.0, 1.0],
                vec![0.0; 6],
                NonIncreasingAxis { axis: 2, index: 2 },
            ),
            (
                vec![0.0, f64::NAN, 1.0],
                vec![0.0, 1.0],
                vec![0.0; 6],
                NonFiniteAxis { axis: 1, index: 1 },
            ),
            (
                vec![0.0, 1.0],
                vec![f64::INFINITY, 2.0],
                vec![0.0; 4],
                NonFiniteAxis { axis: 2, index: 0 },
            ),
            (
                vec![0.0, 1.0],
                vec![0.0, 1.0],
                vec![0.0, 1.0, f64::NAN, 2.0],
                NonFiniteValue { index: 2 },
            ),
            (
                vec![0.0, 1.0],
                vec![0.0, 1.0],
                vec![0.0, f64::NEG_INFINITY, 2.0, 3.0],
                NonFiniteValue { index: 1 },
            ),
        ];
        for (axis1, axis2, values, want) in cases {
            assert_eq!(Table2d::new(axis1, axis2, values), Err(want));
        }
    }

    #[test]
    fn table2d_non_finite_query_propagates() {
        let table = bilinear_table();
        assert!(table.eval(f64::NAN, 0.7).is_nan());
        assert!(table.eval(0.6, f64::NAN).is_nan());
        assert!(!table.eval(f64::INFINITY, 0.7).is_finite());
        assert!(!table.eval(0.6, f64::NEG_INFINITY).is_finite());
    }

    #[test]
    fn table2d_interpolates_across_a_wide_segment_on_either_axis() {
        let wide = [-1e308, 1e308];
        let narrow = [0.0, 1.0];
        let values = || vec![1.0, 2.0, 3.0, 4.0];
        let wide_x = Table2d::new(wide.to_vec(), narrow.to_vec(), values()).expect("valid table");
        assert_eq!(wide_x.eval(1e308, 1.0), 4.0);
        assert_eq!(wide_x.eval(0.0, 1.0), 3.0);
        let wide_y = Table2d::new(narrow.to_vec(), wide.to_vec(), values()).expect("valid table");
        assert_eq!(wide_y.eval(1.0, 1e308), 4.0);
        assert_eq!(wide_y.eval(1.0, 0.0), 3.5);
    }

    #[test]
    fn bracket_is_exact_across_a_segment_wider_than_f64() {
        let axis = [-1e308, 1e308];
        assert_eq!(bracket(&axis, -1e308), (0, 0.0));
        assert_eq!(bracket(&axis, 0.0), (0, 0.5));
        assert_eq!(bracket(&axis, 1e308), (0, 1.0));
        let mixed = [-1e308, 1e308, f64::MAX];
        assert_eq!(bracket(&mixed, 0.0), (0, 0.5));
        assert_eq!(bracket(&mixed, f64::MAX), (1, 1.0));
    }

    #[test]
    fn nldm_error_is_a_displayable_std_error() {
        fn assert_is_error<E: std::error::Error>(_: &E) {}
        let err = Table1d::new(vec![0.0, 1.0], vec![0.0]).expect_err("length mismatch");
        assert_is_error(&err);
        assert_eq!(err.to_string(), "expected 2 values, found 1");
        let err = NldmError::AxisTooShort { axis: 2, len: 1 };
        assert_eq!(
            err.to_string(),
            "axis 2 has 1 point; at least 2 are required"
        );
    }
}
