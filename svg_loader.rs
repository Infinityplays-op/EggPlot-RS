use kurbo::{BezPath, PathEl, Point};
use std::path::Path;
use usvg::tiny_skia_path::PathSegment;

/// A single continuous stroke (pen down -> move along points -> pen up)
pub type Polyline = Vec<Point>;

pub struct SvgShape {
    pub outlines: Vec<Polyline>,
    pub has_stroke: bool,
    pub has_fill: bool,
}

pub struct PlotDocument {
    pub shapes: Vec<SvgShape>,
    pub polylines: Vec<Polyline>,
    pub width: f64,
    pub height: f64,
}

impl PlotDocument {
    pub fn from_file(
        path: &Path,
        enable_hatch: bool,
        hatch_spacing: f64,
        optimize: bool,
    ) -> Result<Self, String> {
        let svg_data = std::fs::read(path).map_err(|e| e.to_string())?;
        let options = usvg::Options::default();
        let tree = usvg::Tree::from_data(&svg_data, &options).map_err(|e| e.to_string())?;

        let size = tree.size();
        let mut shapes = Vec::new();

        extract_group(tree.root(), &mut shapes);

        // Normalize all points so the top-left of the actual drawing starts at (0, 0)
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);

        for shape in &shapes {
            for poly in &shape.outlines {
                for pt in poly {
                    min_x = min_x.min(pt.x);
                    min_y = min_y.min(pt.y);
                    max_x = max_x.max(pt.x);
                    max_y = max_y.max(pt.y);
                }
            }
        }

        let (width, height) = if min_x.is_finite() && min_y.is_finite() {
            for shape in &mut shapes {
                for poly in &mut shape.outlines {
                    for pt in poly {
                        pt.x -= min_x;
                        pt.y -= min_y;
                    }
                }
            }
            ((max_x - min_x).max(1.0), (max_y - min_y).max(1.0))
        } else {
            (size.width() as f64, size.height() as f64)
        };

        let mut doc = Self {
            shapes,
            polylines: Vec::new(),
            width,
            height,
        };
        doc.rebuild_polylines(enable_hatch, hatch_spacing, optimize);
        Ok(doc)
    }

    /// Rebuilds the flat list of polylines whenever hatch or optimization settings change
    pub fn rebuild_polylines(&mut self, enable_hatch: bool, hatch_spacing: f64, optimize: bool) {
        self.polylines.clear();

        for shape in &self.shapes {
            if enable_hatch && shape.has_fill {
                let hatches = generate_hatch_lines(&shape.outlines, hatch_spacing);
                self.polylines.extend(hatches);
            }

            if shape.has_stroke || (!enable_hatch && shape.has_fill) {
                self.polylines.extend(shape.outlines.clone());
            }
        }

        if optimize {
            self.optimize_paths();
        }
    }

    /// Reorders, reverses, and stitches touching polylines to eliminate unnecessary pen lifts
    pub fn optimize_paths(&mut self) {
        if self.polylines.len() < 2 {
            return;
        }

        let mut remaining: Vec<Polyline> =
            self.polylines.drain(..).filter(|p| p.len() >= 2).collect();

        let mut sorted: Vec<Polyline> = Vec::with_capacity(remaining.len());
        let mut current_pos = Point::new(0.0, 0.0);

        // Threshold (in SVG units) below which two endpoints are stitched into one stroke
        let stitch_dist_sq = 1.5_f64 * 1.5_f64;

        while !remaining.is_empty() {
            let mut best_idx = 0;
            let mut best_dist_sq = f64::INFINITY;
            let mut reverse = false;

            for (i, poly) in remaining.iter().enumerate() {
                let start = poly[0];
                let end = poly[poly.len() - 1];

                let dist_start = current_pos.distance_squared(start);
                if dist_start < best_dist_sq {
                    best_dist_sq = dist_start;
                    best_idx = i;
                    reverse = false;
                }

                let dist_end = current_pos.distance_squared(end);
                if dist_end < best_dist_sq {
                    best_dist_sq = dist_end;
                    best_idx = i;
                    reverse = true;
                }
            }

            let mut next_poly = remaining.swap_remove(best_idx);
            if reverse {
                next_poly.reverse();
            }

            if let Some(&last) = next_poly.last() {
                current_pos = last;
            }

            // If this stroke starts right where the previous stroke ended, merge them
            // so the pen stays down instead of lifting and dropping on every segment!
            if let Some(prev_poly) = sorted.last_mut() {
                if best_dist_sq <= stitch_dist_sq {
                    prev_poly.extend_from_slice(&next_poly[1..]);
                    continue;
                }
            }

            sorted.push(next_poly);
        }

        self.polylines = sorted;
    }

    /// Calculates total pen-up air travel distance (in SVG units) for comparison
    pub fn total_travel_distance(&self) -> f64 {
        let mut total = 0.0;
        let mut last_end: Option<Point> = None;

        for poly in &self.polylines {
            if let (Some(&first), Some(&last)) = (poly.first(), poly.last()) {
                if let Some(prev) = last_end {
                    total += prev.distance(first);
                }
                last_end = Some(last);
            }
        }
        total
    }
}

