//! A software rasteriser with a depth buffer.
//!
//! egui paints triangles in order and has no depth test, which a board
//! needs: a pad lies a few hundredths of a millimetre above triangles as
//! large as the board. Drawing in software keeps the view independent of a
//! GPU, so it also renders off-screen and in tests.

use crate::{Camera, DrawMode, Lit, Model};
use egui::{Color32, ColorImage};
use glam::Vec3;

/// The nearest a point is drawn, in millimetres from the camera.
const NEAR: f32 = 0.1;
/// The share of a face's colour it keeps when the light only grazes it.
const AMBIENT: f32 = 0.35;

/// How much of its own colour a part that is pointed out keeps.
const KEPT: f32 = 0.35;

/// What is to be seen of a part in an image.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// The left and the top edge, in pixels.
    pub at: [usize; 2],
    /// From there: white where the part is, and clear elsewhere.
    pub mask: ColorImage,
}

/// Draws `model` as `camera` sees it, `size` pixels, over `background`,
/// with `lit` pointed out. Tells where the parts `marked` are to be seen.
pub fn render(
    model: &Model,
    lit: &Lit,
    marked: &[String],
    camera: &Camera,
    mode: DrawMode,
    size: [usize; 2],
    background: Color32,
) -> (ColorImage, Vec<Option<Seen>>) {
    let mut target = Target {
        image: ColorImage::filled(size, background),
        nearness: vec![0.0; size[0] * size[1]],
        owners: if marked.is_empty() { Vec::new() } else { vec![0; size[0] * size[1]] },
        owner: 0,
    };
    if target.image.pixels.is_empty() {
        return (target.image, vec![None; marked.len()]);
    }
    let of = |name: &String| marked.iter().position(|marked| marked == name);
    let owned: Vec<_> = model.parts.iter().filter_map(|part| Some((part.1.clone(), of(&part.0)?))).collect();
    let view = camera.view();
    // The light comes from over the viewer's right shoulder.
    let light = Vec3::new(0.3, 0.5, 1.0).normalize();
    let focal = size[1] as f32 / (2.0 * (camera.fov / 2.0).tan());
    let project = |eye: Vec3| Projected {
        x: f64::from(size[0] as f32 / 2.0 + eye.x / -eye.z * focal),
        y: f64::from(size[1] as f32 / 2.0 - eye.y / -eye.z * focal),
        nearness: f64::from(1.0 / -eye.z),
    };
    let parts = model.parts.iter().filter(|part| lit.parts.contains(&part.0));
    let ranges: Vec<_> = parts.map(|part| part.1.clone()).collect();
    let tint = |index: usize, colour: [u8; 3]| match ranges.iter().any(|r| r.contains(&index)) {
        true => std::array::from_fn(|i| {
            (f32::from(colour[i]) * KEPT + f32::from(lit.colour[i]) * (1.0 - KEPT)) as u8
        }),
        false => colour,
    };
    for (index, triangle) in model.triangles.iter().chain(&lit.extra).enumerate() {
        let eye = triangle.corners.map(|corner| view.transform_point3(corner));
        // Exported solids do not all wind the same way: light both sides.
        let normal = (eye[1] - eye[0]).cross(eye[2] - eye[0]).normalize_or_zero();
        let shade = match index < model.triangles.len() {
            true => AMBIENT + (1.0 - AMBIENT) * normal.dot(light).abs(),
            // What is pointed out besides is a mark, not a thing.
            false => 1.0,
        };
        let [r, g, b] = tint(index, triangle.colour)
            .map(|channel| (f32::from(channel) * shade) as u8);
        let colour = Color32::from_rgb(r, g, b);

        let owner = owned.iter().find(|(range, _)| range.contains(&index));
        target.owner = owner.map_or(0, |(_, number)| *number as u32 + 1);

        let (clipped, count) = clip_near(eye);
        let corners = &clipped[..count];
        match mode {
            DrawMode::Shaded => {
                for i in 2..corners.len() {
                    target.fill(
                        [corners[0], corners[i - 1], corners[i]].map(project),
                        colour,
                    );
                }
            }
            DrawMode::Wireframe => {
                for (i, corner) in corners.iter().enumerate() {
                    let next = corners[(i + 1) % corners.len()];
                    target.line(project(*corner), project(next), colour);
                }
            }
        }
    }
    let seen = target.seen(marked.len());
    (target.image, seen)
}

