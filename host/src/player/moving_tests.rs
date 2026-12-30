//! The test of the picture of the things that move ([`crate::FrameParameters::moving`]).

use super::frame::tests::player_in_a_frame;
use crate::objects::{Create, CreateView};
use crate::picture::target_texture;
use crate::*;

/// An extension that asks for the things that move and takes the view of each `post`.
struct AsksForMoves(Rc<std::cell::RefCell<Vec<(Option<wgpu::Texture>, bool)>>>);

impl Extension for AsksForMoves {
    fn frame(&mut self, _scene: &SceneView) -> FrameParameters {
        FrameParameters {
            post: true,
            moving: true,
            ..Default::default()
        }
    }

    fn before_world(&mut self, _: &SceneView, _: &mut wgpu::RenderPass<'static>, _: &mut dyn Replay) -> bool {
        false
    }

    fn reads(&self, _call: ReadingCall) -> Reads {
        Reads {
            picture: true,
            depth: true,
        }
    }

    fn post(&mut self, scene: &SceneView, _encoder: &mut wgpu::CommandEncoder, _target: &wgpu::TextureView) {
        let moving = scene.moving.map(|view| view.texture().clone());
        self.0.borrow_mut().push((moving, scene.depth.is_some()));
    }
}

fn feed(player: &mut Player, tag: u32, words: &[u32]) {
    player.feed(tag, bytemuck::cast_slice(words));
}

/// A triangle of the table around x = `x`, 4 in front of the camera.
fn instance(player: &mut Player, id: u32, x: f32) {
    let mut words = [0u32; 44];
    words[..5].copy_from_slice(&[id, 0, retained::INSTANCE_BLOCK, 0x70, 0x60]);
    for row in 0..3 {
        words[5 + row * 5] = 1.0f32.to_bits();
    }
    for (i, value) in [x, 0.0, 4.0].into_iter().enumerate() {
        words[23 + i] = value.to_bits();
        words[40 + i] = value.to_bits();
    }
    words[43] = 2.0f32.to_bits();
    feed(player, tag::INSTANCE, &words);
}

/// Through the whole player, with records as the plugin sends them: of two triangles of the table, the
/// one that moves is in the picture of the things that move, with its distance, in the frame of its
/// move and in the next one. The other is in none. Needs a GPU:
/// `cargo test -- --ignored the_picture_of_the_things_that_move` in `host`.
#[test]
#[ignore = "needs a GPU"]
fn the_picture_of_the_things_that_move_has_those_alone() {
    let mut player = player_in_a_frame();
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    player.extension = Some(Box::new(AsksForMoves(seen.clone())));

    // Three vertices of a position and one set of coordinates, a list of two triangles: both sides.
    let mut geometry: Vec<u32> = vec![0x70, 1, 0, 0x102, 20, 3, 6, 0];
    for (x, y) in [(-1.0f32, -1.0f32), (-1.0, 1.0), (1.0, 1.0)] {
        geometry.extend([x, y, 0.0, 0.0, 0.0].map(f32::to_bits));
    }
    geometry.extend([0x0001_0000, 0x0000_0002, 0x0001_0002]);
    feed(&mut player, tag::GEOMETRY, &geometry);
    let mut material = [0u32; 1 + material::WORDS];
    material[0] = 0x60;
    material[2] = material::DEPTH_TEST | material::DEPTH_WRITE;
    // Less or equal.
    material[1 + 70] = 3;
    feed(&mut player, tag::MATERIAL, &material);
    instance(&mut player, 1, -2.0);
    instance(&mut player, 2, 2.0);

    let device = player.renderer.device.clone();
    let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let mut found = Vec::new();
    for x in [2.0, 2.0, 2.1, 2.1, 2.1] {
        // A back buffer of the format of the scene.
        player.end_frame(|_| ());
        let color = target_texture(
            &device,
            64,
            64,
            wgpu::TextureFormat::Rgba16Float,
            attachment | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        );
        let usage = attachment | wgpu::TextureUsages::COPY_SRC;
        let depth = target_texture(&device, 64, 64, player.renderer.depth_format, usage);
        player.begin_frame(&color, Rc::new(depth.counted_view(&Default::default())), false);
        instance(&mut player, 2, x);
        feed(&mut player, tag::INSTANCE_SHOWN, &[2, 1, 2]);
        let mut facts = player.world_facts(false);
        facts.target_size = (64, 64);
        facts.view = [0.0; 16];
        facts.projection = [0.0; 16];
        for i in [0, 5, 10, 15] {
            facts.view[i] = 1.0;
        }
        // Near 1, far 1000.
        for (i, value) in [(0, 1.0), (5, 1.0), (10, 1000.0 / 999.0), (11, 1.0), (14, -1000.0 / 999.0)] {
            facts.projection[i] = value;
        }
        let facts = Box::new(facts);
        player.parameters = Some(FrameParameters {
            post: true,
            moving: true,
            ..Default::default()
        });
        player.run_items_inner(vec![
            Item::WorldStart(facts.clone()),
            Item::WorldEnd(facts.clone(), false),
            Item::Post(facts),
        ]);
        let (moving, depth) = seen.borrow_mut().pop().expect("the call of the post chain");
        assert!(depth, "the depth of the frame");
        let moving = moving.expect("the picture of the things that move");
        let readback = device.counted_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 64 * 64 * 8,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        player.encoder.as_mut().unwrap().copy_texture_to_buffer(
            moving.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(64 * 8),
                    rows_per_image: None,
                },
            },
            moving.size(),
        );
        found.push(readback);
    }
    player.end_frame(|_| ());
    let counts: Vec<[usize; 2]> = found
        .iter()
        .map(|readback| {
            readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("the map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("the device waits");
            let bytes = readback.slice(..).get_mapped_range().expect("mapped").to_vec();
            let mut sides = [0; 2];
            for (i, pixel) in bytes.chunks(8).enumerate() {
                let distance = half::f16::from_le_bytes([pixel[6], pixel[7]]).to_f32();
                if distance > 0.0 {
                    assert!((distance - 4.0).abs() < 0.01, "the distance {distance}");
                    sides[(i % 64) / 32] += 1;
                }
            }
            sides
        })
        .collect();
    println!("pixels of the left and of the right triangle in each frame: {counts:?}");
    // The first frame starts to note the moves.
    assert_eq!([counts[0], counts[1], counts[4]], [[0; 2]; 3]);
    for frame in [2, 3] {
        assert_eq!(counts[frame][0], 0, "the triangle that stands still");
        assert!(counts[frame][1] > 100, "frame {frame}: the triangle that moves");
    }
}
