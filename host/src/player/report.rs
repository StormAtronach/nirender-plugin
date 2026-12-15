//! The marks and the counts of a run, printed for the log.

use crate::checks::{self, Check};
use crate::*;

impl Player {
    /// The checks of the session that a tool reads ([`crate::checks`]): a new check is one entry
    /// here. The sentences of [`Player::print_counts`] have the detail of each.
    pub(crate) fn checks(&self) -> Vec<Check> {
        let c = &self.renderer.counts;
        vec![
            Check::new(checks::EARLY_WORLD_DRAWS, c.early_checks, c.early_scenes),
            Check::new(
                checks::OWN_VIEWS,
                c.view_places + c.view_places_no_view,
                c.view_places_no_view,
            ),
            Check::new(checks::READS_PAST_END, c.records, crate::reads_past_end()),
            Check::new(checks::UNKNOWN_RECORDS, c.records, c.unknown_records),
            Check::new(checks::GPU_ERRORS, c.frames, crate::gpu::errors()),
            self.renderer.stage_shaders.check(),
        ]
    }

    /// Prints the counts since the last mark, for one step of a scenario.
    pub(crate) fn mark(&mut self, text: &str) {
        let counts = &self.renderer.counts;
        let frames = counts.frames - self.mark_frames;
        let draws = counts.draws - self.mark_draws;
        let runs = counts.pipeline_runs - self.mark_runs;
        let busy: u64 = counts
            .times
            .iter()
            .zip(self.mark_times)
            .map(|(now, before)| *now - before)
            .sum();
        let per_frame = |time: u64| ticks::duration(time).as_secs_f64() * 1000.0 / frames.max(1) as f64;
        println!(
            "mark {text}: {frames} frames, {:.1} draws in {:.1} pipeline runs for each frame, busy {:.3} ms for each frame:",
            draws as f64 / frames.max(1) as f64,
            runs as f64 / frames.max(1) as f64,
            per_frame(busy)
        );
        for ((name, now), before) in TIME_NAMES.iter().zip(counts.times).zip(self.mark_times) {
            println!("  {:6.3}  {name}", per_frame(now - before));
        }
        let now = gpu_mark(counts);
        let before = self.mark_gpu;
        if now.frames != before.frames {
            let between = crate::data::GpuMark {
                passes: now.passes - before.passes,
                frame: now.frame - before.frame,
                frames: now.frames - before.frames,
                span: now.span - before.span,
                parts: now.parts - before.parts,
                overflows: now.overflows - before.overflows,
            };
            println!("  {}", gpu_line(&between, None));
        }
        let work = gpu::work();
        let delta: Vec<u64> = work.iter().zip(self.mark_work).map(|(now, before)| now - before).collect();
        println!(
            "  work: {:.2} submits, {:.3} ms in them; {:.2} bind groups made for the frame, {:.3} ms in them; for each frame",
            delta[0] as f64 / frames.max(1) as f64,
            delta[1] as f64 / 1e6 / frames.max(1) as f64,
            delta[2] as f64 / frames.max(1) as f64,
            delta[3] as f64 / 1e6 / frames.max(1) as f64
        );
        let passes = gpu::passes();
        let delta: [u64; gpu::PASS_COUNTS] = core::array::from_fn(|i| passes[i] - self.mark_passes[i]);
        let named = pass_report::passes();
        let named_delta: Vec<(&str, u64)> = named
            .iter()
            .map(|(name, now)| (*name, now - self.mark_named.get(name).copied().unwrap_or(0)))
            .collect();
        println!("  {}", gpu::pass_line(&delta, &named_delta, frames as u64));
        self.mark_passes = passes;
        self.mark_named = named;
        println!("  {}", self.renderer.held_line());
        if let Some(line) = self.renderer.pbr_line() {
            println!("  {line}");
        }
        if let Some(file) = crate::switches::switches()
            .held_dump
            .as_deref()
            .and_then(|folder| held_dump_file(folder, text))
        {
            self.write_held_dump(&file);
        }
        let errors = gpu::errors();
        if errors != self.mark_errors {
            println!("  gpu errors: {}", errors - self.mark_errors);
        }
        self.mark_work = work;
        self.mark_errors = errors;
        self.mark_gpu = gpu_mark(counts);
        self.mark_times = counts.times;
        self.mark_frames = counts.frames;
        self.mark_draws = counts.draws;
        self.mark_runs = counts.pipeline_runs;
    }

