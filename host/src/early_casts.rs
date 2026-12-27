//! The cast pipelines of the table that a thread makes at the start of a live session.
//!
//! A cast pipeline is made at its first use ([`Renderer::cast_pipeline`]). The first world frame
//! after a load needs about 13 of them, and it took 51 ms for them on DirectX 12: 29 ms for the
//! first opaque one and 15 ms for the first alpha one (the compile of their shader), and less than
//! 1.5 ms for each of the others. Here a thread makes the pipelines of the usual vertex formats
//! before that frame. A key that the thread did not make, or has not made yet, is made at its
//! first use as before.

use crate::renderer::{CastPipelineKey, PipelineMaker};
use crate::Renderer;
use crate::{influences, tangents};
use std::rc::Rc;
use std::sync::mpsc;

/// The state of the extension's pass that the cast pipelines are made for
/// ([`crate::Extension::table_cast_state`]): the values of the same names in
/// [`crate::TableCast`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableCastState {
    pub depth_format: wgpu::TextureFormat,
    pub depth_bias: wgpu::DepthBiasState,
    pub unclipped_depth: bool,
}

/// The vertex formats (D3DFVF, stride) of nearly all shapes of the table: a position, a normal and
/// one coordinate set; the same with a colour; and both with the weights of 4 bones, with and
/// without the list of influences.
const FORMATS: [(u32, u32); 6] = [
    (0x0112, 32),
    (0x0152, 36),
    (0x111C, 48),
    (0x115C, 52),
    (influences::FVF_INFLUENCES | 0x111C, 48),
    (influences::FVF_INFLUENCES | 0x115C, 52),
];

/// The size in bytes of the tangent that a session with the PBR maps adds to a vertex.
const TANGENT_SIZE: u32 = 4;

/// The keys that the thread makes: each format with each face cull, opaque first, because more
/// shapes cast without an alpha test.
fn keys(state: TableCastState, with_tangents: bool) -> Vec<CastPipelineKey> {
    let mut keys = Vec::new();
    for alpha in [false, true] {
        for (fvf, stride) in FORMATS {
            let (fvf, stride) = if with_tangents {
                (fvf | tangents::FVF_TANGENTS, stride + TANGENT_SIZE)
            } else {
                (fvf, stride)
            };
            for cull in [2, 3, 1] {
                keys.push(CastPipelineKey {
                    fvf,
                    stride,
                    topology: 4,
                    cull,
                    alpha,
                    depth: state.depth_format,
                    bias: state.depth_bias,
                    unclipped: state.unclipped_depth,
                });
            }
        }
    }
    keys
}

/// The pipelines that the thread gives, each with its key.
pub(crate) type EarlyCasts = mpsc::Receiver<(CastPipelineKey, wgpu::RenderPipeline)>;

/// Starts the thread; [`None`] when it cannot start, and each pipeline is then made at its first
/// use.
fn start(
    device: wgpu::Device,
    maker: PipelineMaker,
    fragment: wgpu::ShaderModule,
    keys: Vec<CastPipelineKey>,
) -> Option<EarlyCasts> {
    let (sender, made) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("table cast pipelines".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let mut count = 0;
            for key in keys {
                // A key that fails here fails again at its first use, which writes the error.
                let (built, error) = crate::gpu::guarded(&device, || maker.build_cast(key, &fragment));
                let Some(pipeline) = built.filter(|_| error.is_none()) else {
                    continue;
                };
                // The session can end before the pipelines are made.
                if sender.send((key, pipeline)).is_err() {
                    return;
                }
                count += 1;
            }
            println!(
                "table cast: {count} pipelines made on a thread in {:.0} ms",
                started.elapsed().as_secs_f64() * 1000.0
            );
        });
    if let Err(error) = &spawned {
        println!("table cast: no thread for the pipelines ({error}); each is made at its first use");
    }
    spawned.is_ok().then_some(made)
}

impl Renderer {
    /// Starts the thread of the cast pipelines for the extension's pass.
    pub(crate) fn start_early_casts(&mut self, state: TableCastState) {
        let keys = keys(state, self.pbr);
        self.early_casts = start((*self.device).clone(), self.maker.clone(), self.shader.clone(), keys);
    }

    /// Takes the cast pipelines that the thread made since the last call. A pipeline that the
    /// frame made in the meantime stays.
    pub(crate) fn take_early_casts(&mut self) {
        let Some(made) = &self.early_casts else { return };
        loop {
            match made.try_recv() {
                Ok((key, pipeline)) => {
                    self.cast_pipelines.entry(key).or_insert_with(|| Some(Rc::new(pipeline)));
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        self.early_casts = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: TableCastState = TableCastState {
        depth_format: wgpu::TextureFormat::Depth16Unorm,
        depth_bias: wgpu::DepthBiasState {
            constant: 4,
            slope_scale: 1.1,
            clamp: 0.005,
        },
        unclipped_depth: false,
    };

    /// The keys of the first world frame of a session with the PBR maps on (the log of
    /// 2026-12-28) are among the keys of the thread, and no key comes twice.
    #[test]
    fn the_keys_of_a_first_world_frame_are_made_early() {
        let keys = keys(STATE, true);
        for (fvf, stride, cull, alpha) in [
            (536871186, 36, 2, false),
            (536871250, 40, 2, false),
            (536871186, 36, 3, false),
            (536875292, 52, 2, false),
            (536875292, 52, 1, false),
            (536871250, 40, 3, false),
            (536875356, 56, 2, false),
            (536871250, 40, 2, true),
            (536875292, 52, 2, true),
            (536871250, 40, 1, false),
            (536871186, 36, 2, true),
            (536871250, 40, 1, true),
            (536871186, 36, 1, false),
        ] {
            let wanted = |key: &&CastPipelineKey| (key.fvf, key.stride, key.cull, key.alpha) == (fvf, stride, cull, alpha);
            assert_eq!(
                keys.iter().filter(wanted).count(),
                1,
                "fvf {fvf:#x}, stride {stride}, cull {cull}, alpha {alpha}"
            );
        }
        let unique: std::collections::HashSet<_> = keys.iter().collect();
        assert_eq!(unique.len(), keys.len());
    }

    /// The thread makes every key, with and without tangents, and the renderer then has them with
    /// no pipeline to make. Needs a GPU:
    /// `cargo test -p nirender-host -- --ignored early_casts --test-threads=1`.
    #[test]
    #[ignore = "needs a GPU"]
    fn early_casts_of_every_key_reach_the_renderer() {
        let (mut renderer, _) = Renderer::new(
            wgpu::Backends::all(),
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            crate::extension::extension_shaders(None),
            0,
            1,
        )
        .expect("a device");
        for pbr in [false, true] {
            renderer.pbr = pbr;
            renderer.start_early_casts(STATE);
            let started = std::time::Instant::now();
            while renderer.early_casts.is_some() {
                assert!(started.elapsed().as_secs() < 60, "the thread did not end");
                renderer.take_early_casts();
                std::thread::yield_now();
            }
            for key in keys(STATE, pbr) {
                assert!(matches!(renderer.cast_pipelines.get(&key), Some(Some(_))), "{key:?}");
            }
        }
    }
}
