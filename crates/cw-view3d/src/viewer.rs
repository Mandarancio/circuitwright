//! The egui widget: a camera on a model, and the pointer.

use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;

use crate::camera::eased;
use crate::{Camera, DrawMode, Lit, Model, raster};

/// How long the camera takes to get to a place, in seconds.
const TRAVEL: f64 = 0.25;

/// How much a point of scrolling zooms.
const ZOOM_SPEED: f32 = 0.005;
/// How long a frame may take before the view is drawn coarser while it
/// moves, so that turning a big board stays smooth.
const FRAME_BUDGET: Duration = Duration::from_millis(16);

/// A part that gives light, or is marked while the model is used.
#[derive(Debug, Clone, PartialEq)]
pub struct Glow {
    pub part: String,
    pub colour: [u8; 3],
    /// 0 to 1.
    pub bright: f32,
    /// Whether it lights up what is around it.
    pub halo: bool,
}

/// Where the camera was, the size of the view and the place in it, and the
/// names of what is there.
type Under = (Camera, egui::Vec2, egui::Pos2, Vec<String>);

/// A view of a model in a pane. Several can look at one model.
pub struct Viewer {
    model: Arc<Model>,
    lit: Lit,
    glows: Vec<Glow>,
    /// Where each of these is to be seen in the last image, as shares of it.
    masks: Vec<Option<(egui::TextureHandle, egui::Rect)>>,
    under: Option<Under>,
    /// Where it was drawn last.
    rect: Option<egui::Rect>,
    /// Whether the mouse is for what is on the board, and not to move it.
    pub hands: bool,
    bounds: Option<(Vec3, Vec3)>,
    /// The camera state.
    pub camera: Camera,
    /// Draw mode.
    pub mode: DrawMode,
    /// Whether the camera keeps the whole model in view; until the user
    /// moves it.
    fitted: bool,
    /// The box it was sent to, until the user moves it.
    place: Option<(Vec3, Vec3)>,
    /// How much is to be seen there at the least, in millimetres, when it
    /// may zoom.
    room: Option<f32>,
    /// Whether it is yet to set out for that.
    sent: bool,
    /// The way there: from where, to where, and since when.
    way: Option<(Camera, Camera, f64)>,
    /// The last image drawn and what it shows; the model is only drawn
    /// again when one of these changes.
    drawn: Option<(View, egui::TextureHandle)>,
    /// How long the last image at full resolution took.
    cost: Duration,
}

/// Everything but the model that an image depends on.
#[derive(Clone, Copy, PartialEq)]
struct View {
    camera: Camera,
    mode: DrawMode,
    size: [usize; 2],
    background: egui::Color32,
}

impl Default for Viewer {
    fn default() -> Self {
        Self {
            model: Arc::default(),
            lit: Lit::default(),
            glows: Vec::new(),
            masks: Vec::new(),
            under: None,
            rect: None,
            hands: false,
            bounds: None,
            camera: Camera::default(),
            mode: DrawMode::default(),
            fitted: true,
            place: None,
            room: None,
            sent: false,
            way: None,
            drawn: None,
            cost: Duration::ZERO,
        }
    }
}