    /// Writes the held dump ([`Renderer::held_dump`]) to `file`, and one line of the mark
    /// report with the count and the file, or with the error of the write.
    fn write_held_dump(&self, file: &std::path::Path) {
        let lines = self.renderer.held_dump();
        let geometries = lines.len() - 1;
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(file, lines.join("\n") + "\n"));
        match written {
            Ok(()) => println!("  held dump: {geometries} geometries to {}", file.display()),
            Err(error) => println!("  held dump: not written to {}: {error}", file.display()),
        }
    }

    pub(crate) fn print_counts(&self) {
        // The GPU objects made, and those of the steady frames with their lines (the gate
        // reads the first line).
        for line in crate::objects::report_lines() {
            println!("{line}");
        }
        let c = &self.renderer.counts;
        println!(
            "draws {} in {} pipeline runs, pipelines {}, textures {}, samplers {}",
            c.draws,
            c.pipeline_runs,
            self.renderer.pipelines.len(),
            c.textures,
            self.renderer.samplers.len()
        );
        println!(
            "geometry: {} records ({:.1} MB; {} of a known geometry written into its ranges, {} into new ranges because a draw of the frame named the old), {} draws from them, {} records that did not parse, {} draws of more index entries than their geometry has",
            c.geometry_records,
            c.geometry_bytes as f64 / 1e6,
            c.geometry_in_place,
            c.geometry_drawn_in_frame,
            c.geometry_draws,
            c.geometry_bad,
            c.geometry_short
        );
        if c.tangent_geometries != 0 {
            println!(
                "tangents: {} geometries, {} vertices, {} vertices with no tangent, {} split corners, {:.1} ms",
                c.tangent_geometries,
                c.tangent_vertices,
                c.tangent_none,
                c.tangent_split,
                crate::ticks::duration(c.tangent_ticks).as_secs_f64() * 1000.0
            );
        }
        println!(
            "material: {} records; {} records of any tag shorter than their tag needs, refused",
            c.material_records, c.short_records
        );
        if crate::reads_past_end() != 0 {
            println!("reads past the end of a buffer: {} (of a record or a part of one; a fault of the rule of `tag::needed`, not of the plugin)", crate::reads_past_end());
        }
        if c.unknown_records != 0 {
            println!(
                "records of a tag this build does not know: {}, skipped; the first tag {}",
                c.unknown_records, c.unknown_tag
            );
        }
        println!("{}", self.renderer.held_line());
        if let Some(line) = self.renderer.pbr_line() {
            println!("{line}");
        }
        println!("{}", self.renderer.stage_shaders.report());
        println!("{}", self.renderer.stage_shaders.facts_report());
        println!("{}", self.renderer.stage_shaders.uber_set_report());
        println!("{}", self.renderer.making_report());
        println!("shapes: {} records, {} draws from them, {} without a geometry or a material, {} that cannot change the picture (not drawn)", c.shape_records, c.shape_draws, c.shape_missing, c.shape_keeping);
        println!("light keys: {} draws whose colour cannot take light dropped their lights; {} draws with no lights had no light loop", c.blind_light_draws, c.zero_light_draws);
        println!(
            "shadow casters: {} draws shaded by the extension, {} of them with the world's lights; {} of their own point lights not among the world's",
            c.caster_shaded, c.caster_world_lights, c.caster_own_not_world
        );
        println!(
            "world lights: {} frames of the mode world had no set of the world's lights (no light events of MWSE) and kept the draws' own lights",
            c.world_without_set
        );
        println!(
            "world space: {} draws in the world's own space took the world's lights; scenes whose draws in that space kept their own: {} not lit as the world, {} with no world view, {} for the view, {} for the projection, {} with a camera origin",
            c.world_space_lights, c.world_space_refused[0], c.world_space_refused[1], c.world_space_refused[2], c.world_space_refused[3], c.world_space_refused[4]
        );
        println!(
            "vertex world: {} draws lit for each vertex took the world's lights ({} lights, {} left out by the cap); {} kept their own for want of a bound, {} for want of a space of the world's lights",
            c.vertex_world_lists, c.vertex_world_lights, c.vertex_world_dropped, c.vertex_world_no_bound, c.vertex_world_no_space
        );
        println!(
            "pixel world: {} draws lit for each pixel took the world's lights with no end in their lists ({} lights, {} left out by the cap, the most in one list {}); {} kept their own for want of a bound, {} for want of a space; {} took none, as the last frame's world had no light with no end; {} lights with no end left out of the world's clusters over the frames",
            c.pixel_world_lists, c.pixel_world_lights, c.pixel_world_dropped, c.pixel_world_most, c.pixel_world_no_bound, c.pixel_world_no_space, c.pixel_world_skipped, c.world_no_end_lights
        );
        let own = c.vertex_world_own;
        println!(
            "vertex world own lights: {} own point lights kept in the draws' lists, {} of them within the reach of the draw, {} beyond it (the largest gap {:.2} of the reach), {} not among the world's lights",
            own.lights, own.in_reach, own.beyond, own.largest_gap, own.not_in_set
        );
        println!(
            "particle light: {} particle draws took the engine's light",
            c.engine_light_particles
        );
        println!(
            "particle hook: {} particle draws took the extension's colour function",
            c.particle_hook_draws
        );
        println!("instances: {} records and {} moves ({} checked against a full record, {} different), {} draws from them, {} draws of an instance not known, {} blends of the engine merged into the sorted list", c.instance_records, c.instance_moves, c.moves_checked, c.moves_different, c.instance_draws, c.instance_missing, c.merged_blends);
        println!(
            "sorted queue: {} places of the table's blends drawn in the engine's order, {} of an instance not known, {} outside the world scene, {} of an instance the table does not sort; {} sorted blends of the table without a place, not displayed by the engine ({} of them in frames with no place at all); {} places after the frame's first sorted blends; {} items of the table's blends before a depth clear after the world (the queue still open); {} instances whose sort mark differs from the rule of their material",
            c.queued_places, c.queued_unknown, c.queued_outside, c.queued_not_sorted, c.sorted_without_place, c.sorted_without_place_no_places, c.queued_late_places, c.blends_before_clear, c.sort_mark_differs
        );
        println!("{}", self.retained.counts.order.line(self.retained.table_order));
        println!(
            "main view's walk places not used: {} places of the table's blends in the engine's walk (the main view draws such a blend at its place in the shown list)",
            c.walk_places_unused
        );
        println!(
            "views of their own: {} views drawn (a save's picture, a mod's camera), {} places drawn in them, {} of an instance with no slot to draw, {} not drawn because their scene has no view, {} of an instance not known; {} views not drawn because the scene slots were full; {} views of another camera with the last frame's shade",
            c.views, c.view_places, c.view_places_empty, c.view_places_no_view, c.view_unknown, c.views_dropped, c.view_shade_late
        );
        println!(
            "water-plane split of the table: {} pictures whose table blends drew without it because the scene slots were full",
            c.split_slots_dropped
        );
        println!(
            "view kinds: of the views drawn, {} main (the world camera on a root of its own), {} pictures (a texture), {} of another screen; {} of them have the shade in their additions",
            c.view_kinds[ViewKind::Main as usize], c.view_kinds[ViewKind::Picture as usize], c.view_kinds[ViewKind::OtherScreen as usize], c.view_with_shade
        );
        if c.tier_views != 0 || c.tier_ends != 0 || c.tier_posts != 0 || c.tier_unserved != 0 {
            println!(
                "full tier parts in views of their own: {} scenes got the extension's call at the start of their world (distant land, distant statics, glows), {} of them drew; {} got the call at its end (grass); {} pictures got the post chain, {} of them without the copies that the chain reads; {} calls could not be served (no extension or no pass)",
                c.tier_views, c.tier_drew, c.tier_ends, c.tier_posts, c.tier_posts_uncopied, c.tier_unserved
            );
        }
        if c.early_checks != 0 {
            println!(
                "early world draws: {} starts of a world for the extension checked, {} scenes with draws of their world already in the target, {} draws",
                c.early_checks, c.early_scenes, c.early_draws
            );
        }
        if c.world_after_main_view != 0 {
            println!("world scenes after a main view with a root of its own: {} (the table's main view drew in them, the world did not start again)", c.world_after_main_view);
        }
        self.print_view_times();
        println!("{}", self.views.slots_line());
        println!("{}", self.views.tier.line());
        println!(
            "scene targets: {} scenes named their target, {} of them another target than the SetRenderTarget calls gave; {} draws of a world view with an orthographic projection",
            c.scene_targets, c.scene_target_changed, c.orthographic_world_draws
        );
        let r = &self.retained.counts;
        println!(
            "retained: {} instances in {} slots and {} buckets ({} places for buckets); {} drawn ({} sorted blends), {} culled, {} skipped waiting for their bones, {} stale bucket entries skipped, {} calls in {} views; {} moved in place, {} made again for a geometry sent again, {} instances again for a texture with made levels after them; {} without a geometry, {} without a material; the origin moved {} times to the camera's place and {} times with a change of the scene's kind",
            r.instances, r.slots, r.buckets, r.bucket_places, r.drawn, r.sorted, r.culled, r.without_bones, r.stale_bucket_entries, r.calls, r.views, r.moves, r.refreshed, r.refreshed_for_texture, r.no_geometry, r.no_material, r.rebases, r.kind_changes
        );
        println!(
            "retained vertex world: {} world runs made, {} world lights moved, came or went, {} tests of them against a slot, {} lights left out by the cap, {} times every slot pointed again",
            r.vertex_world_rebuilds, r.vertex_world_changed_lights, r.vertex_world_tests, r.vertex_world_dropped, r.vertex_world_repoints
        );
        println!(
            "retained light runs: a list of {} indexes, grown {} times; the most end {} with {} live; the largest end for its live units {} with {} live; {} uploads with the end past 4 x live + 1024",
            r.light_list_size, r.light_list_grows, r.light_list_end_most[0], r.light_list_end_most[1], r.light_list_worst[0], r.light_list_worst[1], r.light_list_past_bound
        );
        println!(
            "retained pixel world: {} of the world runs for slots lit for each pixel, {} lights left out of them by the cap, the most in one run {}",
            r.pixel_world_runs, r.pixel_world_dropped, r.pixel_world_most
        );
        let j = &r.joins;
        let (views, pairs) = (r.views.max(1) as f64, j.pairs.max(1) as f64);
        println!(
            "draw calls of the table: {} calls in {} views, {:.1} calls a view; each call against the call before it ({} pairs): same pipeline {:.1}%, stencil {:.1}%, vertex buffer {:.1}%, index buffer {:.1}%; a call that repeats all four (could join the call before it): {:.1}% of the pairs, {:.1} a view, in {:.2} runs a view of {:.1} calls on average (longest {})",
            r.calls,
            r.views,
            r.calls as f64 / views,
            j.pairs,
            100.0 * j.same_pipeline as f64 / pairs,
            100.0 * j.same_stencil as f64 / pairs,
            100.0 * j.same_vertices as f64 / pairs,
            100.0 * j.same_indexes as f64 / pairs,
            100.0 * j.joins.pairs as f64 / pairs,
            j.joins.pairs as f64 / views,
            j.joins.runs as f64 / views,
            j.joins.calls as f64 / j.joins.runs.max(1) as f64,
            j.joins.longest
        );
        if self.renderer.tier == crate::request::TextureTier::C {
            println!(
                "draw calls of the table, tier C: with the stage group of the call before too: {:.1}% of the pairs, {:.1} a view, in {:.2} runs a view of {:.1} calls on average (longest {})",
                100.0 * j.stage_joins.pairs as f64 / pairs,
                j.stage_joins.pairs as f64 / views,
                j.stage_joins.runs as f64 / views,
                j.stage_joins.calls as f64 / j.stage_joins.runs.max(1) as f64,
                j.stage_joins.longest
            );
        }
        println!(
            "draw_retained: {:.3} ms a frame, {:.4} ms a view, {:.5} ms a call",
            crate::ticks::duration(j.ticks).as_secs_f64() * 1000.0 / c.frames.max(1) as f64,
            crate::ticks::duration(j.ticks).as_secs_f64() * 1000.0 / views,
            crate::ticks::duration(j.ticks).as_secs_f64() * 1000.0 / r.calls.max(1) as f64
        );
        let l = &j.left_out;
        let frames = c.frames.max(1) as f64;
        println!(
            "state sets left out (the pass had the value): pipeline lookups {:.1} a frame, stencil {:.1}, vertex buffer {:.1}, index buffer {:.1}",
            l.pipelines as f64 / frames,
            l.stencils as f64 / frames,
            l.vertices as f64 / frames,
            l.indexes as f64 / frames
        );
        println!("draw calls joined into the call before them (the buckets that set nothing new): {:.1} a frame, {:.1}% of the pairs", l.calls as f64 / frames, 100.0 * l.calls as f64 / j.pairs.max(1) as f64);
        println!(
            "shown list: {} lists of the main view, {} instances in them",
            r.shown_lists, r.shown_ids
        );
        println!(
            "instance census: {} lists of the plugin, {} instances held here that a list lacked",
            c.instance_censuses, c.instance_orphans
        );
        let (entries, entry_stages) = self.retained.effect_entry_counts();
        let (turning, controlled) = self.retained.effect_chain_counts();
        println!(
            "effect chains: {turning} texture effects under a turning billboard, {controlled} with only a controller; {} chain records; {entries} entries of texture effects, {entry_stages} stages name them, {} entries written; {:.3} s making them, {:.3} s in the upload of the table",
            r.chain_records, r.entry_writes, r.turn_seconds, r.upload_seconds
        );
        for line in self.retained.turn_checks.lines() {
            println!("{line}");
        }
        let (morph_steps, morph_skipped) = self.renderer.morph_counts();
        println!(
            "morphs: {} records of targets, {} steps made on the GPU, {} not made, {} for a geometry not held",
            c.morph_targets, morph_steps, morph_skipped, c.morph_missing
        );
        println!(
            "uv controllers: {} records with the state of the vertices, {} steps, {} for a geometry not held",
            c.uv_bases, c.uv_steps, c.uv_missing
        );
        println!(
            "retained instance uploads: {} whole, {} of the instances alone for a new origin in {:.3} s, {} runs of changed entries with {:.1} MB",
            c.instance_uploads_whole,
            c.instance_uploads_origin,
            c.upload_origin_seconds,
            c.instance_upload_runs,
            c.instance_upload_bytes as f64 / 1e6
        );
        println!(
            "table upload (D109 gain 3): case changed {} frames, {:.3} s; case all {} frames, {:.3} s; {} record writes with {:.1} MB (record {} bytes, instance entry {} bytes); {} entries moved in {} runs, {:.1} MB of runs of which {:.1} MB gap",
            c.upload_changed_cases,
            c.upload_changed_seconds,
            c.instance_uploads_whole,
            c.upload_all_seconds,
            c.record_writes,
            c.record_write_bytes as f64 / 1e6,
            crate::data::RECORD_SIZE,
            crate::data::INSTANCE_SIZE,
            c.instance_entries_moved,
            c.instance_upload_runs,
            c.instance_upload_bytes as f64 / 1e6,
            c.instance_gap_bytes as f64 / 1e6
        );
        let ((most_writes, writes_frame), (most_seconds, seconds_frame)) = c.write_frame_most();
        println!(
            "draw copies (W125): {} for a plane split, {} for an extension's pass of kept draws, {} with the fog range of a view into a texture, 2 writes each; {} instances; {:.3} s; the most of a frame: {} writes (copies and changed records) in frame {}, {:.3} ms (copies and the case changed) in frame {}",
            c.draw_copies[0],
            c.draw_copies[1],
            c.draw_copies[2],
            c.draw_copy_instances,
            c.draw_copy_seconds,
            most_writes,
            writes_frame,
            most_seconds * 1e3,
            seconds_frame
        );
        let clamps = c.scene_clamps;
        println!(
            "scene clamps (W766): {:.2} a frame over {:.0} pixels a frame; of them before a resolve {:.2} a frame over {:.0} pixels a frame; {} frames",
            clamps.clamps as f64 / frames,
            clamps.pixels as f64 / frames,
            clamps.at_resolve as f64 / frames,
            clamps.at_resolve_pixels as f64 / frames,
            c.frames
        );
        println!(
            "rules of the engine not followed: {} shapes with flat shading, {} shapes with specular lighting",
            c.shape_flat, c.shape_specular
        );
        println!(
            "skinned shapes {}, particle systems {} ({} of them from INSTANCE_PARTICLES records)",
            c.shape_skinned, c.shape_particles, c.instance_particles
        );
        match self.renderer.particle_quads_made() {
            Some((systems, particles)) => {
                println!("particle quads made on the GPU: {systems} systems, {particles} particles")
            }
            None => println!("particle quads made on the GPU: none (no system yet)"),
        }
        println!("shapes held for the extension {}, {} of them lost waiting for a place in the sorted queue, {} that blend drawn at the end of the world scene", c.held, c.held_sorted_lost, c.held_sorted_fallback);
        println!(
            "lost waiting for the sorted queue's flush (not drawn): {} blended draws of the engine's path, {} places of the table's blends",
            c.draws_sorted_lost, c.places_sorted_lost
        );
        println!(
            "classes of the extension: {} calls at a draw of the class, {} calls in frames without a draw of the class",
            c.class_calls, c.class_calls_without_draw
        );
        println!(
            "lights: {} records, {} destroyed, {} known now, {} lights of a shape without a record",
            c.light_records,
            c.lights_gone,
            self.renderer.lights_known.len(),
            c.light_missing
        );
        println!(
            "clusters: {:.1} lights and {:.0} entries for each frame, {} frames with more lights than a mask holds; {:.3} ms of the helper for each frame (with the world mode's shade of the table's lights)",
            c.cluster_lights as f64 / c.frames.max(1) as f64,
            c.cluster_entries as f64 / c.frames.max(1) as f64,
            c.cluster_frames_many,
            ticks::duration(c.times[TIME_CLUSTERS]).as_secs_f64() * 1000.0 / c.frames.max(1) as f64
        );
        let full = |name: &str, d: &crate::lights::ClusterDrops| {
            format!(
                "{name}: {} entries dropped, {} full clusters, {} frames with a full cluster, at most {} lights in a cluster",
                d.entries, d.clusters, d.frames, d.most
            )
        };
        let drops = &c.cluster_drops;
        println!(
            "full clusters (the strongest {} lights stay): {}; {}; {}",
            crate::lights::CLUSTER_LIGHTS,
            full("draws", &drops[crate::lights::DRAWS_BINNING]),
            full("extension", &drops[crate::lights::EXTENSION_BINNING]),
            full("world", &drops[crate::lights::WORLD_BINNING])
        );
        println!(
            "lights for the extension: {:.1} for each frame",
            c.extension_lights as f64 / c.frames.max(1) as f64
        );
        let world = &c.extension_world;
        let per_build = |n: u64| n as f64 / world.frames.max(1) as f64;
        println!(
            "point lights of the world for the extension: {:.1} kept for each build (at most {}), {:.1} outside the view, {:.1} past the cap of {}; {} builds with no set of the world's lights kept the draws' lights",
            per_build(world.kept),
            world.most,
            per_build(world.outside),
            per_build(world.over_cap),
            crate::lights::EXTENSION_WORLD_CAP,
            c.extension_without_set
        );
        println!(
            "copies for the extension: {:.2} of the picture and {:.2} of the depth for each frame",
            c.picture_copies as f64 / c.frames.max(1) as f64,
            c.depth_copies as f64 / c.frames.max(1) as f64
        );
        // With `MGE_XE_GPU_TIME=1`: the GPU time of all timed frames (a replay has no marks).
        if c.gpu_frames != 0 {
            println!("{}", gpu_line(&gpu_mark(c), c.gpu_first));
            // The named spans (`stamps::Stamps`) by kind, the most time first. The parts do not
            // overlap one another; a part's time holds the copies and the details inside it.
            let frames = c.gpu_frames as f64;
            let ms = |time: f64| time / 1e6 / frames;
            let mut named = c.gpu_named.clone();
            named.sort_by(|a, b| b.2.total_cmp(&a.2));
            let of = |kind: stamps::StampKind| named.iter().filter(move |(_, k, _, _)| *k == kind);
            let parts: f64 = of(stamps::StampKind::Part).map(|(_, _, time, _)| time).sum();
            println!(
                "gpu by part: {:.3} ms of the frame's {:.3} ms in named parts, {:.3} ms in none",
                ms(parts),
                ms(c.gpu_frame),
                ms(c.gpu_frame - parts)
            );
            for (name, _, time, count) in of(stamps::StampKind::Part) {
                println!(
                    "  {:7.3} ms  {name} ({:.2} for each frame)",
                    ms(*time),
                    *count as f64 / frames
                );
            }
            let copies: f64 = of(stamps::StampKind::Outside).map(|(_, _, time, _)| time).sum();
            println!("gpu copies and resolves: {:.3} ms (one made inside a part, for a class of draws or the held draws, is in that part's time too)", ms(copies));
            for (name, _, time, count) in of(stamps::StampKind::Outside) {
                println!(
                    "  {:7.3} ms  {name} ({:.2} for each frame)",
                    ms(*time),
                    *count as f64 / frames
                );
            }
            if of(stamps::StampKind::Detail).next().is_some() {
                println!("gpu details (inside a part, or in an encoder of their own before the frame):");
                for (name, _, time, count) in of(stamps::StampKind::Detail) {
                    println!(
                        "  {:7.3} ms  {name} ({:.2} for each frame)",
                        ms(*time),
                        *count as f64 / frames
                    );
                }
            }
        }
        println!("not drawn: other target {}, vertex format {}", c.other_target, c.no_layout);
        println!(
            "not complete: draws with a texture that is not in the stream {}, more than 6 stages {}; draws with a made or moved texture coordinate {}; the most lights of a draw {}",
            c.missing_textures, c.more_stages, c.coordinate_work, c.most_lights
        );
        println!(
            "texture levels written again {}, not written {}; textures with a block format made as pixels {}",
            c.texture_updates, c.texture_updates_lost, c.textures_decoded
        );
        println!("{}", self.renderer.made_levels.report_line());
        println!("{}", self.renderer.made_levels.frame_line());
        println!("{}", self.renderer.made_levels.census_line());
        println!("sky map filter: {}", self.renderer.sky_map_filter.name());
        for (reason, count) in &c.lost_reasons {
            println!("  not written: {reason}: {count}");
        }
        println!(
            "rendered textures made {} ({} of them smaller than the game asked: the device's largest side), draws into them {}, copies of pixels into them {}, pixel reads {}",
            c.render_textures, c.render_textures_cut, c.target_draws, c.target_copies, c.pixel_reads
        );
        println!(
            "flushes split {}: texture runs ahead of the back buffer's items {}, held for their kinds {}, held for their textures {}; flushes that ran every item for their operation {}",
            c.flush_splits, c.flush_runs_ahead, c.flush_runs_held_kind, c.flush_runs_held_textures, c.flush_operation_waits
        );
        println!(
            "map tiles copied {}, tile reads given to the game {}, tiles not copied {}",
            c.tile_copies, c.tile_reads, c.tiles_lost
        );
        println!(
            "draws in screen coordinates {}, not drawn {}",
            c.screen_draws, c.screen_draws_lost
        );
        println!("copies of a draw without room in the records of the frame {}", c.no_record);
        println!(
            "draw records: room for {} in one binding; draws not drawn past it {}, retained slots past it {}",
            self.renderer.record_limit, c.records_over_limit, c.retained_over_limit
        );
        println!(
            "draws of more than {} stages: overflow records of the frames {}, overflow slots of the table now {}",
            crate::data::RECORD_STAGES,
            c.overflow_records,
            self.retained.counts.overflow_slots
        );
        println!(
            "draws by their stages, 0 to {}: of the frames {:?}, slots made in the table {:?}",
            crate::data::STAGES,
            c.draws_by_stages,
            self.retained.counts.slots_by_stages
        );
        println!(
            "indirect calls {}, draws in them {}, draws one by one for want of room {}",
            c.indirect_calls, c.indirect_draws, c.indirect_over
        );
        if self.renderer.tier == crate::request::TextureTier::C {
            println!(
                "texture groups of tier c: made {}, kept now {}",
                c.array_groups_made,
                self.renderer.stage_groups.len()
            );
        } else {
            println!(
                "texture arrays: kept from the frame before in {} frames, laid out again in {}, groups made {} (small groups kept from a frame before {}); the most textures of a frame {}, stages over the room {} (of them retained textures with no pinned slot {}; room for {}, pinned at most {}), textures that came again for a handle with a slot {}, pinned slots freed {}, dropped from the end {} (pinned now {}, free {}, the most {}), stages drawn from a slot of the frame until their pinned slot came {}, retained textures pinned before their record {}, pinned slots in use that took another texture {} with other facts and {} with the same",
                c.arrays_kept,
                c.arrays_laid_out,
                c.array_groups_made,
                c.small_groups_kept,
                c.most_frame_textures,
                c.over_array_cap,
                c.pinned_over,
                self.renderer.array_cap,
                self.renderer.array_cap.saturating_sub(crate::FRAME_RESERVE + 1),
                c.textures_replaced,
                c.textures_unpinned,
                c.pinned_dropped,
                self.renderer.pinned_textures.len(),
                self.renderer.pinned_free.len(),
                c.pinned_most,
                c.pinned_late,
                c.pinned_before_record,
                c.pinned_replaced[0],
                c.pinned_replaced[1]
            );
        }
        let influences = self.renderer.influences.report();
        println!(
            "geometry pools: {:.1} MB of vertices in {} buffers of {:.0} MB in all, {:.1} MB of indexes in {} buffers of {:.0} MB in all, {} bytes of bone influences in a buffer of {} bytes that grew {} times, {} vertex and {} index ranges of another buffer given back and ignored",
            self.renderer.vertex_pool.used as f64 / 1e6,
            self.renderer.vertex_pool.chunks(),
            self.renderer.vertex_pool.capacity() as f64 / 1e6,
            self.renderer.index_pool.used as f64 / 1e6,
            self.renderer.index_pool.chunks(),
            self.renderer.index_pool.capacity() as f64 / 1e6,
            influences.0,
            influences.1,
            influences.2,
            self.renderer.vertex_pool.ignored_gives,
            self.renderer.index_pool.ignored_gives
        );
        for (format, count) in &c.texture_formats {
            println!("texture format {format:#x} not made: {count}");
        }
        for line in pass_report::exit_lines() {
            println!("{line}");
        }
        // The checks, always and last: a tool reads these lines, not the sentences above.
        for check in self.checks() {
            println!("{}", check.line());
        }
    }

    /// The CPU time of each view group (`view_times`): for each frame that had the group, and
    /// in its worst frame. The GPU time of a group is its span of the same name (`gpu by part`,
    /// with `MGE_XE_GPU_TIME=1`): both cover the same items.
    fn print_view_times(&self) {
        let c = &self.renderer.counts;
        let totals = c.view_times.totals();
        println!(
            "view groups (CPU): {} groups in {} frames; the GPU time of each is the span of the same name; N of \"view of its own N\" is the view's order in its frame, so views of one order, size, kind and camera share a name",
            totals.len(),
            c.frames
        );
        let ms = |time: u64| ticks::duration(time).as_secs_f64() * 1000.0;
        for total in totals {
            let frames = total.frames.max(1);
            println!(
                "  {:7.3} ms for each of {} frames from frame {}, {:7.3} ms in the worst (frame {}), {:.1} places for each frame  {}",
                ms(total.ticks) / frames as f64,
                total.frames,
                total.first_frame,
                ms(total.worst),
                total.worst_frame,
                total.places as f64 / frames as f64,
                total.name
            );
        }
    }
}

