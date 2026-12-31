//! `circuitwright --screenshot <scene> --out <png>`: rendering a scene to a
//! file, without a window.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use cw_app::scene::Scene;
use cw_kicad::project as files;

/// A temporary directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("cw-app-shot-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Creates `robot.kicad_pro` with its root sheet and sidecar inside.
    fn init_project(&self) -> PathBuf {
        files::init(&self.0.join("robot.kicad_pro").to_string_lossy()).unwrap();
        self.0.join("robot.kicad_pro")
    }

    /// Renders `scene` to `<scene>.png` in the scratch directory.
    fn screenshot(&self, scene: &str) -> (Output, PathBuf) {
        let out = self.0.join(format!("{scene}.png"));
        let output = Command::new(env!("CARGO_BIN_EXE_circuitwright"))
            .args(["--screenshot", scene, "--out"])
            .arg(&out)
            .arg(self.path())
            .output()
            .unwrap();
        (output, out)
    }
}

/// The pixels of a PNG file: its size and its RGBA rows.
struct Image {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

fn decode(path: &Path) -> Image {
    let file =
        std::fs::File::open(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut reader = png::Decoder::new(file).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    pixels.truncate(info.buffer_size());
    Image {
        width: info.width,
        height: info.height,
        pixels,
    }
}

fn failure(output: &Output) -> String {
    format!(
        "exit {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn a_scene_renders_to_a_png() {
    let scratch = Scratch::new();
    scratch.init_project();

    let (output, out) = scratch.screenshot("palette-query");
    assert!(output.status.success(), "{}", failure(&output));

    let image = decode(&out);
    assert!(out.metadata().unwrap().len() > 0);
    assert!(
        image.width >= 600 && image.height >= 400,
        "{}x{}",
        image.width,
        image.height
    );
    assert_eq!(
        image.pixels.len(),
        (image.width * image.height * 4) as usize
    );
    let colors: HashSet<&[u8; 4]> = image.pixels.as_chunks::<4>().0.iter().collect();
    assert!(colors.len() > 2, "a blank image: {colors:?}");
}

#[test]
fn scenes_render_differently() {
    let scratch = Scratch::new();
    scratch.init_project();

    let (normal, out) = scratch.screenshot("normal");
    assert!(normal.status.success(), "{}", failure(&normal));
    let normal = decode(&out);
    let (help, out) = scratch.screenshot("help");
    assert!(help.status.success(), "{}", failure(&help));
    let help = decode(&out);

    assert_eq!((normal.width, normal.height), (help.width, help.height));
    assert_ne!(normal.pixels, help.pixels);
}

#[test]
fn an_unknown_scene_fails_and_lists_the_available_ones() {
    let scratch = Scratch::new();
    scratch.init_project();

    let (output, out) = scratch.screenshot("nope");
    assert_eq!(output.status.code(), Some(2), "{}", failure(&output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("nope"), "{stderr}");
    for scene in Scene::ALL {
        assert!(stderr.contains(scene.name()), "{stderr}");
    }
    assert!(!out.exists(), "{} was written", out.display());
}
