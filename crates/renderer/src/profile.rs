//! GPU timestamps between the passes of a frame, to see where GPU time goes (the wait for a
//! frame also counts time queued behind other applications' GPU work; these don't).

use crate::gpu::Gpu;

const CAPACITY: u32 = 32;

/// Timestamps written into one frame's command encoder.
pub struct GpuProfile {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    labels: Vec<&'static str>,
    period_ns: f32,
}

impl GpuProfile {
    /// `None` when the adapter can't write timestamps between passes.
    pub fn new(gpu: &Gpu) -> Option<Self> {
        let need =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        if !gpu.device.features().contains(need) {
            return None;
        }
        let set = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("frame timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: CAPACITY,
        });
        let buf = |usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame timestamps"),
                size: u64::from(CAPACITY) * 8,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(GpuProfile {
            set,
            resolve: buf(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            read: buf(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            labels: Vec::new(),
            period_ns: gpu.queue.get_timestamp_period(),
        })
    }

    /// Starts a frame: the first timestamp.
    pub(crate) fn begin(&mut self, enc: &mut wgpu::CommandEncoder) {
        self.labels.clear();
        self.mark(enc, "start");
    }

    /// A timestamp after the work recorded so far, naming that work.
    pub(crate) fn mark(&mut self, enc: &mut wgpu::CommandEncoder, label: &'static str) {
        let i = self.labels.len() as u32;
        if i < CAPACITY {
            enc.write_timestamp(&self.set, i);
            self.labels.push(label);
        }
    }

    /// Resolves the frame's timestamps for [`GpuProfile::read`].
    pub(crate) fn finish(&self, enc: &mut wgpu::CommandEncoder) {
        let n = self.labels.len() as u32;
        enc.resolve_query_set(&self.set, 0..n, &self.resolve, 0);
        enc.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, u64::from(n) * 8);
    }

    /// Waits for the frame and returns each marked span in milliseconds.
    pub fn read(&self, gpu: &Gpu) -> Vec<(&'static str, f64)> {
        self.read.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let ticks: Vec<u64> = {
            let data = self.read.get_mapped_range(..).unwrap();
            data.as_chunks::<8>()
                .0
                .iter()
                .take(self.labels.len())
                .map(|b| u64::from_le_bytes(*b))
                .collect()
        };
        self.read.unmap();
        ticks
            .windows(2)
            .zip(&self.labels[1..])
            .map(|(w, l)| {
                let dt = w[1].saturating_sub(w[0]) as f64 * f64::from(self.period_ns);
                (*l, dt / 1e6)
            })
            .collect()
    }
}