/// The text of a mark that asks for the held dump starts with this.
const HELD_DUMP_MARK: &str = "held dump ";

/// The file of the held dump for a mark in `folder`: `held-<the rest of the mark's text, with
/// spaces as _>.tsv`. [`None`] when the mark does not ask for the dump, or names no label.
fn held_dump_file(folder: &std::path::Path, mark: &str) -> Option<std::path::PathBuf> {
    let label = mark.strip_prefix(HELD_DUMP_MARK).filter(|label| !label.is_empty())?;
    Some(folder.join(format!("held-{}.tsv", label.replace(' ', "_"))))
}

/// The GPU totals of [`Counts`] for a mark ([`data::GpuMark`]).
fn gpu_mark(c: &Counts) -> crate::data::GpuMark {
    crate::data::GpuMark {
        passes: c.gpu_passes,
        frame: c.gpu_frame,
        frames: c.gpu_frames,
        span: c.gpu_frame_span,
        parts: c.gpu_frame_parts,
        overflows: c.gpu_part_overflows,
    }
}

/// The GPU time line of `totals` (nanoseconds), with the first timed frame of the run
/// apart when `first` is given (its sum, its span and its parts). The line starts as it did
/// before W635, so its readers (validate_retained.py, the docs scripts) take the same two
/// numbers: "the frame" is the sum of the frame's parts, the GPU time of the frame's
/// encoders' commands without the GPU's waits between the parts; the span from the frame's
/// first stamp to its last, with them, follows.
pub(crate) fn gpu_line(totals: &crate::data::GpuMark, first: Option<(f64, f64, u32)>) -> String {
    let frames = totals.frames.max(1) as f64;
    let ms = |ns: f64| ns / 1e6 / frames;
    let mut line = format!(
        "gpu: {:.3} ms in the passes, {:.3} ms the frame, for each of {} timed frames; the frame from its first stamp to its last {:.3} ms, with the GPU's waits between its {:.2} parts for each frame",
        ms(totals.passes),
        ms(totals.frame),
        totals.frames,
        ms(totals.span),
        totals.parts as f64 / frames
    );
    if totals.overflows != 0 {
        line += &format!(
            " ({} frames with more than {} parts: their last part holds their waits)",
            totals.overflows,
            crate::renderer::TIMING_PARTS
        );
    }
    if let Some((sum, span, parts)) = first {
        let rest = (totals.frames > 1).then(|| (totals.frame - sum) / 1e6 / (totals.frames - 1) as f64);
        line += &format!(
            "; the first timed frame {:.3} ms in {} parts (its span {:.3} ms), the others {}",
            sum / 1e6,
            parts,
            span / 1e6,
            rest.map_or("none".to_string(), |rest| format!("{rest:.3} ms for each"))
        );
    }
    line
}

