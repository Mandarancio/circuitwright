//! Off-screen rendering: the window's frame of a shell, drawn without a
//! display and written to a PNG file.
//!
//! egui turns the frame into textured triangles; here they are rasterized
//! in software, over an opaque background, with the font atlas as the only
//! texture. Nothing opens a window or talks to a GPU, so `--screenshot`
//! works over ssh and in tests.

use std::fmt;
use std::path::Path;

use eframe::egui;
use egui::{Color32, Pos2, RawInput, Rect};

use crate::shell::Shell;
use crate::view::ui;

/// The size of the frame, in points: the window's minimum size.
pub const SIZE: [f32; 2] = [1200.0, 800.0];
/// Pixels per point of the rendered frame.
pub const PIXELS_PER_POINT: f32 = 1.0;
/// Why a screenshot could not be written.
#[derive(Debug)]
pub enum ScreenshotError {
    /// The frame could not be turned into a PNG.
    Encode(std::io::Error),
    /// The PNG could not be written to its file.
    Write(String, std::io::Error),
}

impl fmt::Display for ScreenshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Encode(error) => write!(f, "cannot encode the screenshot: {error}"),
            Self::Write(path, error) => write!(f, "cannot write {}: {error}", path),
        }
    }
}

impl std::error::Error for ScreenshotError {}

/// Draws `shell`'s frame and writes it as an RGBA PNG to `out`.
pub fn screenshot(shell: &mut Shell, out: &Path) -> Result<(), ScreenshotError> {
    let png = encode(&render(shell)).map_err(ScreenshotError::Encode)?;
    write(out, &png).map_err(|error| ScreenshotError::Write(out.display().to_string(), error))
}

/// How many frames are drawn before one is kept.
///
/// An egui window spends its first frame measuring itself, invisible, and
/// then fades in over [`egui::style::Style::animation_time`]; with
/// [`FRAME_TIME`] between frames, three show every overlay at full opacity.
const FRAMES: u32 = 3;
/// The time between two drawn frames, longer than any fade-in.
const FRAME_TIME: f64 = 1.0;

/// Draws `shell` off-screen: an RGBA image, `SIZE` points at
/// [`PIXELS_PER_POINT`], with every overlay settled.
pub fn render(shell: &mut Shell) -> Image {
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(PIXELS_PER_POINT);
    let background = ctx.style().visuals.panel_fill;
    let mut output = None;
    for frame in 0..FRAMES {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(SIZE[0], SIZE[1]),
            )),
            time: Some(f64::from(frame) * FRAME_TIME),
            ..Default::default()
        };
        output = Some(ctx.run(input, |ctx| ui(shell, ctx)))
    }
    let output = output.expect("at least one frame is drawn");
    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);

    // The font atlas is the one texture the frame uses: every glyph and
    // every box is a triangle into it.
    let font_atlas = ctx.fonts(|fonts| fonts.image());
    let mut image = Image::filled(background);
    for primitive in &primitives {
        let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive else {
            continue;
        };
        image.draw(mesh, primitive.clip_rect, &font_atlas);
    }
    image
}
fn write(out: &Path, png: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = out.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out, png)
}

/// An RGBA frame in software: the pixels a screenshot is written from.
pub struct Image {
    width: u32,
    height: u32,
    /// Premultiplied RGBA, row-major from the top left.
    pixels: Vec<[f32; 4]>,
}

impl Image {
    fn filled(background: Color32) -> Self {
        let [w, h] = SIZE.map(|side| (side * PIXELS_PER_POINT).round() as u32);
        // Opaque, so premultiplied is the color itself.
        let background = background.to_array().map(f32::from);
        Self {
            width: w,
            height: h,
            pixels: vec![background; (w * h) as usize],
        }
    }

