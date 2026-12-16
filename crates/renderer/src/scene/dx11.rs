//! The Direct3D 11 backend (not implemented yet).

use std::sync::Arc;

use super::{CameraTarget, Core, DraftFrame, Draw, Frame, MeshData, PassLayout};
use crate::assets::TextureData;

/// A Direct3D 11 device.
pub struct D3d11 {
    /// Adapter name.
    pub adapter: String,
}

impl D3d11 {
    /// Opens the default adapter.
    pub fn new() -> Result<Self, String> {
        Err("not implemented".into())
    }
}

pub(crate) struct Dx11 {}

#[allow(unused_variables)]
impl Dx11 {
    pub fn new(device: Arc<D3d11>, camera: CameraTarget) -> Result<Self, String> {
        Err("not implemented".into())
    }
    pub fn upload_texture(&mut self, guid: &str, t: &TextureData) -> Result<(), String> {
        unimplemented!()
    }
    pub fn channel_defaults(&mut self, most: usize) -> Result<(), String> {
        unimplemented!()
    }
    pub fn add_mesh(&mut self, m: &MeshData) -> Result<(), String> {
        unimplemented!()
    }
    pub fn write_vertices(&mut self, renderer: usize, bytes: &[u8]) {}
    pub fn build_pass(&mut self, l: &PassLayout) -> Result<usize, String> {
        unimplemented!()
    }
    pub fn add_draw(&mut self, core: &Core, list: usize, d: &Draw) {}
    pub fn draw(&mut self, core: &Core, frame: Frame) {}
    pub fn draw_draft(&mut self, core: &Core, f: &DraftFrame) {}
    pub fn read_output(&mut self, draft: bool) -> Vec<u8> {
        unimplemented!()
    }
    pub fn wait(&self) {}
    pub fn set_profiling(&mut self, on: bool) -> bool {
        false
    }
    pub fn profile(&mut self) -> Vec<(&'static str, f64)> {
        Vec::new()
    }
}
