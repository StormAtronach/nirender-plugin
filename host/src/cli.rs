//! The program `nirender-host`: its arguments, its log, and the replay of a capture file
//! (`run`, `run_with`).

use super::*;
use crate::objects::CreateView;

pub(crate) fn option(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

extern "system" {
    fn SetStdHandle(which: u32, handle: *mut core::ffi::c_void) -> i32;
}

/// Sends the text of this program, and the text of a failure, into a file. The file of the
/// run before is kept as `<path>.1`. Returns the handle of the file, which stays open for the
/// program's life.
pub(crate) fn log_to(path: &str) -> Option<isize> {
    use std::os::windows::io::IntoRawHandle;
    crate::crash::rotate_log(std::path::Path::new(path));
    let handle = std::fs::File::create(path).ok()?.into_raw_handle();
    // STD_OUTPUT_HANDLE and STD_ERROR_HANDLE
    unsafe {
        SetStdHandle(-11i32 as u32, handle as _);
        SetStdHandle(-12i32 as u32, handle as _);
    }
    Some(handle as isize)
}

/// Sends the text of this program into the file `log` (when there is one), then runs `then`:
/// what `then` prints is in the file. Gives the handle of the file and the result of `then`.
pub(crate) fn open_log_then<T>(log: Option<&str>, then: impl FnOnce() -> T) -> (Option<isize>, T) {
    let log_file = log.and_then(log_to);
    (log_file, then())
}

/// Runs the renderer as the program `nirender-host` does. `args` are the arguments of the
/// command line, with the name of the program first.
///
/// With `--live <name>` it draws the stream of the shared memory with that name into a
/// window until the stream ends: this is the call for a program that has the renderer as a
/// part, for example the helper of MGE XE. Without it, it draws a frame of a capture file
/// into a picture file.
pub fn run(args: Vec<String>) {
    run_with(args, || None)
}

/// The end of the live mode, after the stream: the pictures in the picture writer's queue, the
/// count of wgpu's dropped lines, then the drain of the log pipe. The program ends after it,
/// and its end (`ExitProcess`) drops the lines that are still in the pipe.
pub(crate) fn end_of_live() {
    crate::picture::wait_for_pictures();
    if let Some(line) = crate::wgpu_log::dropped_line() {
        println!("{line}");
    }
    crate::log_pipe::drain(crate::log_pipe::DRAIN_LIMIT);
}

/// `run` with a program that draws more than the game does: in the live mode, and for a
/// capture file. `make_extension` makes that program's part after the log is set up, so that
/// the lines it prints at its start are in the log.
pub fn run_with(args: Vec<String>, make_extension: impl FnOnce() -> Option<Box<dyn Extension>>) {
    let log = option(&args, "--log");
    let (log_file, extension) = open_log_then(log.as_deref(), || {
        crate::crash::install(crate::crash::dump_path(log.as_deref()));
        // Before the extension: the helper of MGE XE asks for the `log` slot on a thread of
        // its own (`wgpu_log`).
        crate::wgpu_log::install();
        make_extension()
    });
    println!("{}", live::reader_build(extension.as_deref()));
    switches::log_set();
    let backends = match option(&args, "--backend").as_deref() {
        Some("dx12") => wgpu::Backends::DX12,
        Some("vulkan") => wgpu::Backends::VULKAN,
        _ => wgpu::Backends::PRIMARY,
    };
    if let Some(name) = option(&args, "--live") {
        // The live mode writes its log through a pipe, so that no print of the frame thread
        // waits for the disk (`log_pipe`). The end of the stream drains the pipe: the program
        // ends after the return.
        if let Some(file) = log_file {
            crate::log_pipe::start(file);
        }
        // The picture files go to a thread of their own for the same reason (`picture`); the
        // end waits for the pictures in its queue, then drains the log with their lines.
        crate::picture::start_writer();
        live::run(&name, backends, &args, extension);
        end_of_live();
        return;
    }
    if args.len() < 3 {
        eprintln!("use: nirender-host <capture file> <picture.png> [--backend vulkan|dx12] [--frame N | --frames-at N,M,...] [--marks-every N]");
        eprintln!("     nirender-host --live <name of the shared memory> [--backend vulkan|dx12] [--frames N] [--shot picture.png]");
        std::process::exit(2);
    }
    let file = std::fs::read(&args[1]).expect("the capture file");
    assert_eq!(&file[..8], b"NIRCAP01", "not a capture file");
    let mut records = Vec::new();
    let mut at = 8;
    while at + 8 <= file.len() {
        let (tag, length) = (word(&file, at), word(&file, at + 4) as usize);
        // A record that runs past the end of the file: the file was cut, or its length word is
        // wrong. The replay takes the records before it.
        let Some(data) = (at + 8).checked_add(length).and_then(|end| file.get(at + 8..end)) else {
            println!("record of the tag {tag} ({}) at the byte {at} of the capture: {} bytes, {length} needed: refused (it runs past the end of the file); the replay takes the {} records before it", tag::name(tag), file.len() - (at + 8), records.len());
            break;
        };
        records.push((tag, data));
        at += 8 + length;
    }
    if at < file.len() && at + 8 > file.len() {
        println!(
            "capture: {} bytes after the last record are no whole record head: left out",
            file.len() - at
        );
    }
    let frames = records.iter().filter(|(tag, _)| *tag == tag::FRAME_END).count();
    // `--frames-at`: several frames of one replay, each into `<picture>-<frame as 5 digits>.png`
    // (the frames count from 0, as `--frame`). One start of the helper for a capture of many
    // stops, in place of one for each.
    let frames_at: Vec<usize> = option(&args, "--frames-at")
        .map(|text| frames_named(&text, frames))
        .unwrap_or_default();
    // `--marks-every N`: a mark after every N frames (the helper's time for each frame by
    // part), and a wait for the GPU after each frame, for the bench of a long capture
    // (`scripts/wgpu-bench/bench_replay.py` of the docs).
    let marks_every: usize = option(&args, "--marks-every").and_then(|text| text.parse().ok()).unwrap_or(0);
    let wanted = match frames_at.iter().max() {
        Some(&last) => last,
        None => option(&args, "--frame")
            .and_then(|text| text.parse().ok())
            .unwrap_or(frames.saturating_sub(1)),
    };
    let reader = format!("{} ({})", live::program_name(), live::reader_build(extension.as_deref()));
    let header = match capture_header(&records, &reader) {
        Ok(header) => header,
        Err(message) => {
            for line in message.lines() {
                eprintln!("{line}");
            }
            eprintln!("make the capture again with this build");
            std::process::exit(stream_format::EXIT_STREAM_FORMAT as i32);
        }
    };
    // The size of the back buffer. The plugin writes 0 when the game has no renderer at the
    // end of the warm-up.
    let mut width = word(header, stream_format::HEADER_WIDTH_AT);
    let mut height = word(header, stream_format::HEADER_HEIGHT_AT);
    if width == 0 || height == 0 {
        (width, height) = (1280, 720);
    }
    // W632: how the draws of the sky read their BILERP maps; the argument names the arm of a test
    // (engine, trilinear, bias with `--sky-lod-bias`, area, area-tent). The header line names the
    // choice.
    let bias = option(&args, "--sky-lod-bias")
        .and_then(|text| text.parse().ok())
        .unwrap_or(-1.0);
    let sky_map_filter = match option(&args, "--sky-map-filter") {
        Some(name) => SkyMapFilter::parse(&name, bias).unwrap_or_else(|| {
            eprintln!("--sky-map-filter {name}: engine, trilinear, bias, area or area-tent");
            std::process::exit(2);
        }),
        None => extension
            .as_ref()
            .map_or(SkyMapFilter::Engine, |extension| extension.sky_map_filter()),
    };
    println!(
        "{} records, {frames} frames, frame {wanted} into {width} x {height}, sky map filter {}",
        records.len(),
        sky_map_filter.name()
    );

    // The samples of the extension's settings, as in the live mode; `MGE_XE_SAMPLES` is for a test.
    let samples = switches()
        .samples
        .or(extension.as_ref().map(|extension| extension.samples()))
        .unwrap_or(1);
    let renderer = match Renderer::new(
        backends,
        None,
        wgpu::TextureFormat::Rgba8Unorm,
        extension_shaders(extension.as_deref()),
        extension.as_ref().map_or(0, |extension| extension.texture_slots()),
        samples,
    ) {
        Ok((renderer, _)) => renderer,
        Err(refusals) => {
            for refusal in &refusals {
                eprintln!("gpu: {refusal}");
            }
            std::process::exit(crate::stream_format::EXIT_GPU as i32);
        }
    };
    let mut player = Player::new(renderer);
    // A replay makes all the queued mip levels in each frame (`MadeLevels::drain`), so that its
    // pictures do not depend on the frames since a texture's load; `MGE_XE_MADE_LEVELS=budget`
    // keeps the live budget, for the timing of the budget arm (W762 M1).
    player.renderer.made_levels.drain = crate::switches::switches().made_levels_all != Some(false);
    // A fixed cap of a frame's temporaries, not the device's free memory, which changes from run
    // to run (verdict 1032, addendum 2).
    player.renderer.made_levels.fixed_cap = Some(crate::made_levels::TEMPORARY_CAP);
    // The filter of the extension's settings, as in the live mode; the argument is for a test.
    player.renderer.anisotropy = option(&args, "--anisotropy")
        .and_then(|text| text.parse().ok())
        .or(extension.as_ref().map(|extension| extension.anisotropy()))
        .unwrap_or(1);
    player.renderer.sky_map_filter = sky_map_filter;
    player.renderer.tone_at_end = extension.as_ref().is_some_and(|extension| extension.tone_at_end());
    // The order of the extension's settings (the mgeXE.toml beside this program), as in the
    // live mode; `MGE_XE_TABLE_ORDER` goes over it.
    player.take_table_order(extension.as_ref().and_then(|extension| extension.table_order()));
    if let Some(mut extension) = extension {
        extension.offline();
        player.extension = Some(extension);
    }
    // The count of T4 (W766; commit 10 removes it).
    if let Some(path) = crate::switches::switches().t4_counts.as_deref() {
        match crate::t4_count::T4Counter::new(&player.renderer.device, path, player.renderer.samples) {
            Ok(counter) => player.t4 = Some(counter),
            Err(error) => {
                eprintln!("t4 counts: cannot write {path}: {error}");
                std::process::exit(1);
            }
        }
    }
    let device = player.renderer.device.clone();
    // The back buffer of the replay has the scene's format; its pictures come from the 8-bit
    // point.
    let point = Rc::clone(&player.point);
    let blue_first = crate::picture::blue_first(point.format());
    let target = target_texture(
        &device,
        width,
        height,
        player.renderer.scene_format,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let depth = target_texture(
        &device,
        width,
        height,
        player.renderer.depth_format,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
    );
    let depth_view = Rc::new(depth.counted_view(&Default::default()));
    // The frames of which the replay writes a picture.
    let pictured = |frame: usize| {
        if frames_at.is_empty() {
            frame == wanted
        } else {
            frames_at.contains(&frame)
        }
    };
    // The digest of the table's order of each pictured frame, for the end of the report
    // (`table_order::Digest`): a frame without a picture pays nothing for it.
    let mut order_digests = Vec::new();
    let mut frame = 0;
    for (tag, data) in &records {
        // Each frame up to the wanted one is drawn: the game can draw into a rendered texture
        // in one frame and use it in the frames after that.
        if frame <= wanted && !player.drawing() {
            player.begin_frame(&target, Rc::clone(&depth_view), false);
            player.retained.digest_frame(pictured(frame));
        }
        if player.feed(*tag, data) {
            if player.drawing() {
                let mut read = None;
                let this_one = pictured(frame);
                player.end_frame(|encoder| {
                    if this_one {
                        let picture = point.through(&device, encoder, &target);
                        read = Some(copy_picture(&device, encoder, &picture, width, height));
                    }
                });
                if let Some((buffer, row)) = read {
                    let path = if frames_at.is_empty() {
                        args[2].clone()
                    } else {
                        format!("{}-{:05}.png", args[2], frame)
                    };
                    save_picture(&device, &buffer, row, width, height, blue_first, &path);
                    buffer.unmap();
                }
                if let Some(digest) = player.retained.take_digest() {
                    order_digests.push(digest.line(frame));
                }
            }
            frame += 1;
            // The bench waits for the GPU after each frame, out of the timed parts: a replay
            // records faster than the GPU draws, and a queue that is full stalls the submit.
            if marks_every != 0 {
                let _ = device.poll(wgpu::PollType::wait_indefinitely());
            }
            if marks_every != 0 && frame % marks_every == 0 {
                player.mark(&format!("replay frame {frame}"));
            }
        }
    }
    player.print_counts();
    if let Some(counter) = player.t4.as_mut() {
        counter.finish();
    }
    for line in &order_digests {
        println!("{line}");
    }
    // A replay with a fault of a check ends with a code of its own, after its pictures and its
    // report: a failed stage shader has the right pictures and the wrong speed, and a fault of
    // the draw order can leave frame 1 equal. Each fault has its line.
    let checks = player.checks();
    if let Some(fault) = player.renderer.stage_shaders.replay_fault() {
        println!("{fault}");
    }
    if let Some(fault) = crate::checks::replay_fault(&checks) {
        println!("{fault}");
    }
    // The extension prints its last lines when it is dropped with the player: the code comes
    // after them.
    drop(player);
    if let Some(code) = crate::checks::replay_exit_code(&checks) {
        std::process::exit(code as i32);
    }
}

/// The frames of `--frames-at`: numbers with commas, counted from 0, and the word `last` for the
/// last frame of a capture of `frames` frames. A part that is no number and not `last` is left
/// out, as before.
fn frames_named(text: &str, frames: usize) -> Vec<usize> {
    text.split(',')
        .filter_map(|part| match part.trim() {
            "last" => frames.checked_sub(1),
            number => number.parse().ok(),
        })
        .collect()
}

/// The head of the stream of a capture: its first record. A capture whose first record is not
/// a `HEADER`, or whose `HEADER` names another stream format, is refused, as a live helper
/// refuses the stream of the plugin (D131).
fn capture_header<'a>(records: &[(u32, &'a [u8])], reader: &str) -> Result<&'a [u8], String> {
    match records.first() {
        Some(&(tag::HEADER, header)) => stream_format::accept_header(header, reader).map(|_| header),
        Some(&(other, _)) => {
            let name = tag::name(other);
            Err(format!(
                "The first record of the capture has the tag {other} ({name}), not HEADER."
            ))
        }
        None => Err("The capture has no record.".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `--frames-at` takes numbers and the word `last`; a capture with no frame has no last one.
    #[test]
    fn frames_at_takes_numbers_and_the_last_frame() {
        assert_eq!(frames_named("1,last", 30), vec![1, 29]);
        assert_eq!(frames_named(" 0 , 7,x, last ", 8), vec![0, 7, 7]);
        assert_eq!(frames_named("last", 0), Vec::<usize>::new());
        assert_eq!(frames_named("3", 0), vec![3]);
    }

    /// A `HEADER` record of a 1920 x 1080 picture in the stream format `format`.
    fn header(format: u32) -> Vec<u8> {
        let mut record = vec![0; stream_format::HEADER_BUILD_ID_AT + stream_format::HEADER_BUILD_ID_BYTES];
        record[0..4].copy_from_slice(&1920u32.to_le_bytes());
        record[4..8].copy_from_slice(&1080u32.to_le_bytes());
        record[stream_format::HEADER_FORMAT_AT..stream_format::HEADER_FORMAT_AT + 4].copy_from_slice(&format.to_le_bytes());
        record
    }

    /// The replay takes the first record as the head of the stream: a capture of this build's
    /// format plays; one of another format, one with another record first and an empty one
    /// are refused.
    #[test]
    fn a_capture_plays_only_with_a_header_of_this_format_first() {
        let ours = header(stream_format::STREAM_FORMAT);
        let scene = [0u8; 88];
        let played = capture_header(&[(tag::HEADER, &ours), (tag::SCENE_BEGIN, &scene)], "test");
        assert_eq!(played, Ok(&ours[..]));
        let older = header(stream_format::STREAM_FORMAT - 1);
        assert!(capture_header(&[(tag::HEADER, &older)], "test").is_err());
        assert!(capture_header(&[(tag::SCENE_BEGIN, &scene), (tag::HEADER, &ours)], "test").is_err());
        assert!(capture_header(&[], "test").is_err());
    }

    extern "system" {
        fn GetStdHandle(which: u32) -> isize;
    }

    /// What the program part prints at its start is in the log: `open_log_then` sets up the
    /// log first. The print writes to the standard output itself, because the test harness
    /// catches `println!`; the program has no harness and `println!` takes the same way.
    #[test]
    fn the_part_of_the_program_starts_after_the_log() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("nirender-host-log-first-{}.txt", std::process::id()));
        let path_text = path.to_string_lossy().into_owned();
        // STD_OUTPUT_HANDLE and STD_ERROR_HANDLE, back after the test.
        // SAFETY: GetStdHandle only reads the standard handles of this process.
        let (output, error) = unsafe { (GetStdHandle(-11i32 as u32), GetStdHandle(-12i32 as u32)) };
        let (log_file, made) = open_log_then(Some(&path_text), || {
            let mut out = std::io::stdout();
            let _ = writeln!(out, "the part of the program starts");
            let _ = out.flush();
            7
        });
        // SAFETY: the handles are those of this process from before the test.
        unsafe {
            SetStdHandle(-11i32 as u32, output as _);
            SetStdHandle(-12i32 as u32, error as _);
        }
        assert_eq!(made, 7);
        assert!(log_file.is_some());
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(text.contains("the part of the program starts"), "{text:?}");
    }
}