    /// The image as 8-bit RGBA, alpha un-premultiplied and opaque.
    pub fn rgba8(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|[r, g, b, a]| {
                let a = a.clamp(0.0, 255.0);
                // Over an opaque background every pixel is opaque.
                let scale = if a > 0.0 { 255.0 / a } else { 0.0 };
                [r * scale, g * scale, b * scale, 255.0]
                    .map(|channel| channel.round().clamp(0.0, 255.0) as u8)
            })
            .collect()
    }

    /// Paints `mesh` into the image, within `clip`: every triangle, with
    /// its color from the vertices and its coverage from the font atlas.
    fn draw(&mut self, mesh: &egui::epaint::Mesh, clip: Rect, atlas: &egui::ColorImage) {
        let scale = PIXELS_PER_POINT;
        let clip = clip * scale;
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let corner = |index: u32| {
                let vertex = mesh.vertices[index as usize];
                let [r, g, b, a] = vertex.color.to_array();
                Corner {
                    pos: vertex.pos.to_vec2() * scale,
                    color: [r, g, b, a].map(f32::from),
                    uv: vertex.uv.to_vec2(),
                }
            };
            let (a, b, c) = (
                corner(triangle[0]),
                corner(triangle[1]),
                corner(triangle[2]),
            );
            let area = cross(b.pos - a.pos, c.pos - a.pos);
            if area == 0.0 {
                continue;
            }
            let min = a.pos.min(b.pos).min(c.pos).max(clip.min.to_vec2()).ceil();
            let max = a.pos.max(b.pos).max(c.pos).min(clip.max.to_vec2()).floor();
            let (x0, y0) = (min.x.max(0.0) as i32, min.y.max(0.0) as i32);
            let (x1, y1) = (
                (max.x.min(self.width as f32 - 1.0)) as i32,
                (max.y.min(self.height as f32 - 1.0)) as i32,
            );
            for y in y0..=y1 {
                for x in x0..=x1 {
                    // The pixel's center, as a GPU samples it.
                    let p = egui::vec2(x as f32 + 0.5, y as f32 + 0.5);
                    let (w0, w1, w2) = (
                        cross(b.pos - p, c.pos - p) / area,
                        cross(c.pos - p, a.pos - p) / area,
                        cross(a.pos - p, b.pos - p) / area,
                    );
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let mix = |a: f32, b: f32, c: f32| a * w0 + b * w1 + c * w2;
                    let color = std::array::from_fn::<f32, 4, _>(|channel| {
                        mix(a.color[channel], b.color[channel], c.color[channel])
                    });
                    let uv = egui::vec2(mix(a.uv.x, b.uv.x, c.uv.x), mix(a.uv.y, b.uv.y, c.uv.y));
                    let coverage = sample(atlas, uv)[3];
                    let source = color.map(|channel| channel * coverage);
                    self.blend(x, y, source);
                }
            }
        }
    }

    /// `source` over the pixel at (`x`, `y`), both premultiplied.
    fn blend(&mut self, x: i32, y: i32, source: [f32; 4]) {
        let index = y as usize * self.width as usize + x as usize;
        let destination = &mut self.pixels[index];
        let keep = 1.0 - source[3] / 255.0;
        for channel in 0..4 {
            destination[channel] = source[channel] + destination[channel] * keep;
        }
    }
}