#[cfg(test)]
mod held_dump_file_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_held_dump_mark_names_its_file_with_spaces_as_underscores() {
        let folder = Path::new("C:/tmp/run-held");
        assert_eq!(
            held_dump_file(folder, "held dump return 2"),
            Some(folder.join("held-return_2.tsv"))
        );
        assert_eq!(held_dump_file(folder, "held dump w3"), Some(folder.join("held-w3.tsv")));
    }

    /// The null: other marks, a mark with no label, and a mark without the space write nothing.
    #[test]
    fn other_marks_ask_for_no_held_dump() {
        let folder = Path::new("C:/tmp/run-held");
        for mark in ["return 2", "replay frame 10", "held dump ", "held dumpx", "held  dump a"] {
            assert_eq!(held_dump_file(folder, mark), None, "{mark}");
        }
    }
}

#[cfg(test)]
mod gpu_line_tests {
    use super::gpu_line;
    use crate::data::GpuMark;

    #[test]
    fn the_gpu_line_starts_as_before_and_gives_the_first_frame_apart() {
        // 30 timed frames: the first 380 ms of sum in 50 parts (its span 390 ms), the 29 others 2 ms each in one part.
        let totals = GpuMark {
            passes: 30.0e6,
            frame: 380.0e6 + 29.0 * 2.0e6,
            frames: 30,
            span: 390.0e6 + 29.0 * 2.0e6,
            parts: 50 + 29,
            overflows: 0,
        };
        let line = gpu_line(&totals, Some((380.0e6, 390.0e6, 50)));
        // The prefix that validate_retained.py and the docs scripts read: X and Y, then the frames.
        assert!(
            line.starts_with("gpu: 1.000 ms in the passes, 14.600 ms the frame, for each of 30 timed frames; "),
            "{line}"
        );
        assert!(line.contains("the frame from its first stamp to its last 14.933 ms, with the GPU's waits between its 2.63 parts for each frame"), "{line}");
        assert!(
            line.ends_with(
                "; the first timed frame 380.000 ms in 50 parts (its span 390.000 ms), the others 2.000 ms for each"
            ),
            "{line}"
        );
        assert!(!line.contains("more than"), "no overflow: {line}");
        // A mark has no first frame; an overflow is named.
        let line = gpu_line(&GpuMark { overflows: 2, ..totals }, None);
        assert!(
            line.contains("(2 frames with more than 256 parts: their last part holds their waits)"),
            "{line}"
        );
        assert!(!line.contains("first timed frame"), "{line}");
        // One timed frame: no others.
        let one = GpuMark {
            passes: 1.0e6,
            frame: 2.0e6,
            frames: 1,
            span: 2.0e6,
            parts: 1,
            overflows: 0,
        };
        assert!(gpu_line(&one, Some((2.0e6, 2.0e6, 1))).ends_with("the others none"));
    }
}
