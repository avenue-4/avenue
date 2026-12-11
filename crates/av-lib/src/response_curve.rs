//! Piecewise-linear response curve.
//! Used throughout the game to map an input value to an output value via linear interpolation between control points. Examples include distance-to-effect-strength, population-to-demand, crime curves, etc.
//! Internally stores precomputed per-segment data for fast evaluation: each segment caches its previous input, previous output, and slope, so `GetOutputValue` only needs a binary search + one multiply-add.
/// One control point as authored: (input, output).
use framework::cast::*;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveControlPoint {
    pub x: f32,
    pub y: f32,
}

/// Precomputed segment data matching the original's `ResponseCurveData` struct.
/// Layout: [input, output, `prev_input`, `prev_output`, slope] — 20 bytes in C.
#[derive(Clone, Copy, Debug)]
struct ResponseCurveData {
    input: f32,
    output: f32,
    prev_input: f32,
    prev_output: f32,
    slope: f32,
}

pub struct ResponseCurve {
    data: Vec<ResponseCurveData>,
}

impl ResponseCurve {
    pub fn new() -> Self {
        Self { data: Vec::new() }
    }

    /// `SetResponseCurveData` — build from a list of (input, output) points.
    /// Points should be sorted by input. The original silently drops segments
    /// where the input delta is essentially zero relative to the (signed) output
    /// delta; a flat segment (|dy| < 1e-10) is kept with slope 0.
    ///
    /// Returns true if the input was non-empty.
    pub fn set_data(&mut self, points: &[CurveControlPoint]) -> bool {
        self.data.clear();

        let count = points.len();
        if count == 0 {
            return false;
        }

        for i in 0..count {
            let input = points[i].x;
            let output = points[i].y;

            let (prev_input, prev_output) =
                if i == 0 { (f32::MIN, output) } else { (points[i - 1].x, points[i - 1].y) };

            let dy = output - prev_output;
            let dx = input - prev_input;

            // and: dx > dy * 1e-10 → slope = dy/dx, else skip slope
            let slope = if 1e-10f64 > f64::from(dy.abs()) {
                0.0
            } else if f64::from(dx) > f64::from(dy) * 1e-10 {
                dy / dx
            } else {
                // Degenerate segment: the point is dropped entirely.
                continue;
            };

            self.data.push(ResponseCurveData { input, output, prev_input, prev_output, slope });
        }

        !points.is_empty()
    }

    /// `GetOutputValue` — binary search + linear interpolation.
    ///
    /// Matches the original's exact algorithm:
    /// 1. Binary search for the segment containing the input value
    /// 2. If input <= first point's input: return first point's output
    /// 3. If input >= last point's input: return last point's output
    /// 4. Otherwise: `prev_output` + slope * (input - `prev_input`)
    pub fn get_output_value(&self, input: f32) -> f32 {
        let n = self.data.len();
        if n == 0 {
            return 0.0;
        }
        if n < 2 {
            return self.data[0].output;
        }

        // Binary search matching the original's do-while with (lo+hi)>>1
        let last = n - 1;
        let mut lo: i32 = 0;
        let mut hi: i32 = last.trunc::<i32>();

        while hi >= lo {
            let mid = (lo + hi) >> 1;
            let mid_input = self.data[mid.wrap::<usize>()].input;
            if mid_input > input {
                hi = mid;
                // If they converged and point is higher, break
                if hi <= lo {
                    break;
                }
            } else {
                lo = mid + 1;
                if hi < lo {
                    break;
                }
            }
        }

        // lo is now the index of the segment to use
        if lo > 0 {
            if lo < last.trunc::<i32>() || input < self.data[last].input {
                // Interpolate within the segment
                let seg = &self.data[lo.wrap::<usize>()];
                return seg.prev_output + seg.slope * (input - seg.prev_input);
            }
            // Beyond or at the last point: clamp to last output
            return self.data[last].output;
        }

        // Before or at the first point: return first output
        self.data[0].output
    }

    /// `GetMaxInputValue` — returns the input value of the last control point.
    pub fn get_max_input_value(&self) -> Option<f32> {
        self.data.last().map(|d| d.input)
    }

    /// `GetMinInputValue` — returns the input value of the first control point.
    pub fn get_min_input_value(&self) -> Option<f32> {
        self.data.first().map(|d| d.input)
    }

    /// Number of control points.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Loads the curve from a property. Segments are taken exactly as the conversion produces them, so any points dropped during conversion and the resulting slopes are kept unchanged. The curve is left untouched when `prop` is null.
    pub fn set_response_curve_data_from_property(&mut self, prop: Option<&dyn av_iface::PropertyInterface>) -> bool {
        if prop.is_none() {
            return false;
        }
        let mut c = av_iface::types::ResponseCurve::new();
        let r = c.set_response_curve_data_from_property(prop);
        self.assign_from_iface(&c);
        r
    }

    /// Copies the segments of the av_iface curve (same 20-byte `ResponseCurveData`) into this one.
    pub fn assign_from_iface(&mut self, c: &av_iface::types::ResponseCurve) {
        self.data = c.data[..c.count.max(0).wrap::<usize>()]
            .iter()
            .map(|d| ResponseCurveData {
                input: d.x,
                output: d.y,
                prev_input: d.prev_x,
                prev_output: d.prev_y,
                slope: d.slope,
            })
            .collect();
    }

    /// Extract the original control points back out.
    pub fn get_points(&self) -> Vec<CurveControlPoint> {
        self.data.iter().map(|d| CurveControlPoint { x: d.input, y: d.output }).collect()
    }
}

impl Default for ResponseCurve {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for ResponseCurve {
    fn clone(&self) -> Self {
        Self { data: self.data.clone() }
    }
}

#[cfg(test)]
mod tests;