/// The z of the cross product of `a` and `b`.
fn cross(a: egui::Vec2, b: egui::Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

/// A triangle corner in the image's pixel space.
struct Corner {
    pos: egui::Vec2,
    /// Premultiplied RGBA, 0 to 255.
    color: [f32; 4],
    uv: egui::Vec2,
}

/// The font atlas at `uv`: its white times its alpha, as premultiplied RGBA.
fn sample(atlas: &egui::ColorImage, uv: egui::Vec2) -> [f32; 4] {
    if uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0 {
        return [0.0; 4];
    }
    let [w, h] = atlas.size;
    let x = ((uv.x * w as f32) as usize).min(w - 1);
    let y = ((uv.y * h as f32) as usize).min(h - 1);
    // The atlas is white with the glyph coverage, already sharpened, in
    // its alpha; the GPU multiplies the vertex color by it as it is.
    let alpha = f32::from(atlas.pixels[y * w + x].a()) / 255.0;
    [alpha, alpha, alpha, alpha]
}

/// The image as a PNG file.
fn encode(image: &Image) -> std::io::Result<Vec<u8>> {
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&image.rgba8())?;
    }
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::TextureId;

    /// A project with the divider fixture on disk, so every scene (and
    /// every `Scene::open` of the cloned project) has something to draw.
    /// The directory is left on disk: the project only points at it.
    fn shell() -> Shell {
        let (dir, shell) = shell_with_fixture();
        std::mem::forget(dir);
        shell
    }

    /// Like `shell`, plus the directory path so a test can clean it up.
    fn shell_with_fixture() -> (std::path::PathBuf, Shell) {
        let dir = std::env::temp_dir().join(format!("cw-app-render-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let kicad_pro = dir.join("robot.kicad_pro");
        cw_kicad::project::init(&kicad_pro.to_string_lossy()).unwrap();
        // Load the divider fixture so scenes have something to render.
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../cw-kicad/fixtures/kicad-10/divider.kicad_sch"
        ))
        .unwrap();
        std::fs::write(dir.join("robot.kicad_sch"), text).unwrap();
        let project = cw_kicad::project::open(&kicad_pro).unwrap();
        (dir, Shell::new(project))
    }

    /// An empty project with no schematic on disk: the shell shows the
    /// bare sheet, nothing else.
    fn empty_shell() -> Shell {
        let dir =
            std::env::temp_dir().join(format!("cw-app-render-empty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let kicad_pro = dir.join("robot.kicad_pro");
        cw_kicad::project::init(&kicad_pro.to_string_lossy()).unwrap();
        let project = cw_kicad::project::open(&kicad_pro).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        Shell::new(project)
    }

    /// The frame, scaled down to a grid of cells, each the mean of its
    /// pixels: coarse enough to compare scenes without the exact glyph
    /// positions.
    fn cells(image: &Image, cells: usize) -> Vec<[u8; 3]> {
        let rgba = image.rgba8();
        let (w, h) = (image.width as usize, image.height as usize);
        let mut means = Vec::with_capacity(cells * cells);
        for cell_y in 0..cells {
            for cell_x in 0..cells {
                let mut sum = [0u64; 3];
                let mut count = 0;
                for y in cell_y * h / cells..(cell_y + 1) * h / cells {
                    for x in cell_x * w / cells..(cell_x + 1) * w / cells {
                        let pixel = &rgba[(y * w + x) * 4..][..3];
                        for channel in 0..3 {
                            sum[channel] += u64::from(pixel[channel]);
                        }
                        count += 1;
                    }
                }
                means.push(sum.map(|total| (total / count) as u8));
            }
        }
        means
    }

    #[test]
    fn a_frame_is_the_full_size_and_opaque() {
        let image = render(&mut shell());
        assert_eq!((image.width, image.height), (1200, 800));
        let rgba = image.rgba8();
        assert_eq!(rgba.len(), 1200 * 800 * 4);
        assert!(rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
        assert!(
            png::Decoder::new(&encode(&image).unwrap()[..])
                .read_info()
                .is_ok()
        );
    }

    #[test]
    fn the_frame_shows_the_status_line_and_a_bare_canvas() {
        let image = render(&mut empty_shell());
        let rgba = image.rgba8();
        // A shared slice, so `rows` can be called more than once.
        let rgba: &[u8] = &rgba;
        let rows = |ys: std::ops::Range<usize>, xs: std::ops::Range<usize>| -> Vec<u8> {
            ys.flat_map(|y| {
                xs.clone()
                    .flat_map(move |x| rgba[(y * 1200 + x) * 4..][..3].to_vec())
            })
            .collect()
        };
        // Bright pixels: text, wherever it is drawn.
        let bright = |ys: std::ops::Range<usize>, xs: std::ops::Range<usize>| {
            rows(ys, xs)
                .as_chunks::<3>().0.iter()
                .any(|pixel| pixel.iter().all(|c| *c > 100))
        };
        // The status line at the bottom, its text and its key hints.
        assert!(bright(778..800, 0..120), "no status line at the bottom");
        assert!(bright(778..800, 1000..1200), "no key hints on the right");
        // A project without a schematic: the canvas is the bare sheet, a
        // darker frame than the panels around it.
        let sheet: [u8; 3] = crate::view::SHEET.to_array()[..3].try_into().unwrap();
        assert!(
            rows(0..770, 0..1200)
                .as_chunks::<3>().0.iter()
                .all(|pixel| *pixel == sheet),
            "something drawn on the empty sheet"
        );
        // The status line is at the bottom, so the very first pixel of the
        // frame is the sheet (top-left), and the status line is not.
        let first_pixel: [u8; 3] = rgba[..3].try_into().unwrap();
        assert_eq!(first_pixel, sheet, "the top-left is the bare sheet");
    }

    #[test]
    fn every_scene_renders_differently() {
        let images: Vec<_> = crate::scene::Scene::ALL
            .iter()
            .map(|scene| cells(&render(&mut scene.open(shell().project().clone())), 24))
            .collect();
        for (i, a) in images.iter().enumerate() {
            for b in &images[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn the_help_overlay_is_drawn_over_the_center_of_the_canvas() {
        let normal = render(&mut shell());
        let help = render(&mut crate::scene::Scene::Help.open(shell().project().clone()));
        let (normal, help) = (normal.rgba8(), help.rgba8());
        // The window sits at the center; count the pixels it changed there,
        // as any single one may fall between its columns of text.
        let changed = (250..550)
            .flat_map(|y| (400..800).map(move |x| (y, x)))
            .filter(|&(y, x)| normal[(y * 1200 + x) * 4..][..3] != help[(y * 1200 + x) * 4..][..3])
            .count();
        assert!(changed > 1000, "{changed} pixels changed");
        // Away from the window and from any text, the frame is the normal one.
        for (x, y) in [(100, 100), (1100, 650), (600, 795)] {
            assert_eq!(
                normal[(y * 1200 + x) * 4..][..3],
                help[(y * 1200 + x) * 4..][..3],
                "({x}, {y})"
            );
        }
    }

    #[test]
    fn a_triangle_is_filled_by_its_vertices() {
        let mut image = Image::filled(Color32::from_rgb(24, 24, 24));
        let mesh = egui::epaint::Mesh {
            texture_id: TextureId::default(),
            ..Default::default()
        };
        let atlas = egui::ColorImage::filled([1, 1], Color32::WHITE);
        // A triangle with its right angle at the top left, over the center.
        let (a, b, c) = (
            egui::pos2(599.0, 399.0),
            egui::pos2(610.0, 399.0),
            egui::pos2(599.0, 410.0),
        );
        let vertex = |pos| egui::epaint::Vertex {
            pos,
            uv: egui::pos2(0.5, 0.5),
            color: Color32::from_rgba_premultiplied(200, 100, 50, 255),
        };
        let mesh = {
            let mut mesh = mesh;
            mesh.vertices = vec![vertex(a), vertex(b), vertex(c)];
            mesh.indices = vec![0, 1, 2];
            mesh
        };
        image.draw(&mesh, Rect::EVERYTHING, &atlas);
        let at = |x: usize, y: usize| image.rgba8()[(y * 1200 + x) * 4..][..3].to_vec();
        assert_eq!(at(600, 400), vec![200, 100, 50]);
        assert_eq!(at(620, 400), vec![24, 24, 24], "outside the triangle");
        assert_eq!(at(600, 420), vec![24, 24, 24], "outside the triangle");
    }

    #[test]
    fn a_triangle_outside_its_clip_rect_is_not_drawn() {
        let mut image = Image::filled(Color32::from_rgb(24, 24, 24));
        let vertex = |pos| egui::epaint::Vertex {
            pos,
            uv: egui::pos2(0.5, 0.5),
            color: Color32::from_rgba_premultiplied(200, 100, 50, 255),
        };
        let mesh = egui::epaint::Mesh {
            texture_id: TextureId::default(),
            vertices: vec![
                vertex(egui::pos2(100.0, 100.0)),
                vertex(egui::pos2(200.0, 100.0)),
                vertex(egui::pos2(100.0, 200.0)),
            ],
            indices: vec![0, 1, 2],
        };
        let atlas = egui::ColorImage::filled([1, 1], Color32::WHITE);
        image.draw(
            &mesh,
            Rect::from_min_size(egui::pos2(120.0, 120.0), egui::vec2(100.0, 100.0)),
            &atlas,
        );
        let at = |x: usize, y: usize| image.rgba8()[(y * 1200 + x) * 4..][..3].to_vec();
        assert_eq!(at(110, 110), vec![24, 24, 24], "outside the clip");
        assert_eq!(
            at(130, 130),
            vec![200, 100, 50],
            "inside the clip and the triangle"
        );
    }

    #[test]
    fn a_screenshot_is_written_to_its_file_and_its_directory() {
        let dir = std::env::temp_dir().join(format!("cw-app-shot-{}", uuid::Uuid::new_v4()));
        let out = dir.join("nested").join("shot.png");
        screenshot(&mut shell(), &out).unwrap();
        let file = std::fs::File::open(&out).unwrap();
        let mut reader = png::Decoder::new(file).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut pixels).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((info.width, info.height), (1200, 800));
        assert_eq!(info.color_type, png::ColorType::Rgba);
    }

    #[test]
    fn a_screenshot_that_cannot_be_written_is_an_error_naming_the_file() {
        let error = screenshot(&mut shell(), Path::new("/proc/shot.png")).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("/proc/shot.png"), "{text}");
    }
}