/// The names of the piece of `model` that is nearest at the point `at` of an
/// image `size` large, both in pixels: its own and those of what it is in, as
/// a body is in its part.
pub fn pick<'a>(
    model: &'a Model,
    camera: &Camera,
    size: [f32; 2],
    at: [f32; 2],
) -> impl Iterator<Item = &'a str> {
    let view = camera.view();
    let focal = size[1] / (2.0 * (camera.fov / 2.0).tan());
    let ray = Vec3::new((at[0] - size[0] / 2.0) / focal, (size[1] / 2.0 - at[1]) / focal, -1.0);
    let mut nearest = (f32::INFINITY, None);
    for (index, triangle) in model.triangles.iter().enumerate() {
        let [a, b, c] = triangle.corners.map(|corner| view.transform_point3(corner));
        // Where the ray, which begins at the eye, meets the plane, and where
        // that is between the corners.
        let (ab, ac) = (b - a, c - a);
        let across = ray.cross(ac);
        let area = ab.dot(across);
        if area == 0.0 {
            continue;
        }
        let u = -a.dot(across) / area;
        let along = (-a).cross(ab);
        let v = ray.dot(along) / area;
        let depth = ac.dot(along) / area;
        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && depth >= NEAR && depth < nearest.0 {
            nearest = (depth, Some(index));
        }
    }
    let on = move |part: &&(String, std::ops::Range<usize>)| {
        nearest.1.is_some_and(|index| part.1.contains(&index))
    };
    model.parts.iter().filter(on).map(|part| part.0.as_str())
}

/// The part of an eye-space triangle in front of the near plane: up to four
/// corners, and how many there are.
fn clip_near(corners: [Vec3; 3]) -> ([Vec3; 4], usize) {
    let mut out = [Vec3::ZERO; 4];
    let mut count = 0;
    for i in 0..3 {
        let (a, b) = (corners[i], corners[(i + 1) % 3]);
        let (a_in, b_in) = (a.z <= -NEAR, b.z <= -NEAR);
        if a_in {
            out[count] = a;
            count += 1;
        }
        if a_in != b_in {
            out[count] = a.lerp(b, (-NEAR - a.z) / (b.z - a.z));
            count += 1;
        }
    }
    (out, count)
}

/// A point on the image. `nearness` is one over the distance, the depth
/// that stays linear across the screen.
#[derive(Clone, Copy)]
struct Projected {
    x: f64,
    y: f64,
    nearness: f64,
}

/// The image being drawn and how near each of its pixels is.
struct Target {
    image: ColorImage,
    nearness: Vec<f32>,
    /// The marked part that each pixel shows, from 1; empty if none is marked.
    owners: Vec<u32>,
    /// That of what is being drawn.
    owner: u32,
}

impl Target {
    /// Where each of `count` marked parts is to be seen.
    fn seen(&self, count: usize) -> Vec<Option<Seen>> {
        let width = self.image.size[0];
        let mut boxes: Vec<Option<[usize; 4]>> = vec![None; count];
        for (index, owner) in self.owners.iter().enumerate().filter(|(_, owner)| **owner != 0) {
            let (x, y) = (index % width, index / width);
            let [left, top, right, bottom] = boxes[*owner as usize - 1].unwrap_or([x, y, x, y]);
            boxes[*owner as usize - 1] = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
        }
        let mask = |(number, place): (usize, Option<[usize; 4]>)| {
            let [left, top, right, bottom] = place?;
            let mut mask = ColorImage::filled([right - left + 1, bottom - top + 1], Color32::TRANSPARENT);
            for (x, y) in (top..=bottom).flat_map(|y| (left..=right).map(move |x| (x, y))) {
                if self.owners[y * width + x] as usize == number + 1 {
                    mask[(x - left, y - top)] = Color32::WHITE;
                }
            }
            Some(Seen { at: [left, top], mask })
        };
        boxes.into_iter().enumerate().map(mask).collect()
    }

    /// Paints a pixel unless something nearer is there.
    fn put(&mut self, x: usize, y: usize, nearness: f64, colour: Color32) {
        let index = y * self.image.size[0] + x;
        let nearness = nearness as f32;
        if nearness > self.nearness[index] {
            self.nearness[index] = nearness;
            self.image.pixels[index] = colour;
            if let Some(owner) = self.owners.get_mut(index) {
                *owner = self.owner;
            }
        }
    }

