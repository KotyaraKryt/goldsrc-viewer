//! Cameras (GoldSrc is Z-up).

use glam::{Mat4, Vec3};

pub struct OrbitCam {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    pub fov: f32,
}

impl Default for OrbitCam {
    fn default() -> Self {
        Self { target: Vec3::ZERO, yaw: 0.0, pitch: 0.15, dist: 100.0, fov: 50.0 }
    }
}

impl OrbitCam {
    pub fn eye(&self) -> Vec3 {
        self.target + self.dist * Vec3::new(self.pitch.cos() * self.yaw.cos(), self.pitch.cos() * self.yaw.sin(), self.pitch.sin())
    }
    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye(), self.target, Vec3::Z)
    }
    pub fn proj(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_rh_gl(self.fov.to_radians(), aspect, (self.dist * 0.01).max(0.1), self.dist * 50.0 + 2000.0)
    }
    pub fn rotate(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.01;
        self.pitch = (self.pitch + dy * 0.01).clamp(-1.55, 1.55);
    }
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let fwd = (self.target - self.eye()).normalize();
        let right = fwd.cross(Vec3::Z).normalize_or_zero();
        let up = right.cross(fwd);
        let k = self.dist * 0.0015;
        self.target += (-right * dx + up * dy) * k;
    }
    pub fn zoom(&mut self, amount: f32) {
        self.dist = (self.dist * (1.0 - amount * 0.0015)).clamp(1.0, 50000.0);
    }
}

pub struct FlyCam {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov: f32,
    pub speed: f32,
}

impl Default for FlyCam {
    fn default() -> Self {
        Self { pos: Vec3::ZERO, yaw: 0.0, pitch: 0.0, fov: 90.0, speed: 400.0 }
    }
}

impl FlyCam {
    pub fn forward(&self) -> Vec3 {
        Vec3::new(self.pitch.cos() * self.yaw.cos(), self.pitch.cos() * self.yaw.sin(), self.pitch.sin())
    }
    pub fn right(&self) -> Vec3 {
        self.forward().cross(Vec3::Z).normalize_or_zero()
    }
    pub fn view(&self) -> Mat4 {
        Mat4::look_to_rh(self.pos, self.forward(), Vec3::Z)
    }
    /// `fov` is horizontal, like in the game (default 90).
    pub fn proj(&self, aspect: f32) -> Mat4 {
        let hfov = self.fov.to_radians();
        let vfov = 2.0 * ((hfov * 0.5).tan() / aspect).atan();
        Mat4::perspective_rh_gl(vfov, aspect, 2.0, 32768.0)
    }
}

/// Projects a world point to screen coordinates inside `rect`.
pub fn project(mvp: &Mat4, p: Vec3, rect: eframe::egui::Rect) -> Option<eframe::egui::Pos2> {
    let c = *mvp * p.extend(1.0);
    if c.w <= 0.001 {
        return None;
    }
    let n = c.truncate() / c.w;
    if n.z > 1.0 {
        return None;
    }
    Some(eframe::egui::pos2(rect.left() + (n.x * 0.5 + 0.5) * rect.width(), rect.top() + (0.5 - n.y * 0.5) * rect.height()))
}
