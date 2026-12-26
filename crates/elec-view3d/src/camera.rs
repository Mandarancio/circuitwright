//! Orbit camera: yaw/pitch around a target point, pan, and zoom.
//!
//! The camera is a pure state machine: it owns the numbers, and the caller
//! drives it with pointer events. The world is y up, as glTF has it.

use glam::{Mat4, Vec3};

/// Radians per point of drag.
const ROTATE_SPEED: f32 = 0.01;
/// How close to straight up or down the camera goes: at the pole the view
/// has no up direction.
const MAX_PITCH: f32 = 1.55;
/// How near and far the camera goes, in millimetres.
const DISTANCE: std::ops::RangeInclusive<f32> = 1.0..=10_000.0;
/// The room left around a framed model.
const MARGIN: f32 = 1.1;

/// A camera orbiting a target point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// The point the camera orbits around, in model space.
    pub target: Vec3,
    /// Distance from target to camera, in millimetres.
    pub distance: f32,
    /// Yaw in radians, around the y axis.
    pub yaw: f32,
    /// Pitch in radians; positive looks down on the board.
    pub pitch: f32,
    /// Vertical field of view in radians.
    pub fov: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            distance: 120.0,
            yaw: 0.4,
            pitch: 0.9,
            fov: std::f32::consts::FRAC_PI_4,
        }
    }
}

impl Camera {
    /// Turns the camera by a drag of `delta` points, the model following
    /// the pointer.
    pub fn orbit(&mut self, delta: egui::Vec2) {
        self.yaw -= delta.x * ROTATE_SPEED;
        self.pitch = (self.pitch + delta.y * ROTATE_SPEED).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Moves the target across the screen plane by a drag of `delta`
    /// points in a pane `height` points tall, the model following the
    /// pointer.
    pub fn pan(&mut self, delta: egui::Vec2, height: f32) {
        let mm_per_point = 2.0 * self.distance * (self.fov / 2.0).tan() / height.max(1.0);
        let shift = Vec3::new(-delta.x, delta.y, 0.0) * mm_per_point;
        self.target += self.view().inverse().transform_vector3(shift);
    }

    /// Moves the camera closer by `factor` (above 1) or farther (below 1).
    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance / factor).clamp(*DISTANCE.start(), *DISTANCE.end());
    }

    /// Frames a bounding box in a pane of `aspect` (width over height),
    /// from whatever angle the camera has.
    pub fn frame(&mut self, min: Vec3, max: Vec3, aspect: f32) {
        self.target = (min + max) / 2.0;
        // The sphere around the box fits whichever way it is turned.
        let radius = (max - min).length() / 2.0;
        let half_height = (self.fov / 2.0).tan();
        let half_angle = (half_height * aspect.min(1.0)).atan();
        self.distance =
            (radius / half_angle.sin() * MARGIN).clamp(*DISTANCE.start(), *DISTANCE.end());
    }

    /// The camera position in world space.
    pub fn position(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        self.target + self.distance * Vec3::new(cos_pitch * sin_yaw, sin_pitch, cos_pitch * cos_yaw)
    }

    /// World to eye space; the camera looks along -z.
    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.position(), self.target, Vec3::Y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_looks_at_its_target_from_above() {
        let camera = Camera::default();
        assert!(camera.position().y > 0.0);
        let eye = camera.view().transform_point3(camera.target);
        assert!(
            (eye - Vec3::new(0.0, 0.0, -camera.distance)).length() < 1e-3,
            "{eye}"
        );
    }

    #[test]
    fn up_in_the_world_is_up_on_screen() {
        let camera = Camera::default();
        assert!(camera.view().transform_vector3(Vec3::Y).y > 0.0);
    }

    #[test]
    fn dragging_right_moves_the_near_side_right() {
        let mut camera = Camera {
            yaw: 0.0,
            pitch: 0.0,
            ..Camera::default()
        };
        camera.orbit(egui::vec2(10.0, 0.0));
        assert!(camera.view().transform_point3(Vec3::Z).x > 0.0);
    }

    #[test]
    fn orbit_stops_short_of_the_poles() {
        let mut camera = Camera::default();
        camera.orbit(egui::vec2(0.0, 10_000.0));
        assert_eq!(camera.pitch, MAX_PITCH);
        camera.orbit(egui::vec2(0.0, -10_000.0));
        assert_eq!(camera.pitch, -MAX_PITCH);
    }

    #[test]
    fn panning_moves_the_model_with_the_pointer() {
        let mut camera = Camera::default();
        let old_target = camera.target;
        camera.pan(egui::vec2(10.0, 20.0), 400.0);
        let eye = camera.view().transform_point3(old_target);
        // Screen y points down, eye y points up.
        let points_per_mm = 400.0 / (2.0 * camera.distance * (camera.fov / 2.0).tan());
        assert!((eye.x * points_per_mm - 10.0).abs() < 1e-2, "{eye}");
        assert!((eye.y * points_per_mm + 20.0).abs() < 1e-2, "{eye}");
    }

    #[test]
    fn zoom_moves_closer_and_stops_at_the_limit() {
        let mut camera = Camera::default();
        camera.zoom(2.0);
        assert_eq!(camera.distance, 60.0);
        camera.zoom(1e9);
        assert_eq!(camera.distance, *DISTANCE.start());
    }

    #[test]
    fn a_framed_box_fits_a_narrow_pane() {
        let (min, max) = (Vec3::new(-50.0, 0.0, -40.0), Vec3::new(50.0, 2.0, 40.0));
        let mut camera = Camera::default();
        let aspect = 0.5;
        camera.frame(min, max, aspect);
        let half = (camera.fov / 2.0).tan();
        for i in 0..8 {
            let pick = |bit: usize, a: f32, b: f32| if i & bit == 0 { a } else { b };
            let corner = Vec3::new(
                pick(1, min.x, max.x),
                pick(2, min.y, max.y),
                pick(4, min.z, max.z),
            );
            let eye = camera.view().transform_point3(corner);
            assert!(eye.y.abs() / -eye.z <= half, "{corner} off vertically");
            assert!(
                eye.x.abs() / -eye.z <= half * aspect,
                "{corner} off horizontally"
            );
        }
    }
}