    fn fill(&mut self, [a, b, c]: [Projected; 3], colour: Color32) {
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if area == 0.0 {
            return;
        }
        let [width, height] = self.image.size;
        // The pixels whose centres lie within the triangle's box.
        let first = |v: f64| (v - 0.5).ceil().max(0.0) as usize;
        let end =
            |v: f64, limit: usize| ((v - 0.5).floor() + 1.0).clamp(0.0, limit as f64) as usize;
        let columns = first(a.x.min(b.x).min(c.x))..end(a.x.max(b.x).max(c.x), width);
        let rows = first(a.y.min(b.y).min(c.y))..end(a.y.max(b.y).max(c.y), height);
        for y in rows {
            let py = y as f64 + 0.5;
            for x in columns.clone() {
                let px = x as f64 + 0.5;
                let wb = ((px - a.x) * (c.y - a.y) - (py - a.y) * (c.x - a.x)) / area;
                let wc = ((b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x)) / area;
                let wa = 1.0 - wb - wc;
                if wa >= 0.0 && wb >= 0.0 && wc >= 0.0 {
                    let nearness = wa * a.nearness + wb * b.nearness + wc * c.nearness;
                    self.put(x, y, nearness, colour);
                }
            }
        }
    }

    fn line(&mut self, a: Projected, b: Projected, colour: Color32) {
        let [width, height] = self.image.size;
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        // The stretch of the line, 0 at `a` and 1 at `b`, over the image.
        let (mut from, mut to) = (0.0f64, 1.0f64);
        for (start, delta, limit) in [(a.x, dx, width), (a.y, dy, height)] {
            let limit = limit as f64;
            if delta == 0.0 {
                if start < 0.0 || start >= limit {
                    return;
                }
                continue;
            }
            let (t0, t1) = (-start / delta, (limit - start) / delta);
            from = from.max(t0.min(t1));
            to = to.min(t0.max(t1));
        }
        if from > to {
            return;
        }
        let steps = ((to - from) * dx.abs().max(dy.abs())).ceil().max(1.0) as usize;
        for step in 0..=steps {
            let t = from + (to - from) * step as f64 / steps as f64;
            let x = ((a.x + t * dx) as usize).min(width - 1);
            let y = ((a.y + t * dy) as usize).min(height - 1);
            self.put(x, y, a.nearness + t * (b.nearness - a.nearness), colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Triangle;

    const BACKGROUND: Color32 = Color32::from_rgb(1, 2, 3);
    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];

    /// A triangle facing z, around the origin, `size` large at depth `z`.
    fn triangle(size: f32, z: f32, colour: [u8; 3]) -> Triangle {
        Triangle {
            corners: [
                Vec3::new(-size, -size, z),
                Vec3::new(size, -size, z),
                Vec3::new(0.0, size, z),
            ],
            colour,
        }
    }

    /// Straight down the z axis, from 100 mm.
    fn camera() -> Camera {
        Camera {
            yaw: 0.0,
            pitch: 0.0,
            distance: 100.0,
            ..Camera::default()
        }
    }

    fn draw(triangles: Vec<Triangle>, camera: &Camera, mode: DrawMode) -> ColorImage {
        render(&Model { triangles, ..Model::default() }, &Lit::default(), &[], camera, mode, [101, 101], BACKGROUND).0
    }

    #[test]
    fn a_triangle_covers_the_centre_and_not_the_corner() {
        let image = draw(vec![triangle(10.0, 0.0, RED)], &camera(), DrawMode::Shaded);
        let centre = image[(50, 50)];
        assert!(centre.r() > 100 && centre.b() == 0, "{centre:?}");
        assert_eq!(image[(0, 0)], BACKGROUND);
    }

    #[test]
    fn the_nearer_triangle_wins_in_either_order() {
        // A pad 0.035 mm over a large board face.
        let near = triangle(5.0, 0.035, RED);
        let far = triangle(30.0, 0.0, BLUE);
        for order in [vec![near, far], vec![far, near]] {
            let centre = draw(order, &camera(), DrawMode::Shaded)[(50, 50)];
            assert!(centre.r() > 0 && centre.b() == 0, "{centre:?}");
        }
    }

    #[test]
    fn the_nearest_piece_at_a_point_is_picked() {
        let triangles = vec![triangle(30.0, 0.0, BLUE), triangle(5.0, 2.0, RED)];
        let model =
            Model { triangles, parts: vec![("board".into(), 0..1), ("R_0805".into(), 1..2), ("R1".into(), 1..2)] };
        let at = |x, y| pick(&model, &camera(), [101.0, 101.0], [x, y]).collect::<Vec<_>>();
        // Where it is drawn red, and nowhere else.
        let image = render(&model, &Lit::default(), &[], &camera(), DrawMode::Shaded, [101, 101], BACKGROUND).0;
        for (x, y) in (0..101).flat_map(|x| (0..101).map(move |y| (x, y))) {
            let name = match image[(x, y)] {
                BACKGROUND => vec![],
                colour if colour.r() > 0 => vec!["R_0805", "R1"],
                _ => vec!["board"],
            };
            assert_eq!(at(x as f32 + 0.5, y as f32 + 0.5), name, "{x}, {y}");
        }
        assert_eq!(at(50.5, 50.5), ["R_0805", "R1"]);
    }

    #[test]
    fn a_marked_part_is_seen_where_nothing_hides_it() {
        // Behind a board, before it, and one that is not there.
        let triangles = vec![triangle(5.0, -2.0, RED), triangle(30.0, 0.0, BLUE), triangle(5.0, 2.0, RED)];
        let model = Model { triangles, parts: vec![("D1".into(), 0..1), ("board".into(), 1..2), ("D2".into(), 2..3)] };
        let marked = ["D1", "D2", "D3"].map(String::from);
        let (image, seen) = render(&model, &Lit::default(), &marked, &camera(), DrawMode::Shaded, [101, 101], BACKGROUND);
        let [None, Some(seen), None] = &seen[..] else { panic!("{seen:?}") };
        for (x, y) in (0..101usize).flat_map(|x| (0..101usize).map(move |y| (x, y))) {
            let [column, row] = [x.wrapping_sub(seen.at[0]), y.wrapping_sub(seen.at[1])];
            let is_in = column < seen.mask.size[0] && row < seen.mask.size[1];
            assert_eq!(is_in && seen.mask[(column, row)] == Color32::WHITE, image[(x, y)].r() > 1, "{x}, {y}");
        }
    }

    #[test]
    fn both_sides_of_a_face_are_drawn() {
        let mut back = triangle(10.0, 0.0, RED);
        back.corners.swap(0, 1);
        let image = draw(vec![back], &camera(), DrawMode::Shaded);
        assert!(image[(50, 50)].r() > 100);
    }

    #[test]
    fn a_triangle_behind_the_camera_is_not_drawn() {
        let image = draw(
            vec![triangle(10.0, 200.0, RED)],
            &camera(),
            DrawMode::Shaded,
        );
        assert!(image.pixels.iter().all(|p| *p == BACKGROUND));
    }

    #[test]
    fn a_triangle_crossing_the_camera_plane_is_clipped() {
        // A floor running from far ahead to behind the camera.
        let floor = Triangle {
            corners: [
                Vec3::new(-500.0, -5.0, 300.0),
                Vec3::new(500.0, -5.0, 300.0),
                Vec3::new(0.0, -5.0, -500.0),
            ],
            colour: RED,
        };
        for mode in [DrawMode::Shaded, DrawMode::Wireframe] {
            let image = draw(vec![floor], &camera(), mode);
            let above: Vec<_> = (0..50).map(|y| image[(50, y)]).collect();
            assert!(
                above.iter().all(|p| *p == BACKGROUND),
                "nothing above the horizon"
            );
        }
        let image = draw(vec![floor], &camera(), DrawMode::Shaded);
        assert!(image[(50, 90)].r() > 0, "the floor fills the bottom");
    }

    #[test]
    fn wireframe_leaves_the_face_open() {
        let image = draw(
            vec![triangle(30.0, 0.0, RED)],
            &camera(),
            DrawMode::Wireframe,
        );
        assert_eq!(image[(50, 50)], BACKGROUND);
        assert!(image.pixels.iter().any(|p| *p != BACKGROUND), "edges drawn");
    }

    #[test]
    fn an_empty_pane_renders_an_empty_image() {
        let model = Model {
            parts: Vec::new(),
            triangles: vec![triangle(1.0, 0.0, RED)],
        };
        let image = render(&model, &Lit::default(), &[], &camera(), DrawMode::Shaded, [0, 10], BACKGROUND).0;
        assert!(image.pixels.is_empty());
    }

    #[test]
    fn a_part_that_is_pointed_out_takes_on_the_colour() {
        let far = triangle(10.0, 0.0, [0, 0, 200]);
        let model = Model { triangles: vec![far], parts: vec![("R1".into(), 0..1)] };
        let colour = [250, 180, 0];
        let red = |parts: &[&str], extra: Vec<Triangle>| {
            let parts = parts.iter().map(|part| part.to_string()).collect();
            let lit = Lit { parts, extra, colour };
            let image = render(&model, &lit, &[], &camera(), DrawMode::Shaded, [101, 101], BACKGROUND).0;
            image.pixels[50 * 101 + 50].r()
        };
        assert_eq!(red(&["R2"], Vec::new()), 0);
        assert!(red(&["R1"], Vec::new()) > 100);
        assert!(red(&[], vec![triangle(10.0, 1.0, colour)]) > 100, "what is extra is drawn");
    }
}