impl std::fmt::Debug for Viewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Viewer")
            .field("triangles", &self.model.triangles.len())
            .field("camera", &self.camera)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl Viewer {
    /// Looks at `model`. A new version of a model takes the place of the
    /// old one under the same camera.
    pub fn set_model(&mut self, model: &Arc<Model>) {
        if !Arc::ptr_eq(&self.model, model) {
            self.model = Arc::clone(model);
            self.bounds = model.bounds();
            (self.drawn, self.under) = (None, None);
        }
    }

    /// Points out `lit`, in place of what was before.
    pub fn point_out(&mut self, lit: Lit) {
        if self.lit != lit {
            self.lit = lit;
            self.drawn = None;
        }
    }

    /// Lets parts glow, in place of those before. How bright they are may
    /// change with each frame: that does not draw the model again.
    pub fn glow(&mut self, glows: Vec<Glow>) {
        if !glows.iter().map(|glow| &glow.part).eq(self.glows.iter().map(|glow| &glow.part)) {
            self.drawn = None;
        }
        self.glows = glows;
    }

    /// The part under the pointer, of those that `is` takes.
    pub fn under(&mut self, ui: &egui::Ui, rect: egui::Rect, is: impl Fn(&str) -> bool) -> Option<&str> {
        // Not through a menu or a dialog over it.
        let pointer = ui.input(|input| input.pointer.hover_pos()).filter(|_| ui.rect_contains_pointer(rect))?;
        let known = |(camera, size, at, _): &Under| (*camera, *size, *at) == (self.camera, rect.size(), pointer);
        if !self.under.as_ref().is_some_and(known) {
            let at = pointer - rect.min;
            let names = raster::pick(&self.model, &self.camera, rect.size().into(), at.into());
            self.under = Some((self.camera, rect.size(), pointer, names.map(str::to_string).collect()));
        }
        self.under.as_ref()?.3.iter().map(String::as_str).find(|name| is(name))
    }

    /// The middle of what is to be seen of a part that is among those of
    /// `glow`, on the screen.
    pub fn place_of(&self, part: &str) -> Option<egui::Pos2> {
        let number = self.glows.iter().position(|glow| glow.part == part)?;
        let (_, place) = self.masks.get(number)?.as_ref()?;
        Some(self.rect?.lerp_inside(place.center().to_vec2()))
    }

    /// The light of the parts that glow, over the image of the model.
    fn paint_glows(&self, ui: &egui::Ui, rect: egui::Rect) {
        let painter = ui.painter().with_clip_rect(rect);
        let all = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        for (glow, mask) in self.glows.iter().zip(&self.masks) {
            let Some((texture, place)) = mask.as_ref().filter(|_| glow.bright >= 0.02) else { continue };
            let place = egui::Rect::from_min_max(rect.lerp_inside(place.min.to_vec2()), rect.lerp_inside(place.max.to_vec2()));
            let [r, g, b] = glow.colour;
            let colour = egui::Color32::from_rgb(r, g, b);
            // What gives light is paler than what it lights.
            let own = if glow.halo { colour.lerp_to_gamma(egui::Color32::WHITE, 0.4) } else { colour };
            painter.image(texture.id(), place, all, own.gamma_multiply(0.9 * glow.bright));
            if glow.halo {
                let radius = place.size().max_elem().max(12.0) * 1.6;
                for ring in 1..=10 {
                    let share = ring as f32 / 10.0;
                    painter.circle_filled(place.center(), radius * share, colour.gamma_multiply(0.12 * glow.bright));
                }
            }
        }
    }

    /// Keeps the whole model in view, until the user moves the camera.
    pub fn fit(&mut self) {
        self.taken();
        self.fitted = true;
    }

    /// Goes to the box `place`, from the side it looks from: when it is
    /// `sent` there, and after that when the place has moved, unless the
    /// user has moved the camera. It zooms when there is a `room`: how much
    /// is to be seen at the least, in millimetres.
    pub fn follow(&mut self, place: (Vec3, Vec3), sent: bool, room: Option<f32>) {
        self.room = room;
        if sent || self.place.is_some_and(|before| before != place) {
            self.place = Some(place);
            self.sent = true;
        }
    }

    /// Stays where it is, whatever becomes of the place it was sent to.
    pub fn stay(&mut self) {
        (self.place, self.sent, self.way) = (None, false, None);
    }

    /// The user moved the camera, which then is theirs.
    fn taken(&mut self) {
        self.fitted = false;
        self.stay();
    }

    /// Looks from `yaw` and `pitch`, the whole model in view.
    pub fn look_from(&mut self, yaw: f32, pitch: f32) {
        self.camera.yaw = yaw;
        self.camera.pitch = pitch;
        self.fit();
    }

    /// Goes on to where the camera was sent.
    fn travel(&mut self, ui: &egui::Ui, all: (Vec3, Vec3), aspect: f32) {
        let now = ui.input(|input| input.time);
        if let Some(place) = self.place.filter(|_| std::mem::take(&mut self.sent)) {
            self.fitted = false;
            self.way = Some((self.camera, self.camera.looking_at(place, all, aspect, self.room), now));
        }
        let Some((from, to, since)) = self.way else { return };
        let share = ((now - since) / TRAVEL).clamp(0.0, 1.0) as f32;
        // The user may turn it meanwhile.
        self.camera.target = from.target.lerp(to.target, eased(share));
        self.camera.distance = from.distance * (to.distance / from.distance).powf(eased(share));
        if share < 1.0 {
            ui.ctx().request_repaint();
        } else {
            self.way = None;
        }
    }

    /// Draws the model in `rect`. A drag orbits; a drag with shift, or the
    /// right or middle button, pans; the wheel zooms; a double click beside the
    /// parts fits. `is_part` tells the names of parts from those of the
    /// board's own pieces. Returns the part clicked, if one was, and whether
    /// that was a double click.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        is_part: &dyn Fn(&str) -> bool,
    ) -> Option<(Option<String>, bool)> {
        self.rect = Some(rect);
        let background = ui.visuals().extreme_bg_color;
        ui.painter().rect_filled(rect, 0.0, background);
        let (min, max) = self.bounds?;
        if rect.width() < 1.0 || rect.height() < 1.0 {
            return None;
        }

        let response = ui.interact(rect, ui.id().with("view3d"), egui::Sense::click_and_drag());
        let shift = ui.input(|input| input.modifiers.shift);
        let before = self.camera;
        let primary = response.dragged_by(egui::PointerButton::Primary);
        if response.dragged() && !(primary && self.hands) {
            if primary && !shift {
                // Turning keeps a fitted model fitted.
                self.camera.orbit(response.drag_delta());
            } else {
                self.camera.pan(response.drag_delta(), rect.height());
                if response.drag_delta() != egui::Vec2::ZERO {
                    self.taken();
                }
            }
        }
        if response.hovered() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            if scroll != 0.0 || pinch != 1.0 {
                self.camera.zoom((scroll * ZOOM_SPEED).exp() * pinch);
                self.taken();
            }
        }
        let clicked = response.clicked().then(|| {
            let at = response.interact_pointer_pos()? - rect.min;
            let size = [rect.width(), rect.height()];
            let mut names = raster::pick(&self.model, &before, size, [at.x, at.y]);
            names.find(|name| is_part(name)).map(str::to_string)
        });
        let clicked = clicked.map(|part| (part, response.double_clicked()));
        if let Some((None, true)) = clicked {
            self.fit();
        }
        if self.fitted {
            self.camera.frame(min, max, rect.aspect_ratio());
        }
        self.travel(ui, (min, max), rect.aspect_ratio());

        let moving = self.camera != before && self.drawn.is_some();
        let coarse = moving && self.cost > FRAME_BUDGET;
        let detail = ui.ctx().pixels_per_point() * if coarse { 0.5 } else { 1.0 };
        let view = View {
            camera: self.camera,
            mode: self.mode,
            size: [
                (rect.width() * detail).round().max(1.0) as usize,
                (rect.height() * detail).round().max(1.0) as usize,
            ],
            background,
        };
        if self.drawn.as_ref().is_none_or(|(drawn, _)| *drawn != view) {
            let start = Instant::now();
            let marked: Vec<String> = self.glows.iter().map(|glow| glow.part.clone()).collect();
            let (image, seen) =
                raster::render(&self.model, &self.lit, &marked, &view.camera, view.mode, view.size, background);
            let [width, height] = view.size.map(|size| size as f32);
            let mask = |seen: raster::Seen| {
                let [x, y] = seen.at.map(|at| at as f32);
                let size = seen.mask.size.map(|size| size as f32);
                let place = egui::Rect::from_min_max(
                    egui::pos2(x / width, y / height),
                    egui::pos2((x + size[0]) / width, (y + size[1]) / height),
                );
                (ui.ctx().load_texture("glow", seen.mask, egui::TextureOptions::LINEAR), place)
            };
            self.masks = seen.into_iter().map(|seen| seen.map(mask)).collect();
            if coarse {
                // The next frame, if still, is drawn in full.
                ui.ctx().request_repaint();
            } else {
                self.cost = start.elapsed();
            }
            let options = egui::TextureOptions::LINEAR;
            let texture = match self.drawn.take() {
                Some((_, mut texture)) => {
                    texture.set(image, options);
                    texture
                }
                None => ui.ctx().load_texture("view3d", image, options),
            };
            self.drawn = Some((view, texture));
        }
        if let Some((_, texture)) = &self.drawn {
            let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            ui.painter().image(texture.id(), rect, uv, egui::Color32::WHITE);
            self.paint_glows(ui, rect);
        }
        clicked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};

    /// A triangle one metre large, `x` metres along.
    fn model(x: f32) -> Arc<Model> {
        Arc::new(Model::from_glb(&crate::model::tests::glb([x, 0.0, 0.0], &[0, 1, 2])).unwrap())
    }

    fn viewer() -> Viewer {
        let mut viewer = Viewer::default();
        viewer.set_model(&model(0.0));
        viewer
    }

    /// Runs one 400 x 300 frame with `events` and says whether an image
    /// was painted.
    fn frame(ctx: &egui::Context, viewer: &mut Viewer, events: Vec<Event>) -> bool {
        frame_with(ctx, viewer, events, Modifiers::NONE)
    }

    fn frame_with(
        ctx: &egui::Context,
        viewer: &mut Viewer,
        events: Vec<Event>,
        modifiers: Modifiers,
    ) -> bool {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
            events,
            modifiers,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let rect = ui.available_rect_before_wrap();
                viewer.show(ui, rect, &|_| false);
            });
        });
        ctx.tessellate(output.shapes, 1.0).iter().any(|primitive| {
            matches!(&primitive.primitive, egui::epaint::Primitive::Mesh(mesh)
                if mesh.texture_id != egui::TextureId::default())
        })
    }

    fn drag(ctx: &egui::Context, viewer: &mut Viewer, button: PointerButton, modifiers: Modifiers) {
        let press = |pressed, pos| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        };
        let (from, to) = (pos2(200.0, 150.0), pos2(240.0, 150.0));
        for event in [
            Event::PointerMoved(from),
            press(true, from),
            Event::PointerMoved(to),
            press(false, to),
        ] {
            frame_with(ctx, viewer, vec![event], modifiers);
        }
    }

    #[test]
    fn a_new_model_is_painted_and_framed() {
        let ctx = egui::Context::default();
        let mut viewer = viewer();
        assert!(frame(&ctx, &mut viewer, vec![]));
        assert_eq!(viewer.camera.target, glam::Vec3::new(500.0, 500.0, 0.0));
    }

    #[test]
    fn an_empty_viewer_paints_no_image() {
        let ctx = egui::Context::default();
        assert!(!frame(&ctx, &mut Viewer::default(), vec![]));
    }

    #[test]
    fn a_drag_orbits() {
        let ctx = egui::Context::default();
        let mut viewer = viewer();
        frame(&ctx, &mut viewer, vec![]);
        let before = viewer.camera;
        drag(&ctx, &mut viewer, PointerButton::Primary, Modifiers::NONE);
        assert_ne!(viewer.camera.yaw, before.yaw);
        assert_eq!(viewer.camera.target, before.target);
    }

    #[test]
    fn a_right_drag_pans() {
        let ctx = egui::Context::default();
        let mut viewer = viewer();
        frame(&ctx, &mut viewer, vec![]);
        let before = viewer.camera;
        drag(&ctx, &mut viewer, PointerButton::Secondary, Modifiers::NONE);
        assert_eq!(viewer.camera.yaw, before.yaw);
        assert_ne!(viewer.camera.target, before.target);
    }

    #[test]
    fn a_shift_drag_pans() {
        let ctx = egui::Context::default();
        let mut viewer = viewer();
        frame(&ctx, &mut viewer, vec![]);
        let before = viewer.camera;
        drag(&ctx, &mut viewer, PointerButton::Primary, Modifiers::SHIFT);
        assert_eq!(viewer.camera.yaw, before.yaw);
        assert_ne!(viewer.camera.target, before.target);
    }

    #[test]
    fn a_button_under_the_mouse_keeps_the_view_still() {
        let ctx = egui::Context::default();
        let mut viewer = viewer();
        frame(&ctx, &mut viewer, vec![]);
        let before = viewer.camera;
        viewer.hands = true;
        drag(&ctx, &mut viewer, PointerButton::Primary, Modifiers::NONE);
        drag(&ctx, &mut viewer, PointerButton::Primary, Modifiers::SHIFT);
        assert_eq!(viewer.camera, before);
    }

    #[test]
    fn a_change_of_light_does_not_draw_the_model_again() {
        let ctx = egui::Context::default();
        let named = |part: &str, bright| Glow { part: part.into(), colour: [255, 0, 0], bright, halo: true };
        let mut viewer = Viewer::default();
        let mut lamp = Model::clone(&model(0.0));
        lamp.parts = vec![("D1".into(), 0..1)];
        viewer.set_model(&Arc::new(lamp));
        viewer.glow(vec![named("D1", 0.0), named("D2", 0.0)]);
        frame(&ctx, &mut viewer, vec![]);
        assert!(viewer.masks[0].is_some() && viewer.masks[1].is_none());
        viewer.glow(vec![named("D1", 1.0), named("D2", 1.0)]);
        assert!(viewer.drawn.is_some());
        viewer.glow(vec![named("D2", 1.0)]);
        assert!(viewer.drawn.is_none());
    }

    #[test]
    fn a_new_version_of_the_model_keeps_the_users_camera() {
        let ctx = egui::Context::default();
        let mut viewer = viewer();
        frame(&ctx, &mut viewer, vec![]);
        drag(&ctx, &mut viewer, PointerButton::Secondary, Modifiers::NONE);
        let camera = viewer.camera;
        viewer.set_model(&model(3.0));
        frame(&ctx, &mut viewer, vec![]);
        assert_eq!(viewer.camera, camera);
    }

    #[test]
    fn the_camera_goes_to_a_place_until_the_user_moves_it() {
        let ctx = egui::Context::default();
        let mut viewer = viewer();
        frame(&ctx, &mut viewer, vec![]);
        let far = viewer.camera.distance;
        let place = |x: f32| (Vec3::new(x, 10.0, 0.0), Vec3::new(x + 20.0, 20.0, 0.0));
        let still = |viewer: &mut Viewer| (0..40).for_each(|_| _ = frame(&ctx, viewer, vec![]));
        viewer.follow(place(100.0), false, Some(1.0));
        still(&mut viewer);
        assert_eq!(viewer.camera.distance, far);
        viewer.follow(place(100.0), true, Some(1.0));
        still(&mut viewer);
        assert_eq!(viewer.camera.target, Vec3::new(110.0, 15.0, 0.0));
        assert!(viewer.camera.distance < far / 5.0);
        viewer.follow(place(300.0), false, Some(1.0));
        still(&mut viewer);
        assert_eq!(viewer.camera.target, Vec3::new(310.0, 15.0, 0.0));
        drag(&ctx, &mut viewer, PointerButton::Secondary, Modifiers::NONE);
        let camera = viewer.camera;
        viewer.follow(place(500.0), false, Some(1.0));
        still(&mut viewer);
        assert_eq!(viewer.camera, camera);
    }

    #[test]
    fn an_untouched_view_follows_the_model() {
        let ctx = egui::Context::default();
        let mut viewer = viewer();
        frame(&ctx, &mut viewer, vec![]);
        viewer.set_model(&model(3.0));
        frame(&ctx, &mut viewer, vec![]);
        assert_eq!(viewer.camera.target.x, 3500.0);
    }

    #[test]
    fn the_wheel_zooms_in() {
        let ctx = egui::Context::default();
        let mut viewer = viewer();
        frame(
            &ctx,
            &mut viewer,
            vec![Event::PointerMoved(pos2(200.0, 150.0))],
        );
        let before = viewer.camera.distance;
        frame(
            &ctx,
            &mut viewer,
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, 50.0),
                modifiers: Modifiers::NONE,
            }],
        );
        frame(&ctx, &mut viewer, vec![]);
        assert!(viewer.camera.distance < before);
    }
}
