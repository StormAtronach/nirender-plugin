//! The queue of the device, with the small uploads of a submit collected.
//!
//! `wgpu::Queue::write_buffer` makes a buffer for each call and frees it after the submit. That
//! is cheap on Vulkan, but on Direct3D 12 it was the largest part of the extra time of a frame
//! (0.5 ms of 3.6 ms, 2026-12-23). [`Queue`] has the same two calls, `write_buffer` and `submit`,
//! and puts the data into the buffers of a [`wgpu::util::StagingBelt`], which are used again.

use std::collections::HashSet;
use std::ops::Deref;
use std::sync::{Arc, Mutex, PoisonError};
use wgpu::util::StagingBelt;

/// The size of one buffer of the belt.
const CHUNK: u64 = 1 << 20;

/// A write larger than this goes to wgpu's own `write_buffer`: there the cost of a buffer is
/// small beside the copy, and the belt stays small.
const LARGEST_COLLECTED: usize = 256 << 10;

/// The buffers of the belt that no write used for this many submits are freed. A loading screen
/// needs many more than a frame.
const SUBMITS_BETWEEN_CLEANUPS: u32 = 256;

/// The copies that wait for the next submit.
struct Uploads {
    device: wgpu::Device,
    belt: StagingBelt,
    /// The commands of the copies; none when nothing waits.
    encoder: Option<wgpu::CommandEncoder>,
    /// The buffers that the copies write. wgpu puts its own writes before all commands of a
    /// submit, so a large write to one of these buffers must be collected too: it would
    /// otherwise land before the writes that came first.
    targets: HashSet<wgpu::Buffer>,
    submits: u32,
}

/// `wgpu::Queue` with collected writes. Its other calls are those of `wgpu::Queue`.
#[derive(Clone)]
pub struct Queue {
    raw: wgpu::Queue,
    uploads: Arc<Mutex<Uploads>>,
}

impl Deref for Queue {
    type Target = wgpu::Queue;

    fn deref(&self) -> &wgpu::Queue {
        &self.raw
    }
}

impl Queue {
    /// The device and its queue as `request_device` gives them, with the queue wrapped.
    pub fn pair((device, raw): (wgpu::Device, wgpu::Queue)) -> (wgpu::Device, Queue) {
        let queue = Queue::new(&device, raw);
        (device, queue)
    }

    pub fn new(device: &wgpu::Device, raw: wgpu::Queue) -> Queue {
        let uploads = Uploads {
            device: device.clone(),
            belt: StagingBelt::new(device.clone(), CHUNK),
            encoder: None,
            targets: HashSet::new(),
            submits: 0,
        };
        Queue {
            raw,
            uploads: Arc::new(Mutex::new(uploads)),
        }
    }

    /// As `wgpu::Queue::write_buffer`: the data lands before all commands of the next
    /// [`Queue::submit`], in the order of the calls.
    pub fn write_buffer(&self, buffer: &wgpu::Buffer, offset: u64, data: &[u8]) {
        let Some(size) = wgpu::BufferSize::new(data.len() as u64) else {
            return;
        };
        let mut uploads = self.uploads.lock().unwrap_or_else(PoisonError::into_inner);
        let uploads = &mut *uploads;
        // wgpu refuses a wrong write alone. Among the copies, it would take the others with it.
        let is_valid = (offset | size.get()).is_multiple_of(4)
            && offset.checked_add(size.get()).is_some_and(|end| end <= buffer.size())
            && buffer.usage().contains(wgpu::BufferUsages::COPY_DST);
        let is_large = data.len() > LARGEST_COLLECTED && !uploads.targets.contains(buffer);
        if !is_valid || is_large {
            self.raw.write_buffer(buffer, offset, data);
            return;
        }
        let place = uploads.belt.allocate(size, const { wgpu::BufferSize::new(4).unwrap() });
        // A lost device gives no mapped buffer. The submit reports the loss.
        let Ok(mut mapped) = place.get_mapped_range_mut() else {
            return;
        };
        mapped.copy_from_slice(data);
        drop(mapped);
        let encoder = uploads.encoder.get_or_insert_with(|| {
            uploads
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("uploads") })
        });
        encoder.copy_buffer_to_buffer(place.buffer(), place.offset(), buffer, offset, size.get());
        if !uploads.targets.contains(buffer) {
            uploads.targets.insert(buffer.clone());
        }
    }

    /// As `wgpu::Queue::submit`, with the collected writes first.
    pub fn submit<I: IntoIterator<Item = wgpu::CommandBuffer>>(&self, buffers: I) -> Option<wgpu::SubmissionIndex> {
        // Held over the submit: a write of another thread waits for the next one.
        let mut uploads = self.uploads.lock().unwrap_or_else(PoisonError::into_inner);
        uploads.targets.clear();
        uploads.submits += 1;
        if uploads.submits.is_multiple_of(SUBMITS_BETWEEN_CLEANUPS) {
            uploads.belt.discard_free_chunks();
        }
        let copies = uploads.encoder.take().map(|encoder| {
            uploads.belt.finish_and_recall_on_submit(&encoder);
            encoder.finish()
        });
        self.raw.submit(copies.into_iter().chain(buffers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::Create;

    /// Small and large writes to one buffer land in the order of the calls, also when a submit
    /// comes between them.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_writes_land_in_the_order_of_the_calls() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("an adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map(Queue::pair)
            .expect("a device");
        let size = LARGEST_COLLECTED + 1024;
        let buffer = |usage| {
            device.counted_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let target = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC);
        let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);

        queue.write_buffer(&target, 0, &vec![1; size]);
        queue.write_buffer(&target, 0, &[2; 8]);
        queue.submit([]);
        // The large write comes after a small one of the same submit, so it must cover it.
        queue.write_buffer(&target, 0, &[3; 16]);
        queue.write_buffer(&target, 8, &vec![4; size - 8]);
        queue.write_buffer(&target, 12, &[5; 4]);
        queue.write_buffer(&target, 0, &[]);
        // A write past the end fails alone.
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        queue.write_buffer(&target, size as u64 - 4, &[6; 8]);
        assert!(pollster::block_on(scope.pop()).is_some());
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&target, 0, &read, 0, size as u64);
        queue.submit([encoder.finish()]);

        read.slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.expect("the read"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the poll");
        let bytes = read.slice(..).get_mapped_range().expect("the range").to_vec();
        assert_eq!(bytes[..20], [3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 4, 4, 4, 4]);
        assert!(bytes[20..].iter().all(|&byte| byte == 4));
    }
}