fn extract_group(group: &usvg::Group, shapes: &mut Vec<SvgShape>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => extract_group(g, shapes),
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }

                let has_fill = path
                    .fill()
                    .map(|f| f.opacity().get() > 0.01)
                    .unwrap_or(false);

                let has_stroke = path
                    .stroke()
                    .map(|s| s.opacity().get() > 0.01)
                    .unwrap_or(false);

                if has_stroke || has_fill {
                    let mut outlines = Vec::new();
                    flatten_usvg_path(path, &mut outlines);
                    shapes.push(SvgShape {
                        outlines,
                        has_stroke,
                        has_fill,
                    });
                }
            }
            _ => {}
        }
    }
}

fn flatten_usvg_path(path: &usvg::Path, polylines: &mut Vec<Polyline>) {
    let mut bez = BezPath::new();
    let transform = path.abs_transform();

    let map_pt = |p: usvg::tiny_skia_path::Point| -> Point {
        let mut pt = p;
        transform.map_point(&mut pt);
        Point::new(pt.x as f64, pt.y as f64)
    };

    for seg in path.data().segments() {
        match seg {
            PathSegment::MoveTo(p) => bez.push(PathEl::MoveTo(map_pt(p))),
            PathSegment::LineTo(p) => bez.push(PathEl::LineTo(map_pt(p))),
            PathSegment::QuadTo(p1, p2) => bez.push(PathEl::QuadTo(map_pt(p1), map_pt(p2))),
            PathSegment::CubicTo(p1, p2, p3) => {
                bez.push(PathEl::CurveTo(map_pt(p1), map_pt(p2), map_pt(p3)))
            }
            PathSegment::Close => bez.push(PathEl::ClosePath),
        }
    }

    let mut current_line = Vec::new();
    kurbo::flatten(bez, 0.06, |el| match el {
        PathEl::MoveTo(p) => {
            if !current_line.is_empty() {
                polylines.push(std::mem::take(&mut current_line));
            }
            current_line.push(p);
        }
        PathEl::LineTo(p) => current_line.push(p),
        PathEl::ClosePath => {
            if let Some(&first) = current_line.first() {
                current_line.push(first);
            }
            if !current_line.is_empty() {
                polylines.push(std::mem::take(&mut current_line));
            }
        }
        _ => {}
    });

    if !current_line.is_empty() {
        polylines.push(current_line);
    }
}

fn generate_hatch_lines(polygons: &[Polyline], spacing: f64) -> Vec<Polyline> {
    let mut hatches = Vec::new();
    let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);

    let mut closed_polys: Vec<Polyline> = Vec::new();
    for poly in polygons {
        if poly.len() < 3 {
            continue;
        }
        let mut ring = poly.clone();
        if ring.first() != ring.last() {
            if let Some(&first) = ring.first() {
                ring.push(first);
            }
        }
        for pt in &ring {
            min_y = min_y.min(pt.y);
            max_y = max_y.max(pt.y);
        }
        closed_polys.push(ring);
    }

    if !min_y.is_finite() || spacing <= 0.1 {
        return hatches;
    }

    let mut y = min_y + spacing * 0.5;
    while y < max_y {
        let mut intersections = Vec::new();

        for poly in &closed_polys {
            for window in poly.windows(2) {
                let p1 = window[0];
                let p2 = window[1];

                if (p1.y <= y && p2.y > y) || (p2.y <= y && p1.y > y) {
                    let t = (y - p1.y) / (p2.y - p1.y);
                    let x = p1.x + t * (p2.x - p1.x);
                    intersections.push(x);
                }
            }
        }

        intersections.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

        for pair in intersections.chunks_exact(2) {
            if (pair[1] - pair[0]).abs() > 0.2 {
                hatches.push(vec![Point::new(pair[0], y), Point::new(pair[1], y)]);
            }
        }

        y += spacing;
    }

    hatches
}
