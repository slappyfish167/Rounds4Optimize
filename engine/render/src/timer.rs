//! GPU frame timing with timestamp queries (when the adapter supports them).
//!
//! Non-blocking: results are read back a couple of frames late through a
//! small ring of readback buffers, so timing never stalls the pipeline.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const RING: usize = 3;
const FREE: u8 = 0;
const PENDING: u8 = 1;
const READY: u8 = 2;

pub struct GpuTimer {
    pub set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: Vec<wgpu::Buffer>,
    state: Vec<Arc<AtomicU8>>,
    /// Slot written this frame (if one was free).
    current: Option<usize>,
    frame: usize,
    period_ns: f32,
    pub last_ms: Option<f32>,
}

impl GpuTimer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let set =
            device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("frame timer"), ty: wgpu::QueryType::Timestamp, count: 2 });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("timer resolve"),
            size: 16,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = (0..RING)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("timer readback"),
                    size: 16,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let state = (0..RING).map(|_| Arc::new(AtomicU8::new(FREE))).collect();
        Self { set, resolve, readback, state, current: None, frame: 0, period_ns: queue.get_timestamp_period(), last_ms: None }
    }

    /// Record resolve + copy into a free readback slot. Call after all passes.
    pub fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.frame = (self.frame + 1) % RING;
        self.current = None;
        if self.state[self.frame].load(Ordering::Acquire) != FREE {
            return;
        }
        encoder.resolve_query_set(&self.set, 0..2, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback[self.frame], 0, 16);
        self.current = Some(self.frame);
    }

    /// Call right after `queue.submit`.
    pub fn after_submit(&mut self) {
        if let Some(i) = self.current.take() {
            let st = self.state[i].clone();
            st.store(PENDING, Ordering::Release);
            self.readback[i].slice(..).map_async(wgpu::MapMode::Read, move |r| {
                st.store(if r.is_ok() { READY } else { FREE }, Ordering::Release);
            });
        }
    }

    /// Collect any finished results (non-blocking).
    pub fn poll(&mut self, device: &wgpu::Device) -> Option<f32> {
        let _ = device.poll(wgpu::PollType::Poll);
        for i in 0..RING {
            if self.state[i].load(Ordering::Acquire) == READY {
                {
                    if let Ok(view) = self.readback[i].slice(..).get_mapped_range() {
                        let t: &[u64] = bytemuck::cast_slice(&view);
                        if t[1] > t[0] {
                            let ms = (t[1] - t[0]) as f32 * self.period_ns * 1e-6;
                            self.last_ms = Some(ms);
                        }
                    }
                }
                self.readback[i].unmap();
                self.state[i].store(FREE, Ordering::Release);
            }
        }
        self.last_ms
    }
}
