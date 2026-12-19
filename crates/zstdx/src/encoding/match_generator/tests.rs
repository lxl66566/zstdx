#[cfg(feature = "std")]
use alloc::format;
use alloc::vec::Vec;

#[cfg(feature = "std")]
use super::OptStripFill;
use super::{
    BtDomain, DeepEffort, LdmArming, MatchGeneratorDriver, RowAttempts, ScanDensity, SmallSrcRow,
    deep_narrow_head, ldm_min_window, pack_pos, params::BalancedStore, params_for_row, unpack_pos,
};
use crate::{
    encoding::{Matcher, Sequence, reach_probe::ReachChoice},
    tests::mem_gate::{HeavyMem, heavy_mem},
};

/// The 64 KiB unit both LDM far-class tests duplicate.
const UNIT: usize = 64 * 1024;

/// The dictionary-prefix screen cache must reproduce the stock strided scan
/// exactly for every split of a window into dictionary prefix and payload
/// tail, including windows shorter than the sample counts.
#[test]
fn dictionary_screen_cache_matches_stock_scan() {
    let mut x = 0x9e37_79b9u32;
    let mut next = move || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 24) as u8
    };
    for &dict_len in &[0usize, 1, 17, 1000, 110_000] {
        for &payload_len in &[0usize, 13, 1024, 4096, 70_000] {
            let win_len = dict_len + payload_len;
            for alphabet in [4usize, 30, 256] {
                let mut win = Vec::with_capacity(win_len);
                for i in 0..dict_len {
                    win.push(((i * 7 + 13) % alphabet) as u8 ^ (next() & 3));
                }
                for i in 0..payload_len {
                    win.push((i % alphabet) as u8 ^ (next() & 0x0f));
                }
                let mut prefix128 = [0u64; 4];
                let mut prefix512 = [0u64; 4];
                super::prefix_sample_words(&win, dict_len, 128, &mut prefix128);
                super::prefix_sample_words(&win, dict_len, 512, &mut prefix512);
                assert_eq!(
                    super::small_dense_wide(&win),
                    super::small_dense_wide_with_prefix(&win, dict_len, &prefix128, &prefix512),
                    "dict_len={dict_len} payload_len={payload_len} alphabet={alphabet}"
                );
            }
        }
    }
}

/// The shared prefix fill (the streaming finish tail's strip-fill
/// share) must reproduce the stock per-job strip fill bit for bit: a
/// driver that adopts a snapshot of a shorter prefix fill and
/// continues it, and a builder that continues its own fill, both end
/// with exactly the tables a from-scratch `prefill_job_strip` of the
/// same strip produced.
/// The pooled core's level-down shrink (see `apply_level`'s capacity
/// policy): an owned-window driver that served a far-window row releases
/// the kept window capacity down to the incoming row's declared need, so
/// later small-window frames run in the small buffer a fast-only core
/// holds — the persistent-geometry penalty's lever. A same-row reset
/// never re-homes. Byte-neutrality across the transition is
/// `pooled_st_core_reuse_is_output_neutral`'s cross-level burns.
#[test]
fn level_down_releases_kept_window_capacity() {
    let mut d = MatchGeneratorDriver::new(128 * 1024);
    d.set_input_shape(crate::InputShape {
        len: Some(32 << 20),
        window_log: None,
    });
    d.reset(crate::Level::Best);
    let best_cap = d.win.capacity();
    assert!(
        best_cap >= 2 * (1 << 25) + 128 * 1024,
        "the far-window row keeps its capacity, got {best_cap}"
    );
    d.reset(crate::Level::Fast);
    let fast_need = 2 * d.params.window + 128 * 1024;
    assert_eq!(d.win.capacity(), fast_need, "shrunk to the row's need");
    d.reset(crate::Level::Fast);
    assert_eq!(d.win.capacity(), fast_need, "same-row reset never re-homes");
}

/// The seed-image identity tokens must advance on every writer that can
/// change the window prefix or the gate-probe table: a token match is the
/// restore's only evidence that the live bytes still carry the captured
/// content, so a missed bump would skip a needed copy and leave stale
/// dictionary or probe bytes in the frame.
#[cfg(feature = "std")]
#[test]
fn seed_image_tokens_advance_on_window_and_probe_writers() {
    fn lcg(len: usize, seed: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        let mut x = seed;
        while out.len() < len {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            out.extend_from_slice(&x.to_le_bytes());
        }
        out.truncate(len);
        out
    }
    let dict = lcg(32 * 1024, 0x1234_5678);
    let level = crate::Level::from_zstd(1);
    let shape = crate::InputShape {
        len: Some((dict.len() + 4096) as u64),
        window_log: None,
    };
    let mut d = MatchGeneratorDriver::new(128 * 1024);
    d.set_ldm_mode(crate::LdmMode::Auto);
    d.set_input_shape(shape);
    d.reset(level);
    d.load_dictionary(&dict, [1, 4, 8], level);
    d.canonicalize_for_seed_capture();
    d.seed_fill_dictionary_tree();
    let image = d.capture_seed_image();
    let image_win = image.win.clone();
    let image_probe = image.probe.clone();
    assert!(
        !image_probe.is_empty(),
        "the fixture dictionary must seed the gate probe"
    );
    let restore = |d: &mut MatchGeneratorDriver| {
        d.restore_seed_image(&image);
        assert_eq!(super::window_slice(&d.win, None), &image_win[..]);
        assert_eq!(d.probe, image_probe);
        assert_eq!(d.win_gen, image.win_gen);
        assert_eq!(d.probe_gen, image.probe_gen);
    };
    // reset_frame
    restore(&mut d);
    let tokens = (d.win_gen, d.probe_gen);
    d.reset(level);
    assert_ne!(d.win_gen, tokens.0, "reset must bump win_gen");
    assert_ne!(d.probe_gen, tokens.1, "reset must bump probe_gen");
    // load_dictionary
    restore(&mut d);
    d.reset(level);
    let g = d.win_gen;
    d.load_dictionary(&dict, [1, 4, 8], level);
    assert_ne!(d.win_gen, g, "load_dictionary must bump win_gen");
    assert_ne!(
        d.probe_gen, image.probe_gen,
        "load_dictionary seeds the probe"
    );
    // block_tail compaction
    restore(&mut d);
    let g = d.win_gen;
    let block = alloc::vec![0x5a; 128 * 1024];
    let mut compacted = false;
    for _ in 0..64 {
        let tail = d.block_tail();
        tail[..block.len()].copy_from_slice(&block);
        d.commit_block(block.len());
        if d.win_gen != g {
            compacted = true;
            break;
        }
    }
    assert!(
        compacted,
        "the staged fixture must trigger a compacting block_tail"
    );
    // Window capacity grow and shrink.
    restore(&mut d);
    let g = d.win_gen;
    d.set_input_shape(crate::InputShape {
        len: Some(32 << 20),
        window_log: None,
    });
    d.apply_level(crate::Level::from_zstd(10));
    assert_ne!(d.win_gen, g, "a window capacity grow must bump win_gen");
    let g = d.win_gen;
    d.apply_level(level);
    assert_ne!(d.win_gen, g, "a window capacity shrink must bump win_gen");
    d.set_input_shape(shape);
    // seed_gate_probe
    restore(&mut d);
    let g = d.probe_gen;
    let probe_data = lcg(32 * 1024, 0x9e37_79b9);
    d.seed_gate_probe(&probe_data, false);
    assert_ne!(d.probe_gen, g, "the gate replay must bump probe_gen");
    // skip_if_incompressible
    restore(&mut d);
    let g = d.probe_gen;
    let block = lcg(32 * 1024, 0x55aa_55aa);
    let tail = d.block_tail();
    tail[..block.len()].copy_from_slice(&block);
    d.commit_block(block.len());
    let _ = d.skip_if_incompressible();
    assert_ne!(d.probe_gen, g, "one gate pass must bump probe_gen");
    // restart_shrunk
    restore(&mut d);
    let tokens = (d.win_gen, d.probe_gen);
    d.restart_shrunk(level);
    assert_ne!(d.win_gen, tokens.0, "restart_shrunk must bump win_gen");
    assert_ne!(d.probe_gen, tokens.1, "restart_shrunk must bump probe_gen");
    restore(&mut d);
}

#[cfg(feature = "std")]
#[test]
fn reset_balanced_keeps_the_row_tables_across_frames() {
    let (_, _, wide) = balanced_store_heads();
    let level = crate::Level::from_zstd(9);
    let mut d = MatchGeneratorDriver::new_direct();
    d.set_input_shape(crate::InputShape {
        len: Some(32 << 20),
        window_log: None,
    });
    d.reset_balanced(level, &wide);
    assert!(matches!(d.params.strategy, super::Strategy::Row(_)));
    assert_eq!(d.bal_store, BalancedStore::Row);
    assert_eq!(d.row_attempts, RowAttempts::Light);
    assert!(d.row_attempts_pending.is_none());
    let tables = d.tables.buf().as_ptr();
    let heads = d.row_heads.as_ptr();
    d.reset_balanced(level, &wide);
    assert_eq!(d.tables.buf().as_ptr(), tables, "row tables re-homed");
    assert_eq!(d.row_heads.as_ptr(), heads, "row heads re-homed");
    // An empty sample keeps the stock chain default and drops the row pair.
    d.reset(level);
    assert_eq!(d.bal_store, BalancedStore::Chain);
    assert!(matches!(d.params.strategy, super::Strategy::Chain(_)));
}

#[cfg(feature = "std")]
#[test]
fn strip_snapshot_adopt_is_exact() {
    // Far repeats (a block duplicated megabytes apart) so the LDM
    // split pass and the stride-3 grid both have entries to evolve.
    let mut s = 0x1234_5678_9abc_def0u64;
    let mut rand = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let head: Vec<u8> = (0..512 * 1024).map(|_| (rand() & 0xff) as u8).collect();
    let mut data = head.clone();
    for _ in 0..(1024 * 1024 / 8) {
        data.extend_from_slice(&rand().to_le_bytes());
    }
    data.extend_from_slice(&head);
    while data.len() < 4 * 1024 * 1024 {
        data.extend_from_slice(&head[..data.len().min(1024)]);
    }
    // An unaligned final strip end exercises the tail loop both paths
    // share; the segment boundaries stay grid-aligned (multiples of
    // four) as `build_spf` keeps them.
    data.truncate(data.len() - 5);
    let (seg, med) = (1024 * 1024, 2 * 1024 * 1024);

    let fresh = || {
        let mut d = MatchGeneratorDriver::new_direct();
        d.set_ldm_arming(LdmArming::Job);
        d.reset(crate::Level::Balanced);
        d
    };
    let mut stock = fresh();
    stock.prefill_job_strip(&data, 0);

    let mut builder = fresh();
    builder.prefill_window(&data[..0], 0);
    let mut from = 0u64;
    let mut upto;
    loop {
        let soft = (from + seg as u64).min(med as u64);
        upto = builder
            .strip_fill_segment(&data, 0, from, soft)
            .expect("a freeze lands within each segment's slack");
        from = upto;
        if upto >= med as u64 {
            break;
        }
    }
    let snap = builder.snapshot_strip_fill(upto);
    builder.strip_fill_continue(&data, 0, upto);

    let mut adopted = fresh();
    adopted.adopt_strip_snapshot(&snap, &data, 0);

    assert_eq!(
        stock.tables.buf(),
        adopted.tables.buf(),
        "head grid tables diverge"
    );
    assert_eq!(
        stock.tables.head_len(),
        adopted.tables.head_len(),
        "chain split diverges"
    );
    assert_eq!(
        stock.tables.buf(),
        builder.tables.buf(),
        "builder head grid diverges"
    );
    assert_eq!(
        stock.tables.head_len(),
        builder.tables.head_len(),
        "chain split diverges"
    );
    assert_eq!(
        stock.seed_offset, adopted.seed_offset,
        "seed offset diverges"
    );
    let (s_ldm, a_ldm, b_ldm) = (
        stock.ldm.as_ref().unwrap(),
        adopted.ldm.as_ref().unwrap(),
        builder.ldm.as_ref().unwrap(),
    );
    assert!(
        s_ldm.snapshot().same_as(&a_ldm.snapshot()),
        "adopted LDM diverges"
    );
    assert!(
        s_ldm.snapshot().same_as(&b_ldm.snapshot()),
        "builder LDM diverges"
    );
}

/// The driver's installed split cache serves the base-zero strip prefill
/// with the stock tables and LDM state, stays out of non-zero-base fills,
/// and leaves a pooled driver producing the stock state for the next
/// strip once cleared.
#[cfg(feature = "std")]
#[test]
fn cached_strip_prefill_matches_stock_and_clears() {
    fn lcg(len: usize, seed: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        let mut x = seed;
        while out.len() < len {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            out.extend_from_slice(&x.to_le_bytes());
        }
        out.truncate(len);
        out
    }
    let mut data = lcg(1400 * 1024, 0x1234_5678);
    let tail = data[..64 * 1024].to_vec();
    data.extend_from_slice(&tail);
    let data2 = lcg(900 * 1024, 0x9abc_def0);
    let fresh = || {
        let mut d = MatchGeneratorDriver::new_direct();
        d.set_ldm_arming(LdmArming::Job);
        d.reset(crate::Level::Balanced);
        d
    };
    let assert_same = |got: &MatchGeneratorDriver, want: &MatchGeneratorDriver, ctx: &str| {
        assert_eq!(
            got.tables.buf(),
            want.tables.buf(),
            "row tables diverge: {ctx}"
        );
        assert_eq!(
            got.tables.head_len(),
            want.tables.head_len(),
            "split diverges: {ctx}"
        );
        let got_ldm = got.ldm.as_ref().expect("LDM armed");
        let want_ldm = want.ldm.as_ref().expect("LDM armed");
        assert!(
            got_ldm.snapshot().same_as(&want_ldm.snapshot()),
            "LDM diverges: {ctx}"
        );
    };
    let cache = alloc::sync::Arc::new(crate::encoding::ldm::LdmSplitCache::new(Some(
        data.len() as u64
    )));
    let mut stock = fresh();
    stock.prefill_job_strip(&data, 0);
    let mut cached = fresh();
    cached.set_ldm_split_cache(Some(&cache), 0);
    cached.prefill_job_strip(&data, 0);
    cached.set_ldm_split_cache(None, 0);
    assert_same(&cached, &stock, "base zero");
    let mut stock_based = fresh();
    stock_based.prefill_job_strip(&data, 123);
    let mut cached_based = fresh();
    cached_based.set_ldm_split_cache(Some(&cache), 123);
    cached_based.prefill_job_strip(&data, 123);
    cached_based.set_ldm_split_cache(None, 0);
    assert_same(&cached_based, &stock_based, "non-zero base");
    let mut stock2 = fresh();
    stock2.prefill_job_strip(&data2, 0);
    let mut reused_stock = fresh();
    reused_stock.prefill_job_strip(&data, 0);
    reused_stock.reset(crate::Level::Balanced);
    reused_stock.prefill_job_strip(&data2, 0);
    let mut reused = fresh();
    reused.set_ldm_split_cache(Some(&cache), 0);
    reused.prefill_job_strip(&data, 0);
    reused.set_ldm_split_cache(None, 0);
    reused.reset(crate::Level::Balanced);
    reused.prefill_job_strip(&data2, 0);
    assert_same(&reused, &reused_stock, "pooled reuse after clear");
    assert!(
        reused
            .ldm
            .as_ref()
            .unwrap()
            .snapshot()
            .same_as(&stock2.ldm.as_ref().unwrap().snapshot()),
        "pooled reuse LDM diverges from fresh"
    );
}

/// The cached windowed prefill equals the stock prefill on a pledged
/// capture job: a frame-absolute snapshot shifted into the job's view, the
/// remainder filled from the snapshot freeze point at the view's absolute
/// base, and a cold windowed fill with the view base passed only through
/// the split cache. The job's gate probe and seed offset stay identical.
#[cfg(feature = "std")]
#[test]
fn cached_windowed_prefill_matches_stock_and_clears() {
    fn lcg(len: usize, seed: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        let mut x = seed;
        while out.len() < len {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            out.extend_from_slice(&x.to_le_bytes());
        }
        out.truncate(len);
        out
    }
    let chunk = crate::encoding::ldm::LdmSplitCache::CHUNK;
    let mut frame = lcg(2500 * 1024, 0x571c_0c0d);
    let tail = frame[..96 * 1024].to_vec();
    frame.extend_from_slice(&tail);
    let fresh = || {
        let mut d = MatchGeneratorDriver::new_direct();
        d.set_ldm_arming(LdmArming::JobPrefix);
        d.set_ldm_mode(crate::LdmMode::Enable);
        d.set_input_shape(crate::InputShape {
            len: Some(frame.len() as u64),
            window_log: None,
        });
        d.reset(crate::Level::Balanced);
        assert!(d.ldm.is_some(), "the fixture must arm LDM");
        d
    };
    let cache = alloc::sync::Arc::new(crate::encoding::ldm::LdmSplitCache::new(Some(
        frame.len() as u64
    )));
    let snapshot_at = |snap_fed: usize| {
        let mut builder = fresh();
        builder.prefill_window(&frame[..snap_fed], 0);
        builder.ldm_snapshot(snap_fed as u64)
    };
    let ldm_same = |got: &MatchGeneratorDriver, want: &MatchGeneratorDriver, ctx: &str| {
        assert!(
            got.ldm
                .as_ref()
                .unwrap()
                .snapshot()
                .same_as(&want.ldm.as_ref().unwrap().snapshot()),
            "LDM diverges: {ctx}"
        );
        assert_eq!(got.probe, want.probe, "gate probe diverges: {ctx}");
        assert_eq!(
            got.seed_offset, want.seed_offset,
            "seed offset diverges: {ctx}"
        );
    };
    let snap_feds = [512 * 1024usize, 1024 * 1024, 1500 * 1024];
    let cases = [
        (0usize, 0usize, 1800 * 1024),
        (12_345, 1, (2 * 1024 * 1024) + 77),
        (chunk + 7, 1, 2200 * 1024),
        (chunk - 100, 1, (1500 * 1024) + chunk + 63),
        (chunk, 0, (1024 * 1024) + chunk),
        (1 << 20, 0, (1800 * 1024) + 17),
    ];
    for &(origin, snap_idx, job_end) in &cases {
        assert!(job_end > origin && job_end <= frame.len());
        let view = &frame[origin..job_end];
        let end = (job_end - origin) as u64;
        let snap = snapshot_at(snap_feds[snap_idx]);
        let mut stock = fresh();
        stock.windowed_ldm_prefill(view, 0, end, Some(&snap), origin as u64);
        let mut cached = fresh();
        cached.set_ldm_split_cache(Some(&cache), origin as u64);
        cached.windowed_ldm_prefill(view, 0, end, Some(&snap), origin as u64);
        cached.set_ldm_split_cache(None, 0);
        ldm_same(&cached, &stock, &format!("origin {origin} end {end}"));
    }
    // A snapshot taken below the view base saturates its shifted fed to 0;
    // the cached cold-start continuation still equals the stock one.
    let snap = snapshot_at(512 * 1024);
    let origin = 1024 * 1024usize;
    let view = &frame[origin..];
    let end = view.len() as u64;
    let mut stock = fresh();
    stock.windowed_ldm_prefill(view, 0, end, Some(&snap), origin as u64);
    let mut cached = fresh();
    cached.set_ldm_split_cache(Some(&cache), origin as u64);
    cached.windowed_ldm_prefill(view, 0, end, Some(&snap), origin as u64);
    cached.set_ldm_split_cache(None, 0);
    ldm_same(&cached, &stock, "below-base snapshot");
    // Cold windowed fills carry the view base only through the cache.
    for &(origin, job_end) in &[
        (0usize, (2 << 20) + 19),
        (12_345, (2 << 20) + 12_345),
        (chunk - 7, (2 << 20) + chunk + 5),
    ] {
        let view = &frame[origin..job_end];
        let end = view.len() as u64;
        let mut stock = fresh();
        stock.windowed_ldm_prefill(view, 0, end, None, 0);
        let mut cached = fresh();
        cached.set_ldm_split_cache(Some(&cache), origin as u64);
        cached.windowed_ldm_prefill(view, 0, end, None, 0);
        cached.set_ldm_split_cache(None, 0);
        ldm_same(&cached, &stock, &format!("cold origin {origin} end {end}"));
    }
    // A cleared cache leaves a pooled driver equal to the same reuse on the
    // stock path.
    let first_end = (chunk + 64) as u64;
    let mut reused_stock = fresh();
    reused_stock.windowed_ldm_prefill(&frame[..chunk + 64], 0, first_end, None, 0);
    reused_stock.reset(crate::Level::Balanced);
    reused_stock.windowed_ldm_prefill(&frame[1024..2048], 0, 1024, None, 1024);
    let mut reused = fresh();
    reused.set_ldm_split_cache(Some(&cache), 0);
    reused.windowed_ldm_prefill(&frame[..chunk + 64], 0, first_end, None, 0);
    reused.set_ldm_split_cache(None, 0);
    reused.reset(crate::Level::Balanced);
    reused.windowed_ldm_prefill(&frame[1024..2048], 0, 1024, None, 1024);
    ldm_same(&reused, &reused_stock, "pooled after clear");
}

/// The shared row-strip build fills the snapshot's two fields and nothing
/// else: its consumer is a [`RowSharedStrip`] (the packed row table plus
/// the cycling heads), and each adopter runs its own stock-span LDM
/// ingest, gate replay and seed scan. The grid fill must therefore land the
/// exact tables the shared grid's from-scratch fill lands, while the build
/// leaves the per-job state (the seed offset and the gate probe) untouched.
#[cfg(feature = "std")]
#[test]
fn row_strip_build_fills_the_snapshot_tables_only() {
    // A wide alphabet resolves the storage verdict's row class (see
    // `balanced_store`'s 96-symbol bar).
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let data: Vec<u8> = (0..4 << 20).map(|_| (rand() >> 24) as u8).collect();

    let fresh = || {
        let mut d = MatchGeneratorDriver::new_direct();
        d.set_ldm_arming(LdmArming::Job);
        d.reset(crate::Level::Balanced);
        d.consider_balanced_store(&data[..8192], crate::Level::Balanced);
        assert!(
            matches!(d.params.strategy, super::Strategy::Row(_)),
            "the fixture must resolve the row class"
        );
        d
    };
    let mut stock = fresh();
    stock.row_grid_fill_shared(
        &data,
        0,
        0,
        data.len() - super::HASH_READ,
        super::SHARED_PREFILL_STRIDE,
    );

    let mut build = fresh();
    build.fill_row_strip_shared_build(&data, 0, super::SHARED_PREFILL_STRIDE);

    assert_eq!(
        stock.tables.buf(),
        build.tables.buf(),
        "the build's row grid diverges from a from-scratch fill"
    );
    assert_eq!(
        stock.row_heads, build.row_heads,
        "the build's cycling heads diverge from a from-scratch fill"
    );
    assert_eq!(
        build.seed_offset, 0,
        "the build seeds a state nothing reads"
    );
    assert!(
        build.probe.is_empty() || build.probe.iter().all(|&v| v == 0),
        "the build replays a gate nothing reads"
    );
}

/// The shared build's incremental boundary fill is exact: a snapshot taken
/// at any cut must equal a from-scratch fill of the same prefix, tables
/// and cycling heads. The periodic fixture drives rows past their ring
/// capacity so the heads' cycling is exercised across cuts.
#[cfg(feature = "std")]
#[test]
fn incremental_shared_row_fill_matches_from_scratch_prefixes() {
    let (_, _, wide) = balanced_store_heads();
    let mut data = wide.clone();
    data.extend((0..256 * 1024).map(|i| [0u8, 1, 2, 3][i & 3]));
    let fresh = |frame: &[u8]| {
        let mut d = MatchGeneratorDriver::new_direct();
        d.reset(crate::Level::from_zstd(9));
        d.consider_balanced_store(&wide, crate::Level::from_zstd(9));
        assert!(matches!(d.params.strategy, super::Strategy::Row(_)));
        d.fill_row_strip_shared_build(frame, 0, super::SHARED_PREFILL_STRIDE);
        d
    };
    let mut inc = MatchGeneratorDriver::new_direct();
    inc.reset(crate::Level::from_zstd(9));
    inc.consider_balanced_store(&wide, crate::Level::from_zstd(9));
    let cuts = [64 * 1024, 131_072, 200_001, data.len()];
    let mut prev = 0usize;
    for &cut in &cuts {
        if prev == 0 {
            inc.fill_row_strip_shared_build(&data[..cut], 0, super::SHARED_PREFILL_STRIDE);
        } else {
            inc.fill_row_strip_shared_segment(
                &data[..cut],
                0,
                prev as u64,
                super::SHARED_PREFILL_STRIDE,
            );
        }
        prev = cut;
        let stock = fresh(&data[..cut]);
        assert_eq!(inc.tables.buf(), stock.tables.buf(), "cut {cut} tables");
        assert_eq!(inc.row_heads, stock.row_heads, "cut {cut} heads");
    }
}

/// A job strip's deferred prefill (see [`super::DeferredStrip`]) holds a
/// borrowed span in place of the job's tables: it is pending state on the
/// pooled matcher, and a job whose blocks all gate never flushes it, so the
/// frame's `reset` must drop it. A span that survives the frame would let
/// the next frame's first flush read bytes whose owner is gone.
#[cfg(feature = "std")]
#[test]
fn deferred_job_strip_dies_with_the_frame() {
    // A wide alphabet resolves the storage verdict's row class (see
    // `balanced_store`'s 96-symbol bar).
    let mut s = 0x2545_f491_4f6c_dd1du64;
    let mut rand = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let data: Vec<u8> = (0..4 << 20).map(|_| (rand() >> 24) as u8).collect();
    let mut d = MatchGeneratorDriver::new_direct();
    d.reset(crate::Level::Balanced);
    d.consider_balanced_store(&data[..8192], crate::Level::Balanced);
    assert!(
        matches!(d.params.strategy, super::Strategy::Row(_)),
        "the fixture must resolve the row class"
    );
    d.prefill_job_strip(&data, 0);
    assert!(
        d.deferred_strip.is_some(),
        "a row job strip arms the deferred prefill"
    );
    d.reset(crate::Level::Balanced);
    assert!(
        d.deferred_strip.is_none(),
        "a pending strip must not cross a frame boundary"
    );
}

/// The armed ramp's depth guarantee holds on the prefix-LDM path: a
/// long-distance candidate whose source sits inside the band below the job
/// start must drop at its split (its wholesale emission would be a shallow
/// crossing read), while a twin deep enough below the start still emits.
/// Regression: the wholesale-emission gate used to check only the 4-byte
/// guard, so dll-class far twins leaked band crossings.
#[cfg(feature = "std")]
#[test]
fn ramp_gates_ldm_candidates() {
    // Far twins over the row's stock scan domain (2 MiB at the level-3
    // dfast row), one sourced deep below the job start, one inside the
    // ramp band. The forced 8-MiB window plays the far domain LDM
    // indexes, the Enable switch keeps the scan domain at the stock
    // window (the same split the capture lattice makes). The deep source
    // sits past the strip's head: the fill's floor gate skips the first
    // bytes, so a source hugging position 0 stays unindexed.
    const K: usize = 1024;
    let blob = |seed: u64, len: usize| -> Vec<u8> {
        let mut s = seed;
        (0..len)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                s as u8
            })
            .collect()
    };
    let (job, depth) = (3 * 1024 * K, 1024 * K);
    let deep = blob(0x1234_5678_9abc_def0, 64 * K);
    let banded = blob(0x0fed_cba9_8765_4321, 64 * K);
    let mut data = blob(0x1111_2222_3333_4444, 512 * K);
    data.extend_from_slice(&deep);
    data.extend(blob(0x5555_6666_7777_8888, job - 512 * K - 576 * K));
    data.extend_from_slice(&banded);
    data.extend(blob(0x9999_aaaa_bbbb_cccc, 512 * K));
    data.extend_from_slice(&deep);
    data.extend(blob(0xdddd_eeee_ffff_0000, 2 * 1024 * K - 128 * K));
    data.extend_from_slice(&banded);
    data.extend(blob(0x0f0f_1e1e_2d2d_3c3c, 128 * K));
    assert_eq!(data.len(), job + 2 * 1024 * K + 192 * K);

    let mut driver = MatchGeneratorDriver::new_direct();
    driver.set_ldm_arming(LdmArming::Job);
    driver.set_ldm_mode(crate::LdmMode::Enable);
    driver.set_input_shape(crate::InputShape {
        len: Some(data.len() as u64),
        window_log: Some(23),
    });
    driver.reset(crate::Level::from_zstd(3));
    driver.arm_ramp(job as u64, depth as u64);
    driver.adopt_window(&data, 0);
    driver.prefill_job_strip(&data[..job], 0);
    driver.set_block(job as u64, data.len() as u64);
    let mut pos = job as u64;
    let mut violations = Vec::new();
    let mut far_emitted = 0usize;
    driver.start_matching(|seq| match seq {
        Sequence::Literals { literals } => pos += literals.len() as u64,
        Sequence::Triple {
            literals,
            offset,
            match_len,
        } => {
            pos += literals.len() as u64;
            if offset > 3 {
                let dist = offset as u64 - 3;
                let src = pos.checked_sub(dist).expect("offset inside output");
                if src < job as u64 && job as u64 - src < depth as u64 {
                    violations.push((pos, dist, match_len as u64));
                }
                if dist > (2u64 << 20) {
                    far_emitted += 1;
                }
            }
            pos += match_len as u64;
        },
    });
    assert!(
        violations.is_empty(),
        "shallow band crossings: {violations:?}"
    );
    assert!(
        far_emitted > 0,
        "the deep twin must still emit through the LDM path"
    );
}

#[test]
fn ldm_arming_bars() {
    // The midsize bar arms one step under the row window, for frames and
    // plain jobs alike (R85: a job-only full-window bar disarmed every
    // deep-row job on a [32,64) MiB source, where the declared-length
    // clamp pulls the window below the row's 64 MiB); the prefix-capture
    // arm shares it; the probe's keep parse and the far-dead screen never
    // arm.
    assert_eq!(ldm_min_window(LdmArming::Frame), Some(1 << 25));
    #[cfg(feature = "std")]
    {
        assert_eq!(ldm_min_window(LdmArming::Job), Some(1 << 25));
        assert_eq!(ldm_min_window(LdmArming::JobPrefix), Some(1 << 25));
        assert_eq!(ldm_min_window(LdmArming::FarDead), None);
    }
    assert_eq!(ldm_min_window(LdmArming::ProbeKeep), None);
}

/// The shared prefix walk's adopted arm keeps the gate replay but skips
/// the job-start seed scan: the walk's LDM table already indexes the armed
/// far class. The tiled fixture's boundary word repeats at an 8 KiB period,
/// so the stock windowed prefill installs a seed offset while the adopted
/// arm leaves it unset and both land the same gate probe.
#[cfg(feature = "std")]
#[test]
fn adopted_prefix_skips_the_seed_scan() {
    let motif: Vec<u8> = (0..8192).map(|i| (i * 37 + 11) as u8).collect();
    let data: Vec<u8> = (0..4).flat_map(|_| motif.iter().copied()).collect();
    let fresh = || {
        let mut d = MatchGeneratorDriver::new_direct();
        d.set_ldm_arming(LdmArming::JobPrefix);
        d.set_ldm_mode(crate::LdmMode::Enable);
        d.set_input_shape(crate::InputShape {
            len: Some(data.len() as u64),
            window_log: None,
        });
        d.reset(crate::Level::Fast);
        assert!(d.ldm.is_some(), "the fixture must arm LDM");
        d
    };
    let mut stock = fresh();
    stock.windowed_ldm_prefill(&data, 0, data.len() as u64, None, 0);
    let mut adopted = fresh();
    adopted.windowed_ldm_adopted(&data);
    assert_ne!(stock.seed_offset, 0, "the stock screen seeds the fixture");
    assert_eq!(
        adopted.seed_offset, 0,
        "the adopted arm skips the seed scan"
    );
    assert_eq!(
        adopted.probe, stock.probe,
        "the gate replay still runs on the adopted arm"
    );
}

/// The shared prefix walk's gate gap scan plus merge reproduces
/// `seed_gate_probe`'s whole-window table at every prefix: the forward
/// sample grid and per-slot last-writer-wins order match by construction,
/// including the uniform shortcut's table.
#[cfg(feature = "std")]
#[test]
fn shared_gate_gap_merge_matches_window_replay() {
    let mut acc = MatchGeneratorDriver::new_direct();
    acc.reset(crate::Level::Fastest);
    let block = acc.block_size();
    assert!(block >= 128 * 1024, "the capture block size");
    let mut data = Vec::with_capacity(3 * block);
    let mut state = 0x1234_5678_9abc_def0u64;
    while data.len() < 3 * block {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data.push((state & 0xff) as u8);
    }
    let mut prefix = super::SharedGatePrefix::new();
    let mut replay = MatchGeneratorDriver::new_direct();
    replay.reset(crate::Level::Fastest);
    for (prev, end) in [(0usize, block), (block, 3 * block)] {
        let gap = acc.shared_gate_scan(&data[prev..end]);
        prefix.merge(&gap);
        let mut table = alloc::vec![0u32; 1 << super::GATE_PROBE_LOG];
        prefix.copy_into(&mut table);
        replay.seed_gate_probe(&data[..end], false);
        assert_eq!(table, replay.probe, "prefix end {end}");
    }
    let uniform = alloc::vec![0x5au8; 2 * block];
    let mut uniform_prefix = super::SharedGatePrefix::new();
    let gap = acc.shared_gate_scan(&uniform[..block]);
    uniform_prefix.merge(&gap);
    let gap = acc.shared_gate_scan(&uniform[block..]);
    uniform_prefix.merge(&gap);
    let mut table = alloc::vec![0u32; 1 << super::GATE_PROBE_LOG];
    uniform_prefix.copy_into(&mut table);
    replay.seed_gate_probe(&uniform, true);
    assert_eq!(table, replay.probe, "uniform prefix");
}

/// Installing the walk-accumulated table on an LDM-armed job driver equals
/// the stock windowed gate replay's table and resets the same job-boundary
/// flags.
#[cfg(feature = "std")]
#[test]
fn shared_gate_install_matches_window_replay() {
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut data = Vec::with_capacity(384 * 1024);
    while data.len() < 384 * 1024 {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        data.push((s & 0xff) as u8);
    }
    let fresh = || {
        let mut d = MatchGeneratorDriver::new_direct();
        d.set_ldm_arming(LdmArming::JobPrefix);
        d.set_ldm_mode(crate::LdmMode::Enable);
        d.set_input_shape(crate::InputShape {
            len: Some(data.len() as u64),
            window_log: None,
        });
        d.reset(crate::Level::Fast);
        assert!(d.ldm.is_some(), "the fixture must arm LDM");
        d
    };
    let mut stock = fresh();
    stock.windowed_ldm_prefill(&data, 0, data.len() as u64, None, 0);
    let walk = fresh();
    let block = walk.block_size();
    assert_eq!(data.len() % block, 0);
    let mut prefix = super::SharedGatePrefix::new();
    for chunk in data.chunks_exact(block) {
        let gap = walk.shared_gate_scan(chunk);
        prefix.merge(&gap);
    }
    let mut target = fresh();
    target.windowed_ldm_adopted_shared(&prefix);
    assert_eq!(target.probe, stock.probe, "installed table");
    assert_eq!(
        (
            target.ldm_quiet,
            target.ldm_dead,
            target.ldm_canary,
            target.ldm_deferred
        ),
        (0, false, 0, false),
        "job-boundary gate flags"
    );
}

/// The alphabet gate samples the job's whole fed window, not the committed
/// block alone: a low-alphabet block opening a job whose window carries the
/// wide alphabet keeps LDM armed (the dll400 field lattice's two
/// delta-carrying jobs sample 53 and 68 distinct against 225-240 over their
/// own windows), while a window that is narrow throughout still parks.
#[cfg(feature = "std")]
#[test]
fn alphabet_gate_samples_the_fed_window() {
    let mut s = 0x2468_ace0_1357_9bdfu64;
    let mut rand = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let wide: Vec<u8> = (0..1024 * 1024).map(|_| (rand() & 0xff) as u8).collect();
    let narrow: Vec<u8> = (0..128 * 1024)
        .map(|i| b"abc0123456789xyz"[i % 16])
        .collect();
    let mut mixed = wide.clone();
    mixed.extend_from_slice(&narrow);

    let armed = |data: &[u8], start: usize| {
        let mut driver = MatchGeneratorDriver::new_direct();
        driver.set_ldm_arming(LdmArming::Job);
        driver.set_ldm_mode(crate::LdmMode::Enable);
        driver.reset(crate::Level::from_zstd(3));
        driver.adopt_window(data, 0);
        driver.set_block(start as u64, data.len() as u64);
        driver.start_matching(|_| {});
        driver.ldm.is_some()
    };
    assert!(
        armed(&mixed, wide.len()),
        "a wide window feeding a narrow block must keep LDM armed"
    );
    assert!(!armed(&narrow, 0), "a narrow window parks the state");
}

fn block_label(i: usize) -> Vec<u8> {
    // "block N filler text; " without needing format! in no_std tests
    let mut v = Vec::new();
    v.extend_from_slice(b"block ");
    v.push(b'0' + i as u8);
    v.extend_from_slice(b" filler text; ");
    v
}

/// [`match_and_reconstruct`] at the default block size, recording every
/// emitted sequence's offset.
fn match_and_reconstruct_collecting_offsets(data: &[u8], offsets: &mut Vec<usize>) -> Vec<u8> {
    let mut driver = MatchGeneratorDriver::new(128 * 1024);
    driver.reset(crate::Level::Balanced);
    let mut rep = [1u32, 4, 8];
    let mut reconstructed = Vec::new();
    for block in data.chunks(128 * 1024) {
        driver.block_tail()[..block.len()].copy_from_slice(block);
        driver.commit_block(block.len());
        driver.start_matching(|seq| match seq {
            Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
            Sequence::Triple {
                literals,
                offset,
                match_len,
            } => {
                reconstructed.extend_from_slice(literals);
                offsets.push(offset);
                let actual = crate::decoding::sequence_execution::do_offset_history(
                    offset as u32,
                    literals.len() as u32,
                    &mut rep,
                );
                let start = reconstructed.len() - actual.unwrap().get() as usize;
                for i in 0..match_len {
                    let b = reconstructed[start + i];
                    reconstructed.push(b);
                }
            },
        });
    }
    reconstructed
}

/// Feed `data` through the matcher one block at a time and reconstruct the
/// original from the emitted sequences.
fn match_and_reconstruct(data: &[u8], block_size: usize) -> Vec<u8> {
    let mut driver = MatchGeneratorDriver::new(block_size);
    driver.reset(crate::Level::Fastest);
    // Offset history mirrors the decoder's per-frame scratch.
    let mut rep = [1u32, 4, 8];
    let mut reconstructed = Vec::new();
    for block in data.chunks(block_size) {
        driver.block_tail()[..block.len()].copy_from_slice(block);
        driver.commit_block(block.len());
        driver.start_matching(|seq| match seq {
            Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
            Sequence::Triple {
                literals,
                offset,
                match_len,
            } => {
                reconstructed.extend_from_slice(literals);
                let actual = crate::decoding::sequence_execution::do_offset_history(
                    offset as u32,
                    literals.len() as u32,
                    &mut rep,
                );
                // Matches may overlap their own output (offset < match_len).
                let start = reconstructed.len() - actual.unwrap().get() as usize;
                for i in 0..match_len {
                    let b = reconstructed[start + i];
                    reconstructed.push(b);
                }
            },
        });
    }
    reconstructed
}

#[test]
fn reconstructs_short_runs() {
    let mut data = Vec::new();
    data.extend([0u8; 16]);
    data.extend([1u8, 2, 3, 4, 5, 6]);
    data.extend([1u8, 2, 3, 4, 5, 6]);
    data.extend([0u8; 8]);
    assert_eq!(match_and_reconstruct(&data, 8), data);
    assert_eq!(match_and_reconstruct(&data, 4), data);
}

#[test]
fn reconstructs_tiny_rep_inputs() {
    // Fuzz-found (2026-09-14): an 8-byte input whose rep probe hits at
    // position 1 gives insert_covered a match start past insert_max
    // (win_base + 0 here); the wrapped `end - p` parity peel then
    // hashed 8 bytes past the input. Guarded empty-range now.
    for data in [
        &[0x0fu8; 6][..],
        &[0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x2a, 0xff][..],
        &[0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x2a, 0x90][..],
    ] {
        assert_eq!(&match_and_reconstruct(data, 8)[..], data);
    }
}

#[test]
fn reconstructs_across_blocks() {
    // Matches must reach into previous blocks through the shared window.
    let mut data = Vec::new();
    for i in 0..10 {
        data.extend_from_slice(&[0xa5, 0x5a, 0xc3, 0x3c, 0x99, 0x66, 0xf0, 0x0f]);
        data.extend_from_slice(&block_label(i));
    }
    assert_eq!(match_and_reconstruct(&data, 32), data);
    assert_eq!(match_and_reconstruct(&data, 128 * 1024), data);
}

#[test]
fn reconstructs_random() {
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut data = Vec::with_capacity(300 * 1024);
    while data.len() < 300 * 1024 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data.extend_from_slice(&state.to_le_bytes());
    }
    assert_eq!(match_and_reconstruct(&data, 64 * 1024), data);
}

#[test]
fn reconstructs_after_compaction() {
    // 3 MiB of data with repeats forces window compaction to run.
    let mut data = Vec::with_capacity(3 << 20);
    for i in 0..(3 << 20) / 64 {
        data.push((i % 251) as u8);
        data.extend(&[7u8; 63]);
    }
    assert_eq!(match_and_reconstruct(&data, 128 * 1024), data);
}

/// Parse `data` at `level` with the reach choice pre-declared, collecting
/// every sequence's (literal count, offset, match length) — the residue
/// pin's comparison key.
fn parse_with_choice(
    data: &[u8],
    level: crate::Level,
    choice: ReachChoice,
) -> Vec<(usize, usize, usize)> {
    let mut driver = MatchGeneratorDriver::new(128 * 1024);
    driver.set_input_shape(crate::InputShape {
        len: Some(data.len() as u64),
        window_log: None,
    });
    driver.set_reach_choice(choice);
    driver.reset(level);
    let mut seqs = Vec::new();
    for block in data.chunks(128 * 1024) {
        driver.block_tail()[..block.len()].copy_from_slice(block);
        driver.commit_block(block.len());
        driver.start_matching(|seq| match seq {
            Sequence::Literals { literals } => {
                if !literals.is_empty() {
                    seqs.push((literals.len(), 0, 0));
                }
            },
            Sequence::Triple {
                literals,
                offset,
                match_len,
            } => {
                seqs.push((literals.len(), offset, match_len));
            },
        });
    }
    seqs
}

/// A Shrink reach-probe residue must stay inside the probe's subject
/// row. The choice survives resets by contract (pooled stream cores
/// never re-declare it), and the Best row's tree search domain sits at
/// exactly KEEP_REACH like the subject row's stock reach — so the
/// residue's apply gate must key on the row being a subject, not on the
/// reach value: a leaked Shrink verdict collapsed the btlazy domain
/// from 4 MiB to 4 KiB and made the frame's bytes depend on what the
/// pooled core had compressed before (R63's dump --stream gate, json
/// 32 MiB, -721,873 B).
#[test]
fn shrink_residue_spares_non_subject_rows() {
    // > 2 MiB so the rows' chain reach survives the source clamp at the
    // stock 4 MiB (KEEP_REACH), and structured so matches well beyond
    // SHRINK_REACH exist (records repeated at 100 KiB spacing).
    let mut data = Vec::with_capacity((2 << 20) + (64 << 10));
    let record: Vec<u8> = (0..4096u32)
        .map(|i| (b'0' + (i % 10) as u8, b'a' + (i % 26) as u8))
        .flat_map(|(d, c)| [d, c, b',', b' '])
        .collect();
    while data.len() < 2 << 20 {
        data.extend_from_slice(&record);
        data.extend((0..96 * 1024).map(|i| (i % 251) as u8));
    }
    // The subject row control first: the residue must apply there.
    let keep = parse_with_choice(&data, crate::Level::Balanced, ReachChoice::Keep);
    let shrunk = parse_with_choice(&data, crate::Level::Balanced, ReachChoice::Shrink);
    assert_ne!(keep, shrunk, "subject row must take the shrink verdict");
    assert!(
        keep.iter().any(|&(_, off, _)| off > (1 << 16)),
        "keep control has no match beyond the shrunk domain; test data too weak"
    );
    // The Best row shares the KEEP_REACH value without being a subject:
    // the residue must not move its parse.
    let best_keep = parse_with_choice(&data, crate::Level::Best, ReachChoice::Keep);
    let best_shrunk = parse_with_choice(&data, crate::Level::Best, ReachChoice::Shrink);
    assert_eq!(
        best_keep, best_shrunk,
        "shrink residue leaked into the Best row's tree domain"
    );
}

/// Far repeats beyond the chain reach must ride LDM candidates: two
/// copies of a random block 5 MiB apart inside filler, compressed at
/// the balanced row (window W26, chain reach W22). The parse is only
/// legal if some sequence references the far class.
#[test]
fn ldm_row_covers_beyond_chain_reach() {
    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // dll-shaped: 80 distinct 64 KiB blocks, then a run of far copies
    // (5 MiB back, beyond the row's 4 MiB chain reach) spaced 64 KiB
    // apart — the far class recurs throughout, like shared code in
    // concatenated binaries, instead of one isolated duplicate (which
    // the quiet latch could legitimately miss; see LDM_QUIET).
    let mut data = Vec::with_capacity(6 * 1024 * 1024);
    for _ in 0..80 {
        data.extend((0..UNIT).map(|_| (rand() >> 32) as u8));
    }
    for i in 0..16 {
        let unit: Vec<u8> = data[i * UNIT..(i + 1) * UNIT].to_vec();
        data.extend_from_slice(&unit);
    }
    let mut offsets = Vec::new();
    let reconstructed = match_and_reconstruct_collecting_offsets(&data, &mut offsets);
    assert_eq!(reconstructed, data);
    assert!(
        offsets.iter().any(|&o| o > (1 << 22)),
        "no sequence beyond the chain reach: LDM far class missing"
    );
}

/// dll corpus roundtrips through the balanced row's LDM path, when the
/// generated large-binary corpus is present (gitignored; built by
/// bench/gen_big.sh): dll100 exercises the full W26 reach, dll32 the
/// source-clamped window.
#[test]
#[cfg(feature = "std")]
fn ldm_dll_roundtrip() {
    let _mem = heavy_mem(HeavyMem::Mid);
    for name in ["bench/big/dll100.raw", "bench/big/dll32.raw"] {
        let Ok(raw) = std::fs::read(name) else {
            continue;
        };
        let c = crate::encoding::compress_slice_opts(&raw, crate::Level::Balanced, false);
        let d = crate::bulk::decompress(&c, raw.len()).expect("decode");
        assert_eq!(d, raw, "{name}");
    }
}

/// The btlazy domain verdict's class scan separates the head classes: a
/// narrow sampled alphabet takes Near (the alphabet bar first, so a
/// twin-dense narrow head never reaches the twin scan), a wide head over the
/// compare-volume bar takes DenseCompare (the 2 MiB domain), a wide head
/// whose mid-length twins clear the far-repeat bar keeps Far (the jsonreal
/// class), and a wide head with no repeat mass keeps the sparse wide Dense
/// 4 MiB domain.
#[test]
fn bt_domain_class_separates_head_classes() {
    use super::bt_domain_class;

    let narrow = (0..8 * 1024)
        .map(|i| b'a' + (i % 16) as u8)
        .collect::<Vec<_>>();
    assert_eq!(bt_domain_class(&narrow), BtDomain::Near);

    // Wide and sparse: xorshift bytes carry no twins at any bar, so no
    // repeat mass needs the far reach.
    let mut state = 0x0123_4567_89ab_cdefu64;
    let wide_sparse = (0..128 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        })
        .collect::<Vec<_>>();
    assert_eq!(bt_domain_class(&wide_sparse), BtDomain::Dense);

    // The same wide base with planted 1 KiB twins on the sample grid: the
    // concatenated-binary head class, over the compare-volume bar.
    let mut dense = wide_sparse.clone();
    for k in 0..6u64 {
        let at = (16 * 1024 + k * 8 * 1024) as usize;
        let twin = wide_sparse[at..at + 1024].to_vec();
        let to = at + 4 * 1024 + (k as usize) * 8 * 1024;
        dense[to..to + 1024].copy_from_slice(&twin);
    }
    assert_eq!(bt_domain_class(&dense), BtDomain::DenseCompare);

    // Mid-length twins over the far-repeat bar (the jsonreal class): 64
    // twins of 96 bytes stay under the compare-volume bar and clear the
    // far bar with margin.
    let mut far = wide_sparse.clone();
    for k in 0..64u64 {
        let at = (4 * 1024 + k * 256) as usize;
        let twin = wide_sparse[at..at + 96].to_vec();
        let to = at + 64 * 1024;
        far[to..to + 96].copy_from_slice(&twin);
    }
    assert_eq!(bt_domain_class(&far), BtDomain::Far);

    // Twins under the far-repeat bar only (short key repeats): the 4 MiB
    // domain serves the frame.
    let mut short = wide_sparse.clone();
    for k in 0..64u64 {
        let at = (4 * 1024 + k * 256) as usize;
        let twin = wide_sparse[at..at + 16].to_vec();
        let to = at + 64 * 1024;
        short[to..to + 16].copy_from_slice(&twin);
    }
    assert_eq!(bt_domain_class(&short), BtDomain::Dense);
}

/// The body probe separates the sparse-head duplicated-body fixture from
/// its copy-free control and keeps misaligned copies: the head-only
/// verdict is Dense for both, the fixture promotes to Far, and the
/// control stays Dense with an empty far reading.
#[test]
fn bt_domain_body_probe_separates_sparse_head_duplicated_body() {
    use super::params::{bt_domain_class, bt_domain_class_frame, bt_domain_needs_body};
    use crate::encoding::far_screen::{body_far_reading, sparse_head_body_fixture};

    let _mem = heavy_mem(HeavyMem::Mid);
    let with_copy = sparse_head_body_fixture(true);
    let no_copy = sparse_head_body_fixture(false);
    let head_len = 128 << 10;
    let shape = crate::InputShape {
        len: Some(with_copy.len() as u64),
        window_log: None,
    };
    let frame_class = |frame: &[u8], shape, mode| {
        bt_domain_class_frame(
            &frame[..head_len],
            frame,
            crate::Level::Best,
            shape,
            mode,
            LdmArming::Frame,
        )
    };
    assert_eq!(bt_domain_class(&with_copy[..head_len]), BtDomain::Dense);
    assert_eq!(bt_domain_class(&no_copy[..head_len]), BtDomain::Dense);
    assert_eq!(
        frame_class(&with_copy, shape, crate::LdmMode::Auto),
        BtDomain::Far
    );
    assert_eq!(
        frame_class(&no_copy, shape, crate::LdmMode::Auto),
        BtDomain::Dense
    );
    // The 32 MiB-window class arms the row's own LDM over this head, so
    // the body promotion stands down; an explicit disable removes the arm.
    let wide_shape = crate::InputShape {
        len: Some(32 << 20),
        window_log: None,
    };
    assert!(bt_domain_needs_body(
        &with_copy[..head_len],
        crate::Level::Best,
        shape,
        crate::LdmMode::Auto,
        LdmArming::Frame,
    ));
    assert!(!bt_domain_needs_body(
        &with_copy[..head_len],
        crate::Level::Best,
        wide_shape,
        crate::LdmMode::Auto,
        LdmArming::Frame,
    ));
    assert_eq!(
        frame_class(&with_copy, wide_shape, crate::LdmMode::Auto),
        BtDomain::Dense
    );
    assert_eq!(
        frame_class(&with_copy, wide_shape, crate::LdmMode::Disable),
        BtDomain::Far
    );
    let hit = body_far_reading(&with_copy);
    assert!(
        hit.structured > 0
            && hit.near < hit.anchors
            && hit.far >= 16
            && hit.far * 128 >= hit.anchors,
        "fixture reading: structured {} near {} far {} anchors {}",
        hit.structured,
        hit.near,
        hit.far,
        hit.anchors
    );
    let control = body_far_reading(&no_copy);
    assert_eq!(control.far, 0, "control shares the filler without copies");
}

/// The opt rows' MT strip tree-fill bound keys on the frame head's
/// content-aligned twin density: a tiled head takes the whole ring, a
/// twinless one keeps the stock half reach. Only row 16 pays the head scan
/// — the two bounds coincide on row 17 and the ultra rows keep the full
/// domain — and either verdict resolves to the same fill there.
#[test]
#[cfg(feature = "std")]
fn opt_strip_fill_keys_on_the_head_twin_density() {
    use super::params::params_for_level;

    let mut state = 0x0123_4567_89ab_cdefu64;
    let twinless: Vec<u8> = (0..4 << 20)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        })
        .collect();
    // The duplicate sits inside the screen's twinless-opening reject span,
    // so the verdict reads it the way it reads a tiled frame head.
    let block = &twinless[..256 << 10];
    let tiled: Vec<u8> = block.iter().copied().cycle().take(4 << 20).collect();

    let l16 = crate::Level::from_zstd(16);
    assert_eq!(
        MatchGeneratorDriver::opt_strip_fill(l16, &twinless),
        OptStripFill::HalfReach
    );
    assert_eq!(
        MatchGeneratorDriver::opt_strip_fill(l16, &tiled),
        OptStripFill::Ring
    );
    // Rows whose bounds coincide answer the ring without a scan.
    for lvl in [17, 18, 19, 22] {
        assert_eq!(
            MatchGeneratorDriver::opt_strip_fill(crate::Level::from_zstd(lvl), &twinless),
            OptStripFill::Ring
        );
    }
    // The bounds at the ladder rows: row 16 moves between half its reach
    // and one ring, row 17's strip is two rings wide so both land on the
    // ring, and the ultra rows keep the full reach.
    let tree = |lvl: i32, fill: OptStripFill| {
        MatchGeneratorDriver::opt_tree_strip(&params_for_level(crate::Level::from_zstd(lvl)), fill)
    };
    assert_eq!(tree(16, OptStripFill::Ring), 4 << 20);
    assert_eq!(tree(16, OptStripFill::HalfReach), 2 << 20);
    assert_eq!(tree(17, OptStripFill::Ring), 4 << 20);
    assert_eq!(tree(17, OptStripFill::HalfReach), 4 << 20);
    assert_eq!(tree(18, OptStripFill::HalfReach), 8 << 20);
}

/// The opt rows' reach head-fill span: the strip prefill arms it over the
/// span below the dense tree-fill bound, and the serial LDM feed's
/// armed jobs set both bounds equal so the fill stands down.
#[cfg(feature = "std")]
#[test]
fn opt_reach_head_fill_stands_down_under_the_serial_feed() {
    let mut d = MatchGeneratorDriver::new(128 * 1024);
    d.params = super::params::params_for_level(crate::Level::Opt);
    d.opt_strip_fill = OptStripFill::Ring;
    let strip = alloc::vec![0u8; 8 << 20];
    d.prefill_job_strip(&strip, 0);
    assert_eq!(d.opt_strip_lo, 0);
    assert_eq!(d.opt_strip_base, 4 << 20);
    d.install_ldm_feed(Vec::new());
    d.prefill_job_strip(&strip, 0);
    assert_eq!(d.opt_strip_lo, d.opt_strip_base);
}

/// The opt feed's beyond-reach retain is the consumer's dense tree ring:
/// row 17's strip reaches 8 MiB while its ring holds 4 MiB, so the 4 to
/// 8 MiB near band publishes from the frame-continuous pass; rows whose
/// ring equals their reach keep the strip bar.
#[cfg(feature = "std")]
#[test]
fn opt_ldm_feed_reach_keys_on_the_tree_ring() {
    let shape = crate::InputShape::default();
    let reach = |lvl: i32| {
        MatchGeneratorDriver::opt_ldm_feed_reach(
            crate::Level::from_zstd(lvl),
            shape,
            ReachChoice::Keep,
            BtDomain::Far,
        )
    };
    assert_eq!(reach(16), 4 << 20);
    assert_eq!(reach(17), 4 << 20);
    assert_eq!(reach(18), 8 << 20);
    assert_eq!(reach(19), 8 << 20);
    assert_eq!(
        MatchGeneratorDriver::strip_for_choice(
            crate::Level::from_zstd(17),
            shape,
            ReachChoice::Keep,
            BtDomain::Far,
        ),
        8 << 20,
        "the row-17 strip keeps its 8 MiB search reach"
    );
}

/// The domain class's geometry substitution, pinned at the ladder row:
/// Far keeps the far repeat class's stock ring and reach (the 8 MiB
/// knee), Dense re-keys the row to the stock domain (the pre-domain-verdict
/// 4 MiB geometry), Near shrinks to the
/// probe's reach — and the strip mapping keeps the near class on the
/// default row's strip (the strip carries the LDM's within-job history,
/// so a near frame keeps its pinned MT bytes), while rows outside the
/// btlazy band ignore the class entirely.
#[test]
fn bt_row_domain_geometry_pins_the_ring() {
    use super::params::{LevelParams, Strategy, bt_domain_near};
    use crate::encoding::reach_probe::SHRINK_REACH;

    let shape = crate::InputShape {
        len: None,
        window_log: None,
    };
    let level = crate::Level::from_zstd(13);
    let row = |domain: BtDomain| {
        params_for_row(
            level,
            shape,
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            domain,
            DeepEffort::Stock,
        )
    };
    let knobs = |p: &LevelParams, which: &str| match p.strategy {
        Strategy::BtLazy(k) | Strategy::Opt(k) => k,
        _ => panic!("l{which} must stay a tree row"),
    };
    assert_eq!(knobs(&row(BtDomain::Far), "far").bt_log, 23);
    assert_eq!(row(BtDomain::Far).chain_reach, Some(1 << 23));
    assert_eq!(knobs(&row(BtDomain::Dense), "dense").bt_log, 22);
    assert_eq!(row(BtDomain::Dense).chain_reach, Some(1 << 22));
    assert_eq!(
        knobs(&row(BtDomain::DenseCompare), "dense compare").bt_log,
        21
    );
    assert_eq!(row(BtDomain::DenseCompare).chain_reach, Some(1 << 21));
    assert_eq!(
        knobs(&row(BtDomain::Near), "near").bt_log,
        SHRINK_REACH.trailing_zeros()
    );
    assert_eq!(row(BtDomain::Near).chain_reach, Some(SHRINK_REACH));
    // The strip keeps the default row's span on a near frame, and the
    // dense class re-keys it to the stock domain.
    #[cfg(feature = "std")]
    {
        assert_eq!(
            MatchGeneratorDriver::strip_for_choice(level, shape, ReachChoice::Keep, BtDomain::Near,),
            MatchGeneratorDriver::strip_for_choice(level, shape, ReachChoice::Keep, BtDomain::Far),
        );
        assert_eq!(
            MatchGeneratorDriver::strip_for_choice(
                level,
                shape,
                ReachChoice::Keep,
                BtDomain::Dense,
            ),
            1 << 22,
        );
        assert_eq!(
            MatchGeneratorDriver::strip_for_choice(
                level,
                shape,
                ReachChoice::Keep,
                BtDomain::DenseCompare,
            ),
            1 << 21,
        );
    }
    // The opt row shares the ring knobs without being a domain subject.
    let opt = params_for_row(
        crate::Level::from_zstd(16),
        shape,
        SmallSrcRow::Btlazy,
        RowAttempts::Stock,
        BalancedStore::Chain,
        BtDomain::Dense,
        DeepEffort::Stock,
    );
    assert_eq!(knobs(&opt, "l16").bt_log, 22, "l16 keeps its own ring");
    // The near bar stays the sampled-alphabet bar over the verdict's own
    // sample span, whatever longer head the caller holds.
    let mut long_narrow = Vec::new();
    long_narrow.extend((0..128 * 1024).map(|i| b'a' + i as u8 % 16));
    assert!(bt_domain_near(&long_narrow));
}

/// The mt job's domain pin (`set_bt_domain`) holds the frame's class
/// against the strip-keyed resolution the job's own first matching
/// entry would run: a job whose strip tail samples narrow content
/// must not shrink the domain, because the frame head already decided
/// the class. The far-class control (a plain reset over the same
/// strip-first window) demonstrates what a strip-keyed flip costs —
/// the 6 MiB twin lives inside the Far domain and outside the near
/// domain, and the near flip disarms LDM with it (a shrunk frame
/// abandons the far domain entirely).
#[test]
fn mt_job_bt_domain_pin_spares_the_far_class() {
    let _mem = heavy_mem(HeavyMem::Mid);
    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // The job-shaped window: a narrow 8 KiB strip the first matching
    // entry would sample, then a wide body carrying a 6 MiB twin.
    let mut data = Vec::with_capacity(7 * 1024 * 1024);
    data.extend((0..8 * 1024).map(|i| b'a' + (i % 16) as u8));
    let body = data.len();
    let twin_at = data.len();
    data.extend((0..UNIT).map(|_| (rand() >> 32) as u8));
    data.extend((0..6 * 1024 * 1024 - UNIT).map(|_| (rand() >> 32) as u8));
    let twin = data[twin_at..twin_at + UNIT].to_vec();
    data.extend_from_slice(&twin);
    let end = data.len() as u64;

    let parse = |pinned: Option<BtDomain>| -> Vec<usize> {
        let mut driver = MatchGeneratorDriver::new(0);
        driver.reset(crate::Level::from_zstd(13));
        if let Some(domain) = pinned {
            driver.set_bt_domain(domain, crate::Level::from_zstd(13));
        }
        let mut offsets = Vec::new();
        let mut reconstructed = Vec::new();
        let mut rep = [1u32, 4, 8];
        let mut cursor = body as u64;
        while cursor < end {
            let block_end = (cursor + 128 * 1024).min(end);
            driver.adopt_window(&data[..block_end as usize], 0);
            driver.set_block(cursor, block_end);
            driver.start_matching(|seq| match seq {
                Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
                Sequence::Triple {
                    literals,
                    offset,
                    match_len,
                } => {
                    reconstructed.extend_from_slice(literals);
                    offsets.push(offset);
                    let actual = crate::decoding::sequence_execution::do_offset_history(
                        offset as u32,
                        literals.len() as u32,
                        &mut rep,
                    )
                    .unwrap()
                    .get() as usize;
                    let start = reconstructed.len() - actual;
                    for i in 0..match_len {
                        let b = reconstructed[start + i];
                        reconstructed.push(b);
                    }
                },
            });
            cursor = block_end;
        }
        assert_eq!(reconstructed.len(), data.len() - body);
        offsets
    };

    // The pinned frame class keeps the far twin; the strip-keyed resolve
    // (the unpinned control, the pre-fix job behavior) flips near off the
    // strip bytes and loses the whole [4K, 16M) class.
    let pinned = parse(Some(BtDomain::Far));
    assert!(
        pinned.iter().any(|&o| o > (1 << 22)),
        "the pinned far frame must keep the 6 MiB twin"
    );
    let strip_keyed = parse(None);
    assert!(
        strip_keyed.iter().all(|&o| o <= 4096),
        "the strip-keyed control must shrink to the near domain"
    );
}

/// Far repeats beyond the tree domain must ride LDM candidates on the
/// opt and btlazy2 rows too (wide W26 frame window, tree domain at the
/// stock row window): the same shape as the balanced test above, at
/// Best, Opt and Ultra, with the copies 12 MiB apart — beyond the
/// rows' 4-8 MiB domains.
#[test]
fn ldm_high_rows_cover_beyond_tree_domain() {
    let _mem = heavy_mem(HeavyMem::Mid);
    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut data = Vec::with_capacity(14 * 1024 * 1024);
    for _ in 0..200 {
        data.extend((0..UNIT).map(|_| (rand() >> 32) as u8));
    }
    for i in 0..16 {
        let unit: Vec<u8> = data[i * UNIT..(i + 1) * UNIT].to_vec();
        data.extend_from_slice(&unit);
    }
    for level in [crate::Level::Best, crate::Level::Opt, crate::Level::Ultra] {
        let mut driver = MatchGeneratorDriver::new(128 * 1024);
        driver.reset(level);
        let mut rep = [1u32, 4, 8];
        let mut reconstructed = Vec::new();
        let mut far = false;
        for block in data.chunks(128 * 1024) {
            driver.block_tail()[..block.len()].copy_from_slice(block);
            driver.commit_block(block.len());
            driver.start_matching(|seq| match seq {
                Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
                Sequence::Triple {
                    literals,
                    offset,
                    match_len,
                } => {
                    reconstructed.extend_from_slice(literals);
                    if offset > (1 << 23) {
                        far = true;
                    }
                    let actual = crate::decoding::sequence_execution::do_offset_history(
                        offset as u32,
                        literals.len() as u32,
                        &mut rep,
                    );
                    let start = reconstructed.len() - actual.unwrap().get() as usize;
                    for i in 0..match_len {
                        let b = reconstructed[start + i];
                        reconstructed.push(b);
                    }
                },
            });
        }
        assert_eq!(reconstructed, data, "reconstruct {level:?}");
        assert!(far, "{level:?}: no sequence beyond the tree domain");
    }
}

#[test]
fn opt_levels_reconstruct() {
    let mut data = Vec::with_capacity(700 * 1024);
    let words = [
        &b"the quick brown fox "[..],
        &b"jumps over the lazy dog "[..],
        &b"lorem ipsum dolor sit amet "[..],
        b"\x00\x01\x02\x03 structured noise ",
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    while data.len() < 700 * 1024 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data.extend_from_slice(words[(state as usize) % words.len()]);
    }
    for level in [crate::Level::Best, crate::Level::Opt, crate::Level::Ultra] {
        let mut driver = MatchGeneratorDriver::new(128 * 1024);
        driver.reset(level);
        let mut rep = [1u32, 4, 8];
        let mut reconstructed = Vec::new();
        for block in data.chunks(128 * 1024) {
            driver.block_tail()[..block.len()].copy_from_slice(block);
            driver.commit_block(block.len());
            driver.start_matching(|seq| match seq {
                Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
                Sequence::Triple {
                    literals,
                    offset,
                    match_len,
                } => {
                    reconstructed.extend_from_slice(literals);
                    let actual = crate::decoding::sequence_execution::do_offset_history(
                        offset as u32,
                        literals.len() as u32,
                        &mut rep,
                    );
                    let start = reconstructed.len() - actual.unwrap().get() as usize;
                    for i in 0..match_len {
                        let b = reconstructed[start + i];
                        reconstructed.push(b);
                    }
                },
            });
        }
        assert_eq!(reconstructed, data, "reconstruct {level:?}");
    }
}

#[test]
fn pos_entry_roundtrip_across_cycles() {
    // A live entry always resolves back to its position, even across a
    // 4 GiB cycle boundary; a value numerically above the scan position
    // with no cycle to unwrap into is dead (stale cross-frame entry).
    for abs in [0u64, 1, 7, 0xffff_fffe, 5_000_000_000, 1 << 40] {
        for delta in [1u64, 2, 0x123, 0xffff_f000] {
            let pos = abs + delta;
            assert_eq!(unpack_pos(pack_pos(abs), pos), Some(abs), "{abs}+{delta}");
        }
    }
    // 2^32 - 1 collides with the empty sentinel: one dead position per
    // 4 GiB cycle, by design.
    assert_eq!(unpack_pos(pack_pos(0xffff_ffff), 1 << 40), None);
    assert_eq!(unpack_pos(pack_pos(1000), 10), None);
    assert_eq!(unpack_pos(0, 1 << 40), None);
}

/// Collect one scan's sequence stream as (ll, offset, ml) triples over a
/// borrowed window placed at absolute offset `base`: `hist` bytes of
/// history prefilled, the rest scanned as one block.
fn scan_triples_at_base(
    level: crate::Level,
    data: &[u8],
    hist: usize,
    base: u64,
) -> Vec<(u32, u32, u32)> {
    let mut driver = MatchGeneratorDriver::new_direct();
    driver.reset(level);
    // Window before strip fill, mirroring the real strip flows (the
    // window already sits at or below the strip base when a fill runs —
    // the fill-side epoch roll floors there).
    driver.adopt_window(data, base);
    driver.prefill_window(&data[..hist], base);
    driver.set_block(base + hist as u64, base + data.len() as u64);
    let mut seqs = Vec::new();
    driver.start_matching(|seq| match seq {
        Sequence::Literals { .. } => {},
        Sequence::Triple {
            literals,
            offset,
            match_len,
        } => seqs.push((literals.len() as u32, offset as u32, match_len as u32)),
    });
    seqs
}

/// The coordinate epochs (`fast_shift`; the chain's `head_origin`) must
/// make every table strategy's scan translation-invariant: the same
/// window driven at an absolute base past 2^33 emits the same sequence
/// stream as at base 0. Without the rebase the packed entries truncate at
/// 2^32 and the resolve rejects every hash candidate (the >4-GiB-stream
/// defect), collapsing the base-2^33 run to literal-only output — the
/// payload below keeps every match short and seedless (a mutation every
/// 16 bytes) so only the hash tables can carry it.
#[test]
fn epoch_translational_invariance() {
    // A 512 KiB payload of 64 KiB tiles, each copy mutated every 16
    // bytes: dense short hash matches at one-tile distance, no run long
    // enough for the strip seed (48 bytes) or a repcode chain.
    let mut x = 0x243f_6a88_85a3_08d3u64;
    let mut tile = alloc::vec![0u8; 64 * 1024];
    for b in &mut tile {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    let mut data = Vec::with_capacity(512 * 1024);
    data.extend_from_slice(&tile);
    for t in 1..8 {
        data.extend_from_slice(&tile);
        let start = data.len() - tile.len();
        for i in (0..tile.len()).step_by(16) {
            data[start + i] ^= t + 1;
        }
    }
    let hist = 256 * 1024;
    for level in [
        crate::Level::Fastest,
        crate::Level::Fast,
        crate::Level::Balanced,
    ] {
        let at_zero = scan_triples_at_base(level, &data, hist, 0);
        assert!(
            at_zero.iter().any(|&(_, _, ml)| ml >= 5),
            "{level:?}: the payload must produce real hash matches"
        );
        let at_giant = scan_triples_at_base(level, &data, hist, (1 << 33) + 12345);
        assert_eq!(at_zero, at_giant, "{level:?}: sequence stream at 2^33");
    }
}

/// The chain heads' coordinate epoch ([`MatchGeneratorDriver::chain_epoch_roll`]):
/// a rolled origin is a wrapped negative that resolves floor-relative
/// entries exactly, keeps the empty sentinel beyond reach, and is squared
/// away by `reset` (fresh frame positions would resolve below the negated
/// floor of the ended frame).
#[test]
fn chain_epoch_roll_resolves_floor_relative() {
    let floor = 1u64 << 33;
    let mut driver = MatchGeneratorDriver::new_direct();
    driver.reset(crate::Level::Balanced);
    driver.chain_epoch_roll(floor);
    assert_eq!(driver.head_origin, floor.wrapping_neg());
    // Live entry at `floor + 5`, resolved at `floor + 9`: distance 4
    // through the wrapped-negative origin, exactly as at base 0.
    let entry = super::tables::pack_head(floor + 5, driver.head_origin);
    let q = (floor + 9).wrapping_add(driver.head_origin).wrapping_add(1);
    assert_eq!(q.wrapping_sub(entry as u64), 4);
    // The empty sentinel maps above any window reach (reach here: 8).
    let sentinel = q.wrapping_sub(0);
    assert!(sentinel.wrapping_sub(1) >= 8);
    // A slot holding the scan position's own entry value resolves to
    // distance 0; the admission wraps it to u64::MAX and rejects it (the
    // self-compare class the walk's NonZero-typed admitted distance makes
    // unrepresentable).
    let dist0 = q.wrapping_sub((q as u32) as u64);
    assert_eq!(dist0, 0);
    assert!(dist0.wrapping_sub(1) >= 8);
    // reset clears a rolled epoch; the residue it drops only exists past
    // the roll bar, where it is beyond every reach.
    driver.reset(crate::Level::Balanced);
    assert_eq!(driver.head_origin, 0);
    assert!(driver.tables.buf().iter().all(|&e| e == 0));
}

/// [`fast_epoch_advance`]'s floor choice: the streaming shape (window
/// base tracks the scan) re-anchors at the window base, the borrowed
/// full-input shape (window base stuck at 0) at `pos - FAST_EPOCH_SPAN`,
/// and both stay at or below the scan position.
#[test]
fn fast_epoch_advance_floor_choice() {
    let mut driver = MatchGeneratorDriver::new_direct();
    driver.reset(crate::Level::Fastest);
    driver.fast_shift = 0;
    driver.pos = super::FAST_EPOCH_SPAN + 5;
    driver.win_base = 1 << 20;
    driver.fast_epoch_advance();
    assert_eq!(
        driver.fast_shift,
        1 << 20,
        "streaming floor is the window base"
    );
    driver.pos = (1 << 33) + 7;
    driver.win_base = 0;
    driver.fast_epoch_advance();
    assert_eq!(
        driver.fast_shift,
        (1 << 33) + 7 - super::FAST_EPOCH_SPAN,
        "borrowed floor rides the scan"
    );
    assert!(driver.fast_shift <= driver.pos);
}

/// The seed scan must return exactly the nearest qualifying position a
/// naive byte-wise walk would find, on every path: the AVX-512 block
/// walk (residue classes mod 8, block boundaries, the anchor's trivial
/// self-match), the scalar tail below the last block, and strips too
/// short for the block scheme.
#[test]
fn seed_scan_matches_naive_walk() {
    let naive = |data: &[u8], last: usize| -> Option<usize> {
        let a8 = super::read8(data, last);
        (0..last).rev().find(|&u| {
            super::read8(data, u) == a8
                && super::seed_agrees(data, u, last)
                && super::seed_confirms(data, u, last)
        })
    };
    let check = |data: &[u8]| {
        let last = data.len() - 8;
        let expect = naive(data, last);
        assert_eq!(
            super::seed_scan(data, last, super::read8(data, last)),
            expect,
            "dispatched scan at len {}",
            data.len()
        );
        #[cfg(all(target_arch = "x86_64", feature = "std"))]
        if last >= super::SEED_SCAN_MIN && std::is_x86_feature_detected!("avx512f") {
            assert_eq!(
                // SAFETY: feature detected above; bounds argued at the
                // definition.
                unsafe { super::seed_scan_avx512(data, last, super::read8(data, last)) },
                expect,
                "avx512 scan at len {}",
                data.len()
            );
        }
    };

    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut rng = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // A 56-byte pattern planted as the anchor window `[last-48,
    // last+8)` and, disjoint from it, as the candidate window
    // `[hit-48, hit+8)`; everything else random. The candidate is a
    // confirmed repeat: the u64s behind it at each confirm offset
    // (where it has history) mirror the anchor's. `hit` sweeps the
    // interesting offsets: residue classes mod 8, the block-grid
    // boundaries and the bottom tail (< 64).
    let len = 700;
    let last = len - 8;
    let mut data = alloc::vec![0u8; len];
    for hit in [
        last - 56,
        last - 57,
        last - 63,
        last - 64,
        last - 65,
        last - 72,
        last - 119,
        last - 120,
        last - 128,
        65,
        64,
        63,
        48,
    ] {
        for b in &mut data {
            *b = rng() as u8;
        }
        let pat: Vec<u8> = (0..56).map(|_| rng() as u8).collect();
        data[hit - 48..hit + 8].copy_from_slice(&pat);
        data[last - 48..].copy_from_slice(&pat);
        for t in super::SEED_CONFIRMS {
            if hit >= t {
                let a = super::read8(&data, last - t);
                data[hit - t..hit - t + 8].copy_from_slice(&a.to_le_bytes());
            }
        }
        check(&data);
        assert_eq!(
            super::seed_scan(&data, last, super::read8(&data, last)),
            Some(hit),
            "planted hit {hit}"
        );
    }
    // A candidate below the agree bound never qualifies: the planted
    // anchor window alone must yield no seed.
    for b in &mut data {
        *b = rng() as u8;
    }
    let pat: Vec<u8> = (0..56).map(|_| rng() as u8).collect();
    data[last - 48..].copy_from_slice(&pat);
    check(&data);
    assert_eq!(
        super::seed_scan(&data, last, super::read8(&data, last)),
        None
    );
    // A local block repeat passes the 56-byte window but not the spread
    // confirms; only a confirmed candidate may become the seed, so the
    // nearer unconfirmed plant is skipped for the farther confirmed one
    // — and with no confirmed plant at all there is no seed.
    for far in [Some(last - 300), None] {
        for b in &mut data {
            *b = rng() as u8;
        }
        data[last - 48..].copy_from_slice(&pat);
        data[last - 148..last - 92].copy_from_slice(&pat); // near, unconfirmed
        if let Some(hit) = far {
            data[hit - 48..hit + 8].copy_from_slice(&pat);
            for t in super::SEED_CONFIRMS {
                if hit >= t {
                    let a = super::read8(&data, last - t);
                    data[hit - t..hit - t + 8].copy_from_slice(&a.to_le_bytes());
                }
            }
        }
        check(&data);
        assert_eq!(
            super::seed_scan(&data, last, super::read8(&data, last)),
            far,
            "confirmed candidate {far:?}"
        );
    }
    // All-same bytes: every position trivially matches, nearest wins and
    // the anchor itself is excluded.
    let flat = alloc::vec![0x5Au8; len];
    check(&flat);
    assert_eq!(
        super::seed_scan(&flat, last, super::read8(&flat, last)),
        Some(last - 1)
    );
    // Exact periods across all residue classes mod 8: the scan must find
    // the period (or a multiple) exactly like the naive walk.
    for period in [200, 201, 202, 203, 204, 205, 206, 207, 256, 257] {
        let unit: Vec<u8> = (0..period).map(|_| rng() as u8).collect();
        let mut tiled = alloc::vec![0u8; 0];
        while tiled.len() < len {
            tiled.extend_from_slice(&unit);
        }
        tiled.truncate(len);
        check(&tiled);
    }
    // No repeat at all, at sizes just around the block-scheme minimum.
    for l in [48, 56, 63, 64, 120, 127, 128, 129, 136, len] {
        let mut data = alloc::vec![0u8; l];
        for b in &mut data {
            *b = rng() as u8;
        }
        // A u64-rng strip of this size has no 8-byte recurrence.
        check(&data);
    }
}

/// Stale u32 entries from an earlier frame must die on the domain
/// check: their values share no position domain with the new frame's
/// scan, and the wrap reconstruction must reject the ones numerically
/// above it instead of underflowing into an out-of-bounds window index.
/// Regression for a pooled-driver double-frame compression.
#[test]
fn stale_entries_survive_frame_reset() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut rng = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // Frame 1: > 1 MiB so the tables end holding positions far above
    // frame 2's scan. Frame 2: small and structured, so its probes hit
    // stale slots from the first position on.
    let mut long = Vec::with_capacity(3 << 20);
    while long.len() < 3 << 20 {
        long.extend_from_slice(&rng().to_le_bytes());
        long.extend_from_slice(b"stable filler segment; ");
    }
    let mut small = Vec::new();
    for i in 0..64 {
        small.extend_from_slice(&block_label(i % 7));
        small.push(rng() as u8);
    }
    for level in [
        crate::Level::Fastest,
        crate::Level::Fast,
        crate::Level::Balanced,
    ] {
        let mut driver = MatchGeneratorDriver::new(128 * 1024);
        for data in [&long, &small] {
            driver.reset(level);
            let mut rep = [1u32, 4, 8];
            let mut reconstructed = Vec::new();
            for block in data.chunks(128 * 1024) {
                driver.block_tail()[..block.len()].copy_from_slice(block);
                driver.commit_block(block.len());
                driver.start_matching(|seq| match seq {
                    Sequence::Literals { literals } => {
                        reconstructed.extend_from_slice(literals);
                    },
                    Sequence::Triple {
                        literals,
                        offset,
                        match_len,
                    } => {
                        reconstructed.extend_from_slice(literals);
                        let actual = crate::decoding::sequence_execution::do_offset_history(
                            offset as u32,
                            literals.len() as u32,
                            &mut rep,
                        );
                        let start = reconstructed.len() - actual.unwrap().get() as usize;
                        for i in 0..match_len {
                            let b = reconstructed[start + i];
                            reconstructed.push(b);
                        }
                    },
                });
            }
            assert_eq!(reconstructed, *data, "reconstruct {level:?}");
        }
    }
}

#[test]
fn skip_matching_indexes_for_later_blocks() {
    let mut driver = MatchGeneratorDriver::new(16);
    driver.reset(crate::Level::Fastest);
    let pattern = [3u8, 1, 4, 1, 5, 9, 2, 6];
    driver.block_tail()[..pattern.len()].copy_from_slice(&pattern);
    driver.commit_block(pattern.len());
    driver.skip_matching();
    driver.block_tail()[..pattern.len()].copy_from_slice(&pattern);
    driver.commit_block(pattern.len());
    let mut got_triple = false;
    driver.start_matching(|seq| {
        if let Sequence::Triple { offset, .. } = seq {
            // New-offset wire value: actual offset 8 encodes as 8 + 3.
            assert_eq!(offset, pattern.len() + 3);
            got_triple = true;
        }
    });
    assert!(
        got_triple,
        "second block must match the skipped first block"
    );
}

#[test]
fn gated_block_stays_match_history() {
    // A near-random block big enough for the incompressibility gate must
    // gate; a later duplicate must NOT gate (probe hit) and must match
    // into the gated block — through the catch-up fill for the table
    // strategies, the lazy tree fill for the opt strategies.
    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut rng = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut block = Vec::with_capacity(20_000);
    while block.len() < 20_000 {
        block.extend_from_slice(&rng().to_le_bytes());
    }
    for level in [
        crate::Level::Fastest,
        crate::Level::Fast,
        crate::Level::Balanced,
        crate::Level::Best,
    ] {
        let mut driver = MatchGeneratorDriver::new(128 * 1024);
        driver.reset(level);
        driver.block_tail()[..block.len()].copy_from_slice(&block);
        driver.commit_block(block.len());
        assert!(
            driver.skip_if_incompressible(),
            "first block must gate at {level:?}"
        );
        // The full-window population defers the gated run's LDM fill to the
        // scan below; the mid-size rows and the tree rows keep their own
        // arms (skip or fill).
        assert_eq!(
            driver.ldm_deferred,
            level == crate::Level::Balanced,
            "deferral arm at {level:?}"
        );
        driver.block_tail()[..block.len()].copy_from_slice(&block);
        driver.commit_block(block.len());
        assert!(
            !driver.skip_if_incompressible(),
            "duplicate must stay matchable at {level:?}"
        );
        let mut got_triple = false;
        driver.start_matching(|seq| {
            if let Sequence::Triple {
                offset, match_len, ..
            } = seq
                && !got_triple
            {
                // New-offset wire value: the actual offset is the block
                // length, encoded as len + 3.
                assert_eq!(offset, block.len() + 3, "first match offset at level");
                assert!(match_len > 1000, "duplicate must match wholesale");
                got_triple = true;
            }
        });
        assert!(
            got_triple,
            "duplicate must match the gated block at {level:?}"
        );
        // The parse above is the deferred run's consumer: its LDM fill ran
        // there, over the union span.
        assert!(!driver.ldm_deferred, "a scan flushes the run at {level:?}");
    }
}

#[test]
fn emits_repcode_sequences() {
    // Structured repetition at a fixed distance: the first repeat is found
    // by the hash probe (offset becomes rep[0]), later repeats must be
    // emitted as repcode 1 (wire offset value 1).
    let pattern: &[u8] = &[
        0xa5, 0x5a, 0xc3, 0x3c, 0x99, 0x66, 0xf0, 0x0d, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
        0x88, 0x91, 0x82, 0x73, 0x64,
    ];
    let mut data = Vec::new();
    for i in 0..40 {
        data.extend_from_slice(pattern);
        // Constant-length, varying separators keep one pending literal in
        // front of each repeat and hold the period stable.
        data.push(0xf0 ^ i as u8);
    }
    let mut driver = MatchGeneratorDriver::new(128 * 1024);
    driver.reset(crate::Level::Fastest);
    driver.block_tail()[..data.len()].copy_from_slice(&data);
    driver.commit_block(data.len());
    let mut repcodes = 0usize;
    driver.start_matching(|seq| {
        if let Sequence::Triple { offset, .. } = seq
            && offset <= 3
        {
            repcodes += 1;
        }
    });
    assert!(
        repcodes > 0,
        "repeated structure must produce repcode matches"
    );
    assert_eq!(match_and_reconstruct(&data, 128 * 1024), data);
}

/// The Fastest row's hash probes admit only candidates that clear the accept
/// bar (`ml >= MIN_ML`), so a literal-offset sequence may never be shorter
/// than 6 bytes: a 4-byte candidate compare whose forward run stops at byte
/// five cannot emit. The fixture mixes a repeating tile (hash matches that
/// emit) with records that share the tile's first five bytes and diverge on
/// the sixth, which is the whole reject band; the narrow alphabet keeps the
/// block on the stock (non-small-wide, non-dense) scan.
#[test]
fn fastest_hash_probes_clear_the_accept_bar() {
    const BLOCK: usize = 96 * 1024;
    let tile: &[u8] = &[
        0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x41, 0x42, 0x43, 0x44,
    ];
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut rng = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut data: Vec<u8> = Vec::with_capacity(BLOCK + 64);
    while data.len() + 2 * tile.len() + 9 < BLOCK {
        data.extend_from_slice(tile);
        data.extend_from_slice(tile);
        data.extend_from_slice(&tile[..5]);
        data.push(0x41 + (rng() % 7) as u8);
        for _ in 0..3 {
            data.push(0x41 + (rng() % 8) as u8);
        }
    }
    let mut driver = MatchGeneratorDriver::new(BLOCK + 1024);
    driver.reset(crate::Level::Fastest);
    driver.block_tail()[..data.len()].copy_from_slice(&data);
    driver.commit_block(data.len());
    let mut literal_matches = 0usize;
    let mut shortest = usize::MAX;
    driver.start_matching(|seq| {
        if let Sequence::Triple {
            offset, match_len, ..
        } = seq
            && offset > 3
        {
            literal_matches += 1;
            shortest = shortest.min(match_len);
        }
    });
    assert!(literal_matches > 0, "fixture must emit hash matches");
    assert!(
        shortest >= 6,
        "literal-offset match shorter than the accept bar: {shortest}"
    );
    assert_eq!(match_and_reconstruct(&data, BLOCK + 1024), data);
}
/// below it (`prefill_window` + `adopt_window` + `set_block`) and the
/// repcode gate armed; Ultra's strip-tail statistics seeding must not
/// corrupt the emitted stream or the offset history.
#[test]
fn ultra_job_boundary_reconstructs() {
    let mut data = Vec::with_capacity(300 * 1024);
    let words = [
        &b"the quick brown fox "[..],
        &b"jumps over the lazy dog "[..],
        &b"lorem ipsum dolor sit amet "[..],
        b"\x00\x01\x02\x03 structured noise ",
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    while data.len() < 300 * 1024 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data.extend_from_slice(words[(state as usize) % words.len()]);
    }
    let start = 192 * 1024;
    let run = || {
        let mut driver = MatchGeneratorDriver::new_direct();
        driver.reset(crate::Level::Ultra);
        driver.gate_repcodes();
        driver.prefill_window(&data[..start], 0);
        driver.adopt_window(&data, 0);
        driver.set_block(start as u64, data.len() as u64);
        let mut rep = [1u32, 4, 8];
        let mut reconstructed = data[..start].to_vec();
        driver.start_matching(|seq| match seq {
            Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
            Sequence::Triple {
                literals,
                offset,
                match_len,
            } => {
                reconstructed.extend_from_slice(literals);
                let actual = crate::decoding::sequence_execution::do_offset_history(
                    offset as u32,
                    literals.len() as u32,
                    &mut rep,
                );
                let from = reconstructed.len() - actual.unwrap().get() as usize;
                for i in 0..match_len {
                    let b = reconstructed[from + i];
                    reconstructed.push(b);
                }
            },
        });
        reconstructed
    };
    assert_eq!(run(), data);
    assert_eq!(run(), data, "job parse must be deterministic");
}

/// The cold-start DUBT head (row 9) must roundtrip a frame that spans
/// the head, the handoff's dense re-index, and the chain tail — on a
/// wide alphabet (head runs) and on a small one (the alphabet gate
/// keeps the chain pure) — and stay deterministic.
#[test]
fn dubt_head_roundtrips() {
    let block = 128 * 1024;
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // Wide alphabet: text-like words over > HEAD_SYMS_MIN symbols, with
    // a repeated sentence to give the head real matches.
    let mut wide = Vec::with_capacity(5 << 20);
    let sentence = b"the cold-start head parses this sentence over and over; ";
    while wide.len() < 5 << 20 {
        wide.extend_from_slice(sentence);
        for _ in 0..8 {
            wide.push(b' ' + (rand() % 64) as u8);
        }
    }
    // Narrow alphabet: 16 symbols, above HEAD_MIN_TOTAL so only the
    // alphabet gate can keep the chain pure.
    let narrow: Vec<u8> = (0..5 << 20).map(|_| (rand() & 15) as u8).collect();
    for (data, expect_head) in [(&wide[..], true), (&narrow[..], false)] {
        let run = || {
            let mut driver = MatchGeneratorDriver::new(block);
            driver.reset(crate::Level::from_zstd(9));
            let mut rep = [1u32, 4, 8];
            let mut reconstructed = Vec::new();
            for chunk in data.chunks(block) {
                driver.block_tail()[..chunk.len()].copy_from_slice(chunk);
                driver.commit_block(chunk.len());
                driver.start_matching(|seq| match seq {
                    Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
                    Sequence::Triple {
                        literals,
                        offset,
                        match_len,
                    } => {
                        reconstructed.extend_from_slice(literals);
                        let actual = crate::decoding::sequence_execution::do_offset_history(
                            offset as u32,
                            literals.len() as u32,
                            &mut rep,
                        );
                        let from = reconstructed.len() - actual.unwrap().get() as usize;
                        for i in 0..match_len {
                            let b = reconstructed[from + i];
                            reconstructed.push(b);
                        }
                    },
                });
            }
            (reconstructed, driver.dubt_head)
        };
        let (first, phase) = run();
        assert_eq!(
            first, *data,
            "roundtrip failed (head expected {expect_head})"
        );
        assert_eq!(
            phase,
            if expect_head {
                super::HeadPhase::Done
            } else {
                super::HeadPhase::Off
            },
            "head lifecycle (head expected {expect_head})"
        );
        assert_eq!(run().0, *data, "parse must be deterministic");
    }
}

/// A gated (incompressible) block crossing `HEAD_LIMIT` must still
/// hand the head off to the chain: the handoff rides the first
/// dispatched block past the span, and the head region is
/// dense-indexed before the chain probes.
#[test]
fn dubt_head_hands_off_across_gated_block() {
    let block = 128 * 1024;
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut text = Vec::new();
    let sentence = b"the gated block must not swallow the handoff; ";
    while text.len() < block * 8 {
        text.extend_from_slice(sentence);
        // Wide-alphabet filler so the head's alphabet gate accepts.
        for _ in 0..sentence.len() {
            text.push(b' ' + (rand() % 64) as u8);
        }
    }
    text.truncate(block * 8);
    let mut random_block = Vec::with_capacity(block);
    for _ in 0..block {
        random_block.push((rand() >> 32) as u8);
    }
    let mut data = text.clone();
    data.extend_from_slice(&random_block);
    // The tail repeats the head region: post-handoff chain blocks must
    // find matches reaching back into it.
    data.extend_from_slice(&text);
    data.extend_from_slice(&text);

    let mut driver = MatchGeneratorDriver::new(block);
    driver.reset(crate::Level::from_zstd(9));
    let mut rep = [1u32, 4, 8];
    let mut reconstructed = Vec::new();
    for chunk in data.chunks(block) {
        driver.block_tail()[..chunk.len()].copy_from_slice(chunk);
        driver.commit_block(chunk.len());
        if driver.skip_if_incompressible() {
            assert!(
                reconstructed.len() >= block * 8 && reconstructed.len() < block * 9 + block,
                "only the random block may gate"
            );
            reconstructed.extend_from_slice(chunk);
            continue;
        }
        driver.start_matching(|seq| match seq {
            Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
            Sequence::Triple {
                literals,
                offset,
                match_len,
            } => {
                reconstructed.extend_from_slice(literals);
                let actual = crate::decoding::sequence_execution::do_offset_history(
                    offset as u32,
                    literals.len() as u32,
                    &mut rep,
                );
                let from = reconstructed.len() - actual.unwrap().get() as usize;
                for i in 0..match_len {
                    let b = reconstructed[from + i];
                    reconstructed.push(b);
                }
            },
        });
    }
    assert_eq!(reconstructed, data);
    assert_eq!(driver.dubt_head, super::HeadPhase::Done);
}

#[cfg(feature = "std")]
#[test]
fn gate_probe_empty_strip_on_warm_table() {
    // A pooled matcher whose probe table is warm from a previous job's
    // replay can meet a zero-length strip at a staging/freeze boundary;
    // `is_uniform` reports an empty strip uniform, so the guard
    // must return after the clear — the uniform sample's `read8` cannot
    // touch the empty slice's dangling pointer (found as a flaky
    // stream-mt finish segfault, faulting at address 1).
    let mut d = MatchGeneratorDriver::new_direct();
    d.reset(crate::Level::Balanced);
    let warm: Vec<u8> = (0..32 * 1024).map(|i| (i % 251 * 7) as u8).collect();
    d.prefill_job_strip(&warm, 0);
    assert!(!d.probe.is_empty());
    d.prefill_job_strip(&[], 0);
}

/// The gate probe replay's backward last-writer-wins walk must leave the
/// probe table exactly as the stock forward sample pass would: same sample
/// grid (block segments, per-segment stride, the GATE_MIN_BLOCK skip), same
/// per-slot final tags. The cases cover the early-stop shape (a planted
/// strip whose every sample hashes to a chosen slot, firing `break 'segs`
/// at the walk's 32,768th backward visit), shapes that cannot stop (a
/// random strip below the coupon-collector threshold, and a periodic strip
/// with fewer distinct hashes than slots), the segment-grid edges (exact
/// block multiples, unsampled short tails, boundary-exact remainders),
/// sub-GATE_MIN_BLOCK strips, and a warm table from an earlier replay.
#[test]
fn gate_probe_backward_replay_matches_forward() {
    fn forward(driver: &MatchGeneratorDriver, data: &[u8]) -> Vec<u32> {
        let mut probe = alloc::vec![0u32; 1 << super::GATE_PROBE_LOG];
        let block = driver.block_size();
        let mut off = 0;
        while off < data.len() {
            let seg = (data.len() - off).min(block);
            if seg >= super::GATE_MIN_BLOCK {
                let stride = (seg >> 11) | 1;
                let mut i = off;
                while i + super::HASH_READ <= off + seg {
                    let h = super::read8(data, i).wrapping_mul(super::GATE_HASH_MUL);
                    probe[(h >> (64 - super::GATE_PROBE_LOG)) as usize] = h as u32;
                    i += stride;
                }
            }
            off += seg;
        }
        probe
    }
    let mut driver = MatchGeneratorDriver::new_direct();
    driver.reset(crate::Level::Balanced);
    // Warm the table so the sub-GATE_MIN_BLOCK early return keeps the
    // allocated probe (the pooled-matcher shape the empty-strip guard
    // exists for); the replay clears it on entry, so the forward reference
    // always starts from zeros.
    let warm: Vec<u8> = (0..super::GATE_MIN_BLOCK + 8).map(|i| i as u8).collect();
    driver.seed_gate_probe(&warm, false);
    assert_eq!(driver.probe.len(), 1 << super::GATE_PROBE_LOG);

    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut rng = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let motif: Vec<u8> = (0..97).map(|_| (rng() & 0xff) as u8).collect();
    let block = driver.block_size();
    let mut cases: Vec<Vec<u8>> = Vec::new();
    let mut push = |n: usize, cases: &mut Vec<Vec<u8>>, periodic: bool| {
        let data: Vec<u8> = if periodic {
            (0..n).map(|i| motif[i % 97]).collect()
        } else {
            (0..n).map(|_| (rng() & 0xff) as u8).collect()
        };
        cases.push(data);
    };
    // Segment-grid edges.
    push(block, &mut cases, false);
    push(block + 1, &mut cases, false);
    push(2 * block + super::GATE_MIN_BLOCK, &mut cases, false);
    push(2 * block + super::GATE_MIN_BLOCK - 1, &mut cases, false);
    push(2 * block + 100, &mut cases, false);
    push(super::GATE_MIN_BLOCK, &mut cases, false);
    push(super::GATE_MIN_BLOCK - 1, &mut cases, false);
    // A random 3 MiB strip: ~48K samples decide ~25K of the 32K slots
    // (below the coupon-collector threshold), so no early stop and the
    // bitmap test rides the whole enumeration.
    push(3 * 1024 * 1024, &mut cases, false);
    // A periodic strip: at most 97 distinct sample hashes, so the walk can
    // never decide all slots and must enumerate the whole grid.
    push(2 * 1024 * 1024, &mut cases, true);
    // The warm-table second replay.
    push(block + 700, &mut cases, false);
    for data in &cases {
        driver.seed_gate_probe(data, false);
        assert_eq!(
            driver.probe,
            forward(&driver, data),
            "gate replay table at len {}",
            data.len()
        );
    }

    // The early-stop shape, planted: every sample-grid position (forward
    // order, sample index) carries an 8-byte value whose hash lands in slot
    // sample % 32K. Each value is the wanted hash multiplied by GATE_HASH_MUL's
    // modular inverse, so the planting is exact without brute force. The
    // backward walk then decides the last undecided slot at exactly its
    // 32,768th visit, mid-strip, and the equality above is the stop's
    // exactness pin: the forward reference processes every sample, the
    // walk stops at 32,768, and the tables still agree per slot.
    assert_eq!(
        block,
        128 * 1024,
        "the planted grid keys on the stock block size"
    );
    let slots = 1usize << super::GATE_PROBE_LOG;
    let slot_shift = 64 - super::GATE_PROBE_LOG;
    let stride = (block >> 11) | 1;
    let per_seg = (block - super::HASH_READ) / stride + 1;
    let segs = 20;
    let mut data = alloc::vec![0u8; segs * block];
    // Newton inversion of the odd multiplier, exact mod 2^64.
    let mut inv = 1u64;
    for _ in 0..6 {
        inv = inv.wrapping_mul(2u64.wrapping_sub(super::GATE_HASH_MUL.wrapping_mul(inv)));
    }
    let mut sample = 0usize;
    for seg in 0..segs {
        let off = seg * block;
        let mut cursor = off;
        while cursor + super::HASH_READ <= off + block {
            let slot = sample % slots;
            // Top bits name the slot; the sample-keyed low bits keep the tags
            // distinct per sample ((sample << 20) stays under the slot field:
            // sample < 2^16).
            let hash = ((slot as u64) << slot_shift) | ((sample as u64) << 20) | slot as u64;
            let value = hash.wrapping_mul(inv);
            assert_eq!(
                (value.wrapping_mul(super::GATE_HASH_MUL) >> slot_shift) as usize,
                slot,
                "planted sample {sample} missed its slot"
            );
            data[cursor..cursor + super::HASH_READ].copy_from_slice(&value.to_le_bytes());
            cursor += stride;
            sample += 1;
        }
    }
    // The stop lands at forward sample n - 32K with at least two whole
    // segments of planted samples below it, so the fired break skips real
    // enumerated territory.
    assert!(sample >= slots + 2 * per_seg && (sample - slots) * stride > 2 * block);
    driver.seed_gate_probe(&data, false);
    assert_eq!(
        driver.probe,
        forward(&driver, &data),
        "planted early-stop table"
    );
}

/// The x86-64 `extend_match` runs a hand-written two-copy loop entered
/// through a computed stub (the never-straddle-a-64B-line fix, R32); the
/// portable body is the semantic reference. Differential over planted
/// match/mismatch shapes: a planted equal run with the mismatch placed at
/// every byte offset of the first two u64s (the tzcnt arithmetic),
/// (the byte tail), and `i` flush against the window end.
#[test]
fn extend_match_asm_matches_portable() {
    use super::hash::{extend_match, extend_match_gap, extend_match_portable};
    if cfg!(not(target_arch = "x86_64")) {
        return;
    }
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    // Half random noise, half a repeated 97-byte motif: matches of every
    // length mod 8 appear, ending both in mismatches and at the window end.
    let motif: Vec<u8> = (0..97).map(|_| (rand() & 0xff) as u8).collect();
    let mut win: Vec<u8> = (0..4096).map(|_| (rand() & 0xff) as u8).collect();
    while win.len() < 32 * 1024 {
        win.extend_from_slice(&motif);
    }
    win.truncate(32 * 1024);
    let mut cases: Vec<(usize, usize)> = Vec::new();
    for _ in 0..4000 {
        let i = (rand() as usize) % (win.len() - 8);
        let j = (rand() as usize) % (i + 1);
        cases.push((i, j));
    }
    // Deterministic edges: every mismatch offset inside the first two u64s
    // of a planted repeat, exact-limit pairs, and every short-limit tail
    // length.
    {
        let i = 8192 + 40;
        let j = i - 32;
        for t in 0..32 {
            win[j + t] = win[i + t]; // plant a guaranteed-equal run at (i, j)
        }
        for k in 0..16 {
            win[j + k] ^= 0x80; // mismatch exactly at offset k
            assert_eq!(
                extend_match(&win, i, j),
                extend_match_portable(&win, i, j, win.len() - i),
                "extend_match({i}, {j}) with a planted mismatch at offset {k}"
            );
            win[j + k] ^= 0x80;
        }
    }
    for tail in 0..17 {
        let i = win.len() - tail;
        cases.push((i, 4096));
    }
    for &(i, j) in &cases {
        assert_eq!(
            extend_match(&win, i, j),
            extend_match_portable(&win, i, j, win.len() - i),
            "extend_match({i}, {j})"
        );
    }
    // The gap form must equal the plain form clamped after the fact, at
    // every cap regime: below, at and past the true mismatch, and past the
    // window tail (the cap is floored at the window's own limit).
    for &(i, j) in &cases {
        let full = extend_match(&win, i, j);
        for cap in [
            0,
            1,
            4,
            7,
            8,
            9,
            16,
            full.saturating_sub(1),
            full,
            full + 1,
            win.len() - i + 8,
        ] {
            assert_eq!(
                extend_match_gap(&win, i, j, cap),
                full.min(cap),
                "extend_match_gap({i}, {j}, cap {cap})"
            );
        }
    }
}

/// The dfast probe admission (`candidate_in_window`) folds the strict
/// `idx < ip && idx + max_window >= ip` bounds into one wrapping u64
/// distance compare. It must agree with the strict form on every live
/// index, the ip boundary and the wrapped sentinel/previous-cycle values
/// while `ip + max_window` stays inside u32 (the scan's debug assert).
#[test]
fn candidate_window_matches_strict_bounds() {
    use super::parse_dfast::candidate_in_window;
    let strict = |idx: u32, ip: u32, max_window: u64| {
        let w = max_window as u32;
        idx < ip && idx.wrapping_add(w) >= ip
    };
    let windows = [1u64, 2, 21, 1 << 8, 1 << 16, 1 << 21, (1 << 26) - 1];
    let ips = [1u32, 2, 3, 9, 255, 1024, 1 << 16, 1 << 20, (1 << 31) - 1];
    for &max_window in &windows {
        for &ip in &ips {
            assert!((ip as u64) + max_window < (1 << 32));
            let mut idxs = alloc::vec![
                0,
                1,
                ip.saturating_sub(1),
                ip,
                ip.wrapping_add(1),
                u32::MAX,
                u32::MAX - 1,
                0u32.wrapping_sub(ip),
                0u32.wrapping_sub(ip + 1),
            ];
            for back in [max_window as u32, max_window as u32 + 1] {
                idxs.push(ip.wrapping_sub(back));
            }
            for idx in idxs {
                assert_eq!(
                    candidate_in_window(idx, ip as usize, max_window),
                    strict(idx, ip, max_window),
                    "idx {idx} ip {ip} max_window {max_window}"
                );
            }
            // The empty sentinel (`entry == 0` at `lo = win_base + 1`)
            // resolves past `ip` and must stay rejected.
            let sentinel_idx = 0u32.wrapping_sub(1);
            assert!(!candidate_in_window(sentinel_idx, ip as usize, max_window));
            // A live entry exactly one window back is admitted and one
            // byte farther is not.
            if (ip as u64) > max_window {
                let edge = ip - max_window as u32;
                assert!(candidate_in_window(edge, ip as usize, max_window));
                assert!(!candidate_in_window(edge - 1, ip as usize, max_window));
            }
        }
    }
}

/// [`extend_match_after8`] and [`extend_match_gap_after8`] start the
/// compare after a known-equal 8-byte prefix; the full `extend_match`
/// forms are the semantic reference over planted run lengths, the window
/// tail and every cap regime.
#[test]
fn extend_match_after8_matches_full_lcp() {
    use super::hash::{
        extend_match, extend_match_after8, extend_match_gap, extend_match_gap_after8,
    };
    let mut s = 0x243f_6a88_85a3_08d3u64;
    let mut rand = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let mut win: Vec<u8> = (0..16 * 1024).map(|_| (rand() & 0xff) as u8).collect();
    let check = |win: &[u8], i: usize, j: usize| {
        let full = extend_match(win, i, j);
        assert!(full >= 8, "planted prefix at ({i}, {j})");
        assert_eq!(extend_match_after8(win, i, j), full, "after8({i}, {j})");
        for cap in [
            0,
            1,
            4,
            7,
            8,
            9,
            16,
            full.saturating_sub(1),
            full,
            full + 1,
            win.len() - i + 8,
        ] {
            assert_eq!(
                extend_match_gap(win, i, j, cap),
                full.min(cap),
                "gap({i}, {j}, cap {cap})"
            );
            assert_eq!(
                extend_match_gap_after8(win, i, j, cap),
                full.min(cap),
                "gap_after8({i}, {j}, cap {cap})"
            );
        }
    };
    for len in [
        8usize, 9, 15, 16, 17, 23, 24, 25, 31, 32, 33, 47, 63, 80, 129,
    ] {
        let i = 4096usize;
        let j = 512usize;
        win.copy_within(i..i + len, j);
        if j + len < win.len() {
            win[j + len] = win[i + len] ^ 0x55;
        }
        check(&win, i, j);
    }
    // Window-tail cases: the known prefix reaches the end of the window.
    for tail in [8usize, 9, 16, 24, 33] {
        let end = win.len();
        let i = end - tail;
        let j = 128usize;
        win.copy_within(i..end, j);
        check(&win, i, j);
    }
}

/// `back_extend_len` resolves a short run from one word and continues
/// word-at-a-time past it; the byte loop is the semantic reference. The
/// cases cover a planted mismatch at every offset of the first eight u64
/// pairs, every bound below and around the word, and the window-floor
/// corner where no word reaches behind both positions.
#[test]
fn back_extend_len_matches_byte_loop() {
    use super::hash::back_extend_len;
    let mut s = 0x243f_6a88_85a3_08d3u64;
    let mut rand = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let mut win: Vec<u8> = (0..8192).map(|_| (rand() & 0xff) as u8).collect();
    // Plant an equal run behind a fixed pair so long runs exercise the
    // word continuation, then mismatch every offset in turn.
    let (cand, start) = (2048, 4096);
    win.copy_within(cand..cand + 64, start);
    let mut cases: Vec<(usize, usize, usize)> = Vec::new();
    for k in 0..64 {
        win[cand - 1 - k] ^= 0x40; // mismatch k bytes behind the pair
        for limit in 0..24 {
            cases.push((start, cand, limit));
        }
        win[cand - 1 - k] ^= 0x40;
    }
    for _ in 0..2000 {
        let start = (rand() as usize) % (win.len() - 1) + 1;
        let cand = (rand() as usize) % (start + 1);
        let limit = (rand() as usize) % (cand + 1);
        cases.push((start, cand, limit));
    }
    for &(start, cand, limit) in &cases {
        let mut want = 0;
        while want < limit && win[start - want - 1] == win[cand - want - 1] {
            want += 1;
        }
        assert_eq!(
            back_extend_len(&win, start, cand, limit),
            want,
            "back_extend_len({start}, {cand}, limit {limit})"
        );
    }
}

/// Local synthetic heads for the balanced storage verdict: a narrow
/// structured alphabet (json-class), a wide-but-textual one and a full
/// binary one, all over the verdict's 8 KiB sample span.
fn balanced_store_heads() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    const SPAN: usize = super::params::BALANCED_STORE_HEAD_SPAN;
    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut narrow = Vec::with_capacity(SPAN);
    let words = [
        &b"key:value pair, "[..],
        &b"list[0]=item; "[..],
        &b"{\"id\": 42, "[..],
        &b"true, null, "[..],
    ];
    while narrow.len() < SPAN {
        narrow.extend_from_slice(words[(rand() as usize) % words.len()]);
    }
    // Text-class: every byte value below 80 (the corpus's text heads
    // sample 66-79 distinct), shuffled.
    let textish: Vec<u8> = (0..SPAN)
        .map(|i| ((i.wrapping_mul(2654435761) as u64 ^ rand()) % 80) as u8)
        .collect();
    let wide: Vec<u8> = (0..SPAN).map(|_| (rand() & 0xff) as u8).collect();
    (narrow[..SPAN].to_vec(), textish, wide[..SPAN].to_vec())
}

/// The balanced row's storage verdict: a narrow head keeps the chain row
/// (json 38-39 sampled distinct, skewed 16), a text-class head (66-79) the
/// row twin with the stock attempts budget, a dll-class head (108-213) the
/// row twin with the dieted budget. The cold-start head is behind
/// `BALANCED_ROW_HEAD_COLD_START`, off for both row bands.
#[test]
fn balanced_store_verdict_separates_head_classes() {
    let (narrow, textish, wide) = balanced_store_heads();
    assert_eq!(super::params::balanced_store(&narrow), BalancedStore::Chain);
    assert_eq!(
        super::params::balanced_store(&textish),
        BalancedStore::RowHead
    );
    assert_eq!(super::params::balanced_store(&wide), BalancedStore::Row);
}

/// The verdict's parse-side effect: a wide head at level 9 flips the
/// driver onto the row twin (Strategy::Row at the W24 search domain and
/// the balanced window) before the first block parses, the parse
/// reconstructs, and a narrow head leaves the stock chain row in place.
#[test]
fn balanced_row_substitutes_wide_heads() {
    let (narrow, _textish, wide) = balanced_store_heads();
    // A parseable wide frame: the head sample plus enough repeated
    // content for real matches.
    let mut frame = wide.clone();
    frame.extend_from_slice(&wide);
    frame.extend_from_slice(&wide);
    frame.extend_from_slice(&narrow[..1024]);
    let mut driver = MatchGeneratorDriver::new_direct();
    driver.reset(crate::Level::from_zstd(9));
    driver.consider_balanced_store(&frame, crate::Level::from_zstd(9));
    assert!(matches!(driver.params.strategy, super::Strategy::Row(_)));
    assert_eq!(driver.params.chain_reach, Some(1 << 24));
    assert_eq!(driver.params.window, 1 << 26);
    // The dll class's attempts diet: the wide head resolves Light and the
    // twin takes the reduced budget.
    assert_eq!(driver.row_attempts, RowAttempts::Light);
    assert_eq!(
        driver.params.search_depth,
        super::params::BALANCED_ROW_LIGHT_ATTEMPTS
    );
    driver.adopt_window(&frame, 0);
    driver.set_block(0, frame.len() as u64);
    let mut reconstructed = Vec::new();
    let mut rep = [1u32, 4, 8];
    driver.start_matching(|seq| match seq {
        Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
        Sequence::Triple {
            literals,
            offset,
            match_len,
        } => {
            reconstructed.extend_from_slice(literals);
            let actual = crate::decoding::sequence_execution::do_offset_history(
                offset as u32,
                literals.len() as u32,
                &mut rep,
            );
            let from = reconstructed.len() - actual.unwrap().get() as usize;
            for i in 0..match_len {
                let b = reconstructed[from + i];
                reconstructed.push(b);
            }
        },
    });
    assert_eq!(&reconstructed, &frame, "row parse must reconstruct");

    // The narrow class keeps the stock chain row whatever came before.
    driver.reset(crate::Level::from_zstd(9));
    driver.consider_balanced_store(&narrow, crate::Level::from_zstd(9));
    assert!(matches!(driver.params.strategy, super::Strategy::Chain(_)));
}

/// The row strip fill skips grid positions older than the row reach:
/// the full strip fill and the reach-tailed fill must admit the same
/// candidates and lengths at a job's scan positions. The fixture's strip
/// is longer than the 16 MiB reach, so the fill's floor is nonzero and
/// the full fill carries entries the floored fill omits.
#[cfg(feature = "std")]
#[test]
fn row_strip_floor_preserves_reachable_candidates() {
    use super::{
        ChainHashWidth, HASH_READ, RampGate, WinPos,
        parse_row::{RowHandle, row_hash_at, row_search},
    };

    let (_, _, wide_head) = balanced_store_heads();
    let level = crate::Level::from_zstd(9);
    let strip_len = 18usize << 20;
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut data = Vec::with_capacity(strip_len);
    while data.len() < strip_len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        data.extend_from_slice(&state.to_le_bytes());
    }
    data.truncate(strip_len);
    // The body copies span the whole strip: the early copies sit past the
    // job's 16 MiB reach and the late ones inside it.
    let mut body = Vec::new();
    for off in [0usize, 1 << 20, 3 << 20, 8 << 20, 15 << 20, 17 << 20] {
        body.extend_from_slice(&data[off..off + 512]);
    }
    let mut win = data.clone();
    win.extend_from_slice(&body);

    let fresh = || {
        let mut d = MatchGeneratorDriver::new_direct();
        d.reset(level);
        d.consider_balanced_store(&wide_head, level);
        assert!(matches!(d.params.strategy, super::Strategy::Row(_)));
        d
    };
    let last = data.len() - HASH_READ;
    let mut full = fresh();
    super::clear_table(full.tables.heads_mut());
    full.row_heads.fill(0);
    full.row_grid_fill_at(&data, 0, 0, last);

    let mut floored = fresh();
    let floor = floored.strip_fill_floor(last);
    assert!(floor > 0, "fixture strip must exceed the row reach");
    super::clear_table(floored.tables.heads_mut());
    floored.row_heads.fill(0);
    floored.row_grid_fill_at(&data, 0, floor, last);

    let full_handle = RowHandle::at(
        full.tables.buf_mut().as_mut_ptr(),
        full.row_heads.as_mut_ptr(),
        full.row_heads.len(),
    );
    let floored_handle = RowHandle::at(
        floored.tables.buf_mut().as_mut_ptr(),
        floored.row_heads.as_mut_ptr(),
        floored.row_heads.len(),
    );
    let block_end = win.len() as u64;
    for seg in 0..6 {
        for local in [0usize, 1, 7, 64, 200, 400] {
            let pos_abs = strip_len + seg * 512 + local;
            let hash = row_hash_at(&win, pos_abs, 21, 4, ChainHashWidth::Five);
            let pos = WinPos::new(0, pos_abs as u64);
            let want = row_search::<4, false, true>(
                &win,
                full_handle,
                pos,
                hash,
                block_end,
                8,
                1 << 24,
                RampGate::OFF,
            );
            let got = row_search::<4, false, true>(
                &win,
                floored_handle,
                pos,
                hash,
                block_end,
                8,
                1 << 24,
                RampGate::OFF,
            );
            assert_eq!(
                want, got,
                "search diverged at body segment {seg} local {local}"
            );
        }
    }
}

/// A pooled driver's row-to-chain table transition must rebuild, not keep:
/// the row buffer's tag-packed entries share the chain heads' u32 shape,
/// and kept as heads they steer the walk through byte-verified garbage
/// (caught by the stream dump as a pooled skewed-frame split). The heads
/// families may keep spans among themselves; a row buffer never feeds
/// them.
#[test]
fn row_to_chain_table_transition_rebuilds() {
    let (narrow, _textish, wide) = balanced_store_heads();
    let mut driver = MatchGeneratorDriver::new_direct();
    driver.reset(crate::Level::from_zstd(9));
    driver.consider_balanced_store(&wide, crate::Level::from_zstd(9));
    assert!(matches!(driver.params.strategy, super::Strategy::Row(_)));
    // Row 9's twin and its chain row share the H21 head span: the
    // transition would keep the span if the family check were missing.
    assert_eq!(driver.tables.head_len(), 1 << 21);
    driver.reset(crate::Level::from_zstd(9));
    driver.consider_balanced_store(&narrow, crate::Level::from_zstd(9));
    assert!(matches!(driver.params.strategy, super::Strategy::Chain(_)));
    let (heads, second) = driver.tables.split();
    assert_eq!(heads.len(), 1 << 21);
    assert_eq!(second.len(), 1 << 20);
    assert!(
        heads.iter().all(|&e| e == 0),
        "chain heads must be rebuilt zeroed off a row buffer"
    );
}

/// The dll class's attempts diet resolves per class from the same head
/// sample the storage verdict reads: the bare-row class takes
/// [`RowAttempts::Light`] with the twin's reduced budget, the text-class
/// head keeps the stock budget, and the narrow class keeps the stock chain
/// row and stock state.
#[test]
fn balanced_row_diet_separates_head_classes() {
    let (narrow, textish, wide) = balanced_store_heads();
    let level = crate::Level::from_zstd(9);
    let mut driver = MatchGeneratorDriver::new_direct();

    driver.reset(level);
    driver.consider_balanced_store(&wide, level);
    assert!(matches!(driver.params.strategy, super::Strategy::Row(_)));
    assert_eq!(driver.row_attempts, RowAttempts::Light);
    assert_eq!(
        driver.params.search_depth,
        super::params::BALANCED_ROW_LIGHT_ATTEMPTS
    );

    driver.reset(level);
    driver.consider_balanced_store(&textish, level);
    assert!(matches!(driver.params.strategy, super::Strategy::Row(_)));
    assert_eq!(driver.row_attempts, RowAttempts::Stock);
    assert_eq!(
        driver.params.search_depth, 16,
        "the text class keeps the stock budget"
    );

    driver.reset(level);
    driver.consider_balanced_store(&narrow, level);
    assert!(matches!(driver.params.strategy, super::Strategy::Chain(_)));
    assert_eq!(driver.row_attempts, RowAttempts::Stock);
}

/// The diet's resolved state is per-frame: a later frame starts stock,
/// so a text-class or narrow frame after a dieted dll frame parses on
/// its own verdict, and the stock chain row 9 is immune to a stray
/// Light (the twin's diet applies only inside the storage substitution,
/// never to the plain chain row the narrow class keeps).
#[test]
fn balanced_row_diet_state_is_per_frame() {
    let (narrow, _textish, wide) = balanced_store_heads();
    let level = crate::Level::from_zstd(9);
    let mut driver = MatchGeneratorDriver::new_direct();
    driver.reset(level);
    driver.consider_balanced_store(&wide, level);
    assert_eq!(driver.row_attempts, RowAttempts::Light);
    driver.reset(level);
    assert_eq!(driver.row_attempts, RowAttempts::Stock);
    assert_eq!(driver.bal_store, BalancedStore::Chain);
    driver.consider_balanced_store(&narrow, level);
    assert!(matches!(driver.params.strategy, super::Strategy::Chain(_)));
    assert_eq!(driver.row_attempts, RowAttempts::Stock);
    let shape = crate::InputShape {
        len: Some(32 * 1024 * 1024),
        window_log: None,
    };
    let stock_chain = params_for_row(
        level,
        shape,
        SmallSrcRow::Btlazy,
        RowAttempts::Stock,
        BalancedStore::Chain,
        BtDomain::Far,
        DeepEffort::Stock,
    );
    let light_chain = params_for_row(
        level,
        shape,
        SmallSrcRow::Btlazy,
        RowAttempts::Light,
        BalancedStore::Chain,
        BtDomain::Far,
        DeepEffort::Stock,
    );
    assert_eq!(
        light_chain.search_depth, stock_chain.search_depth,
        "a stray Light must not diet the stock chain row"
    );
    let light_twin = params_for_row(
        level,
        shape,
        SmallSrcRow::Btlazy,
        RowAttempts::Light,
        BalancedStore::Row,
        BtDomain::Far,
        DeepEffort::Stock,
    );
    assert_eq!(
        light_twin.search_depth,
        super::params::BALANCED_ROW_LIGHT_ATTEMPTS
    );
}

/// The pooled slice state cannot inherit another frame's storage verdict:
/// a narrow level-9 frame after a wide one parses on the chain row
/// exactly as it does alone, and the wide frame reproduces its own bytes
/// across repeats (the verdict is per-frame state, cleared at reset).
#[cfg(feature = "std")]
#[test]
fn balanced_store_pooled_reuse_is_output_neutral() {
    use crate::encoding::frame_compressor::compress_slice_shaped_ldm;
    let (narrow_head, _textish, wide_head) = balanced_store_heads();
    let mut wide = wide_head.clone();
    while wide.len() < 8 * 1024 * 1024 + 64 * 1024 {
        wide.extend_from_slice(&wide_head);
        wide.extend_from_slice(&narrow_head[..512]);
    }
    wide.truncate(8 * 1024 * 1024 + 64 * 1024);
    let mut narrow = Vec::with_capacity(wide.len());
    let words = [
        &b"key:value pair, "[..],
        &b"list[0]=item; "[..],
        &b"{\"id\": 42, "[..],
        &b"true, null, "[..],
    ];
    let mut i = 0usize;
    while narrow.len() < wide.len() {
        narrow.extend_from_slice(words[i % words.len()]);
        i += 1;
    }
    narrow.truncate(wide.len());
    let level = crate::Level::from_zstd(9);
    let shape = crate::InputShape::default();
    let enc = |data: &[u8]| {
        compress_slice_shaped_ldm(data, level, false, shape, crate::LdmMode::Auto, None)
    };
    let narrow_alone = enc(&narrow);
    let wide_a = enc(&wide);
    let narrow_after = enc(&narrow);
    let wide_b = enc(&wide);
    assert_eq!(
        narrow_alone, narrow_after,
        "a pooled wide frame's row verdict must not leak into a later narrow frame"
    );
    assert_eq!(
        wide_a, wide_b,
        "the wide frame's bytes are content-deterministic"
    );
    assert_eq!(
        crate::bulk::decompress(&wide_a, 0).unwrap(),
        wide,
        "the substituted frame must roundtrip"
    );
    assert_eq!(
        crate::bulk::decompress(&narrow_alone, 0).unwrap(),
        narrow,
        "the chain frame must roundtrip"
    );
}

/// The deep ladder rows' effort verdict is per-frame state: a narrow-alphabet
/// level-16 frame after a wide one parses on the chain row exactly as it
/// does alone, and the wide frame reproduces its own bytes across repeats
/// (the verdict is cleared at the frame reset, before the level re-applies).
#[cfg(feature = "std")]
#[test]
fn deep_effort_pooled_reuse_is_output_neutral() {
    use crate::encoding::frame_compressor::compress_slice_shaped_ldm;
    const SPAN: usize = 1 << 20;
    let mut state = 0x0bad_c0de_1234_5678u64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let words = [
        &b"abcdefghijklmnop"[..],
        &b"ponmlkjihgfedcba"[..],
        &b"abcabcabcabcabca"[..],
    ];
    let mut narrow = Vec::with_capacity(SPAN);
    while narrow.len() < SPAN {
        narrow.extend_from_slice(words[(rand() as usize) % words.len()]);
    }
    let wide: Vec<u8> = (0..SPAN).map(|_| (rand() & 0xff) as u8).collect();
    let level = crate::Level::from_zstd(16);
    let shape = crate::InputShape::default();
    let enc = |data: &[u8]| {
        compress_slice_shaped_ldm(data, level, false, shape, crate::LdmMode::Auto, None)
    };
    let narrow_alone = enc(&narrow);
    let wide_a = enc(&wide);
    let narrow_after = enc(&narrow);
    let wide_b = enc(&wide);
    assert_eq!(
        narrow_alone, narrow_after,
        "a pooled wide frame's effort verdict must not leak into a later narrow frame"
    );
    assert_eq!(
        wide_a, wide_b,
        "the wide frame's bytes are content-deterministic"
    );
    assert_eq!(
        crate::bulk::decompress(&narrow_alone, 0).unwrap(),
        narrow,
        "the chain frame must roundtrip"
    );
    assert_eq!(
        crate::bulk::decompress(&wide_a, 0).unwrap(),
        wide,
        "the opt frame must roundtrip"
    );
}

/// The row band's attempts verdict (R33): a narrow-alphabet frame head
/// halves the row matcher's candidate budget (json-class heads read
/// 38-39 sampled distinct against the bar of 48), a wide head keeps the
/// stock attempts — the verdict resolves once per frame at the first
/// matching entry, from the head bytes alone, and both classes must
/// reconstruct their input.
#[test]
fn row_attempts_verdict_tracks_head_alphabet() {
    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // A 24-symbol alphabet with repeated words: dense near-repeats (the
    // class the diet targets) and a head sample far under the bar.
    let words = [
        &b"key:value pair, "[..],
        &b"list[0]=item; "[..],
        &b"{\"id\": 42, "[..],
        &b"true, null, "[..],
    ];
    let mut narrow = Vec::with_capacity(256 * 1024);
    while narrow.len() < 256 * 1024 {
        narrow.extend_from_slice(words[(rand() as usize) % words.len()]);
    }
    let wide: Vec<u8> = (0..256 * 1024).map(|_| (rand() & 0xff) as u8).collect();
    for (data, light) in [(&narrow, true), (&wide, false)] {
        let mut driver = MatchGeneratorDriver::new_direct();
        driver.reset(crate::Level::from_zstd(7));
        driver.adopt_window(data, 0);
        driver.set_block(0, data.len() as u64);
        let mut reconstructed = Vec::new();
        let mut rep = [1u32, 4, 8];
        driver.start_matching(|seq| match seq {
            Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
            Sequence::Triple {
                literals,
                offset,
                match_len,
            } => {
                reconstructed.extend_from_slice(literals);
                let actual = crate::decoding::sequence_execution::do_offset_history(
                    offset as u32,
                    literals.len() as u32,
                    &mut rep,
                );
                let from = reconstructed.len() - actual.unwrap().get() as usize;
                for i in 0..match_len {
                    let b = reconstructed[from + i];
                    reconstructed.push(b);
                }
            },
        });
        assert_eq!(&reconstructed, data, "row parse must reconstruct");
        // Row 7's Light budget (2/3/5/8 at rows 5-8): 5 against the
        // stock 16.
        assert_eq!(
            driver.params.search_depth,
            if light {
                5
            } else {
                16
            },
            "attempts verdict for a {} head",
            if light {
                "narrow"
            } else {
                "wide"
            }
        );
    }
}

/// The attempts verdict's head-log component (see `row_light_head_steps`):
/// the Light class drops two logs at rows 5-8 and keeps its stock log on
/// the other rows, the wide head keeps the stock log everywhere, and a
/// dictionary frame stands the verdict down (its strip head is dictionary
/// content).
#[test]
fn row_light_head_log_separates_head_classes() {
    let shape = crate::InputShape {
        len: Some(32 * 1024 * 1024),
        window_log: None,
    };
    for level in 1..=22i32 {
        let log = |attempts: RowAttempts| {
            params_for_row(
                crate::Level::from_zstd(level),
                shape,
                SmallSrcRow::Stock,
                attempts,
                BalancedStore::Chain,
                BtDomain::Far,
                DeepEffort::Stock,
            )
            .hash_log
        };
        let stock = log(RowAttempts::Stock);
        assert_eq!(
            log(RowAttempts::Light),
            if matches!(level, 5..=8) {
                stock - 2
            } else {
                stock
            },
            "l{level}: the Light class's head log"
        );
    }
    let (narrow, _textish, wide) = balanced_store_heads();
    let level = crate::Level::from_zstd(5);
    let mut driver = MatchGeneratorDriver::new_direct();
    driver.reset(level);
    assert!(matches!(driver.params.strategy, super::Strategy::Row(_)));
    let stock = driver.params.hash_log;
    driver.consider_row_attempts(&narrow, level);
    assert_eq!(driver.row_attempts, RowAttempts::Light);
    assert_eq!(
        driver.params.hash_log,
        stock - 2,
        "the narrow strip head takes the smaller table"
    );
    driver.reset(level);
    driver.consider_row_attempts(&wide, level);
    assert_eq!(driver.row_attempts, RowAttempts::Stock);
    assert_eq!(
        driver.params.hash_log, stock,
        "the wide strip head keeps the stock table"
    );
    driver.reset(level);
    driver.load_dictionary(&narrow, [1, 4, 8], level);
    driver.consider_row_attempts(&narrow, level);
    assert_eq!(driver.row_attempts, RowAttempts::Stock);
    assert_eq!(driver.params.hash_log, stock);
}

/// The head-log component is per-frame state: the next frame's reset
/// restores the verdict and the stock row log, so a pooled driver cannot
/// inherit a dieted table from the frame before it.
#[test]
fn row_light_head_log_is_per_frame() {
    let (narrow, _textish, wide) = balanced_store_heads();
    let level = crate::Level::from_zstd(6);
    let mut driver = MatchGeneratorDriver::new_direct();
    driver.reset(level);
    let stock = driver.params.hash_log;
    driver.consider_row_attempts(&narrow, level);
    assert_eq!(driver.row_attempts, RowAttempts::Light);
    assert_eq!(driver.params.hash_log, stock - 2);
    driver.reset(level);
    assert_eq!(driver.row_attempts, RowAttempts::Stock);
    assert_eq!(
        driver.params.hash_log, stock,
        "the next frame starts on the stock table"
    );
    driver.consider_row_attempts(&wide, level);
    assert_eq!(driver.row_attempts, RowAttempts::Stock);
    assert_eq!(driver.params.hash_log, stock);
}

/// The deep ladder rows' effort verdict (levels 16-22): a narrow-alphabet
/// frame head runs the balanced tier's chain row, a wide head keeps the
/// level's opt row. The bar separates the corpus's skewed class (16 sampled
/// distinct) from its nearest shape the deep rows win on (json, 39); the
/// verdict resolves once per frame at the first matching entry, and both
/// classes must reconstruct their input.
#[test]
fn deep_effort_verdict_takes_the_chain_row() {
    // One block and one byte past the small-src band: the emit's match
    // cap (131,074) bounds a single-block parse, and the deep verdict owns
    // frames above 128 KiB only.
    const DEEP_SPAN: usize = 128 * 1024 + 1;
    let mut state = 0x2468_ace0_1357_9bdfu64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // A 16-symbol alphabet with repeated words: the skewed class, where
    // every tree candidate's run count reaches the block end and the opt
    // parse's per-position visit buys nothing.
    let narrow_words = [
        &b"abcdefghijklmnop"[..],
        &b"ponmlkjihgfedcba"[..],
        &b"abcabcabcabcabca"[..],
        &b"lmnolmnolmnolmno"[..],
    ];
    let mut narrow = Vec::with_capacity(DEEP_SPAN);
    while narrow.len() < DEEP_SPAN {
        narrow.extend_from_slice(narrow_words[(rand() as usize) % narrow_words.len()]);
    }
    // The json class sits just above the bar and must keep its row; the
    // wide class sits at the top of the alphabet. Both stay periodic so the
    // parse's literal runs stay inside the format.
    let json_words = [
        &b"{\"id\": 42, \"ok\": true}; "[..],
        &b"[1, 2, 3], \"k\": null;  "[..],
        &b"\"name\": \"abcdef\", n=7 "[..],
        &b"{a: 0x9f, b: 13};       "[..],
    ];
    let mut json_class = Vec::with_capacity(DEEP_SPAN);
    while json_class.len() < DEEP_SPAN {
        json_class.extend_from_slice(json_words[(rand() as usize) % json_words.len()]);
    }
    let wide: Vec<u8> = (0..DEEP_SPAN).map(|i| (i * 97 % 256) as u8).collect();
    assert!(deep_narrow_head(&narrow), "16 sampled symbols take the row");
    assert!(
        !deep_narrow_head(&json_class),
        "39 sampled symbols keep theirs"
    );
    assert!(!deep_narrow_head(&wide), "255 sampled symbols keep theirs");

    // The pure query never resolves a verdict: headers and strip geometry
    // keep the level's own row.
    let shape = crate::InputShape {
        len: Some(narrow.len() as u64),
        window_log: None,
    };
    assert!(matches!(
        super::params_for(crate::Level::from_zstd(16), shape).strategy,
        super::Strategy::Opt(_)
    ));
    // The unknown-length shape carries row 9's own geometry: H21, C20, a
    // 4 MiB walk domain and the chain row's 5-byte accept bar.
    let unknown = crate::InputShape {
        len: None,
        window_log: None,
    };
    for lvl in 16..=22i32 {
        let level = crate::Level::from_zstd(lvl);
        let row = |shape: crate::InputShape, deep: DeepEffort| {
            params_for_row(
                level,
                shape,
                SmallSrcRow::Btlazy,
                RowAttempts::Stock,
                BalancedStore::Chain,
                BtDomain::Far,
                deep,
            )
        };
        let cheap = row(unknown, DeepEffort::Narrow);
        assert!(
            matches!(cheap.strategy, super::Strategy::Chain(20)),
            "l{lvl}: the narrow arm is the balanced tier's chain row"
        );
        assert_eq!(cheap.hash_log, 21, "l{lvl}: row 9's head table");
        assert_eq!(cheap.chain_reach, Some(1 << 22), "l{lvl}: 4 MiB domain");
        assert_eq!(cheap.min_match, 5, "l{lvl}: the chain row's accept bar");
        assert!(
            matches!(
                row(unknown, DeepEffort::Stock).strategy,
                super::Strategy::Opt(_)
            ),
            "l{lvl}: the stock verdict keeps the opt row"
        );
    }
    // Levels outside the deep band are verdict-invariant.
    let shallow = params_for_row(
        crate::Level::from_zstd(15),
        unknown,
        SmallSrcRow::Btlazy,
        RowAttempts::Stock,
        BalancedStore::Chain,
        BtDomain::Far,
        DeepEffort::Narrow,
    );
    assert!(matches!(shallow.strategy, super::Strategy::BtLazy(_)));

    for (data, cheap) in [(&narrow, true), (&json_class, false), (&wide, false)] {
        let mut driver = MatchGeneratorDriver::new_direct();
        driver.reset(crate::Level::from_zstd(16));
        driver.adopt_window(data, 0);
        driver.set_block(0, data.len() as u64);
        let mut reconstructed = Vec::new();
        let mut rep = [1u32, 4, 8];
        driver.start_matching(|seq| match seq {
            Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
            Sequence::Triple {
                literals,
                offset,
                match_len,
            } => {
                reconstructed.extend_from_slice(literals);
                let actual = crate::decoding::sequence_execution::do_offset_history(
                    offset as u32,
                    literals.len() as u32,
                    &mut rep,
                );
                let from = reconstructed.len() - actual.unwrap().get() as usize;
                for i in 0..match_len {
                    let b = reconstructed[from + i];
                    reconstructed.push(b);
                }
            },
        });
        assert_eq!(&reconstructed, data, "l16 parse must reconstruct");
        assert!(
            matches!(driver.params.strategy, super::Strategy::Chain(_)) == cheap,
            "effort verdict for a {} head",
            if cheap {
                "narrow"
            } else {
                "wide"
            }
        );
    }
}

/// The dense scan body runs a smaller table geometry than its row
/// ([`DENSE_HASH_LOG`]) behind the same covered-symbol bar that arms its
/// other levers: a narrow-alphabet block flow must gate Dense and
/// reconstruct through the geometry, while a wide alphabet of the same
/// shape stays Plain (every non-json-class frame's bytes are the plain
/// body's).
#[test]
fn dense_geometry_rides_the_covered_bar() {
    let mut state = 0x0123_4567_89ab_cdefu64;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // A 17-symbol alphabet with repeated words: dense near-repeats whose
    // fed-back literal table stays far under the bar of 32.
    let words = [
        &b"abcdef ghijkl "[..],
        &b"mnopab cdefgh "[..],
        &b"ijklmn opabcd "[..],
        &b"ghijkl mnopab "[..],
    ];
    let mut narrow = Vec::with_capacity(256 * 1024);
    while narrow.len() < 256 * 1024 {
        narrow.extend_from_slice(words[(rand() as usize) % words.len()]);
    }
    // The frame's per-block feedback: code lengths over the payload's own
    // alphabet (uncovered symbols map to the 11-bit cap inside
    // `note_literal_costs`).
    let mut lens = [0u8; 256];
    for &b in &narrow {
        lens[b as usize] = 4;
    }
    let wide: Vec<u8> = (0..256 * 1024).map(|_| (rand() & 0xff) as u8).collect();
    let mut wide_lens = [0u8; 256];
    for &b in &wide {
        wide_lens[b as usize] = 5;
    }
    for (data, lens, dense) in [(&narrow, &lens, true), (&wide, &wide_lens, false)] {
        let mut driver = MatchGeneratorDriver::new(128 * 1024);
        driver.reset(crate::Level::Fastest);
        let mut rep = [1u32, 4, 8];
        let mut reconstructed = Vec::new();
        let mut gated = None;
        for (i, block) in data.chunks(128 * 1024).enumerate() {
            if i > 0 {
                // Block i's instantiation was decided from block i-1's
                // parse plus this fed-back table.
                driver.note_literal_costs(lens);
                gated = Some(driver.scan_density);
            }
            driver.block_tail()[..block.len()].copy_from_slice(block);
            driver.commit_block(block.len());
            driver.start_matching(|seq| match seq {
                Sequence::Literals { literals } => reconstructed.extend_from_slice(literals),
                Sequence::Triple {
                    literals,
                    offset,
                    match_len,
                } => {
                    reconstructed.extend_from_slice(literals);
                    let actual = crate::decoding::sequence_execution::do_offset_history(
                        offset as u32,
                        literals.len() as u32,
                        &mut rep,
                    );
                    let start = reconstructed.len() - actual.unwrap().get() as usize;
                    for j in 0..match_len {
                        let b = reconstructed[start + j];
                        reconstructed.push(b);
                    }
                },
            });
        }
        assert_eq!(&reconstructed, data, "parse must reconstruct");
        assert_eq!(
            gated == Some(ScanDensity::Dense),
            dense,
            "covered-symbol verdict for a {} alphabet",
            if dense {
                "narrow"
            } else {
                "wide"
            },
        );
    }
}

/// The R50 span key (payload + dict, `shape.len`; unknown keyed by the
/// dict's own size like libzstd's `dictSize + 499` wrap) rules every
/// dict-row knob: the <= 16 KiB small-payload row swap must not re-arm
/// the width-4 semantics once the span passes the 256 KiB ceiling, and an
/// unknown span with a dict past the ceiling stays stock too (libzstd's
/// rSize key runs its large table there whatever the payload alone).
#[test]
fn dict_row_span_key_rules_the_small_payload_swap() {
    let level = crate::Level::from_zstd(5);
    let load = |dict: &[u8], len: Option<u64>| {
        let mut driver = MatchGeneratorDriver::new_direct();
        driver.set_input_shape(crate::InputShape {
            len,
            window_log: None,
        });
        driver.reset(level);
        driver.load_dictionary(dict, [1, 4, 8], level);
        driver
    };
    // Armed regression: a small span keeps the small-table row with the
    // width-4 semantics on.
    let small: Vec<u8> = (0..16 * 1024u32).map(|i| (i % 251) as u8).collect();
    let armed = load(&small, Some(small.len() as u64 + 4 * 1024));
    assert!(armed.dict_row, "a 20 KiB span arms the dict row");
    assert_eq!(armed.params.min_match, 4);

    // Small payload, dict past the ceiling: the swap must stay off.
    let big: Vec<u8> = (0..300 * 1024u32).map(|i| (i % 251) as u8).collect();
    let disarmed = load(&big, Some(big.len() as u64 + 8 * 1024));
    assert!(!disarmed.dict_row, "a 308 KiB span disarms the dict row");
    assert_eq!(disarmed.params.min_match, 5, "stock accept bar");

    // Unknown span: armed through the dict's own size while small, stock
    // past the ceiling (the 300 KiB dict wraps libzstd's rSize key above
    // its largest table boundary).
    let unknown_big = load(&big, None);
    assert!(
        !unknown_big.dict_row,
        "a 300 KiB dict disarms the unknown span"
    );
    let unknown_small = load(&small, None);
    assert!(
        unknown_small.dict_row,
        "a 16 KiB dict keeps the unknown span armed"
    );
}

/// The dictionary-armed greedy row's exact-once insert: a depth-0 rep hit
/// advances the scan position one byte past the hashed position, and the
/// scan must insert the SEARCHED position — the advanced position rides
/// the emission's covered fill as its first insert. Keying the insert to
/// the advanced position plants a phantom bucket entry whose link the
/// covered fill then overwrites, severing the bucket: a later duplicate
/// of the searched position's window finds no candidate and the whole
/// tail parses as literals. The duplicate shares only the window: its
/// match cannot backward-extend over the phantom's twin, which would
/// otherwise reconstitute the exact-once parse.
#[test]
fn greedy_dict_rep_advance_inserts_the_searched_position() {
    let s = [0x11u8, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    // A pseudo-random body ending with the rep0=8 source `s[1..]`: the
    // rep candidate at the block's first probed position reads the tail.
    let mut dict = Vec::with_capacity(1024);
    let mut x = 0x1234_5678u32;
    while dict.len() < 1024 - 7 {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        dict.push((x >> 24) as u8);
    }
    dict.extend_from_slice(&s[1..]);
    // The searched position's region, a gap, a later duplicate of the
    // searched window that cannot extend backward, a tail.
    let mut payload = Vec::new();
    payload.extend_from_slice(&s);
    payload.extend_from_slice(&[0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6]);
    payload.extend_from_slice(&s[..4]);
    payload.extend_from_slice(&[0xc7, 0xc8, 0xd1, 0xd2, 0xd3, 0xd4]);
    // The fixture must stay self-contained: no dictionary window may
    // shortcut the searched position's bucket or the gap positions'
    // buckets (the tail supplies the rep source by design).
    assert!(
        dict.windows(4).all(|d| d != &s[..4]),
        "the dict must not carry the searched position's window"
    );
    for i in 8..14 {
        assert!(
            dict.windows(4).all(|d| d != &payload[i..i + 4]),
            "the dict must not carry a scanned gap position's window"
        );
    }

    let level = crate::Level::from_zstd(4);
    let mut driver = MatchGeneratorDriver::new(payload.len());
    driver.set_input_shape(crate::InputShape {
        len: Some((dict.len() + payload.len()) as u64),
        window_log: None,
    });
    driver.reset(level);
    driver.load_dictionary(&dict, [8, 4, 8], level);
    assert!(
        driver.dict_row,
        "the 24-byte payload arms the small-dict row"
    );
    assert_eq!(driver.params.lazy_depth, 0);

    driver.block_tail().copy_from_slice(&payload);
    driver.commit_block(payload.len());
    let mut triples = Vec::new();
    let mut tail = Vec::new();
    driver.start_matching(|seq| match seq {
        Sequence::Literals { literals } => tail.extend_from_slice(literals),
        Sequence::Triple {
            literals,
            offset,
            match_len,
        } => triples.push((literals.len(), offset, match_len)),
    });
    // The rep ride emits one literal, wire repcode 1, seven bytes. The
    // duplicate then finds the searched position through its own bucket
    // entry: six pending literals, wire offset 17 (distance 14 plus 3),
    // four bytes. The phantom form severed the walk and emitted the
    // whole tail as literals instead.
    assert_eq!(
        triples,
        &[(1, 1, 7), (6, 17, 4)],
        "the duplicate of the searched position must find it"
    );
    assert_eq!(tail, &[0xc7, 0xc8, 0xd1, 0xd2, 0xd3, 0xd4]);
}

/// The small-src class swap's band (R76, `small_src_class_row`): every
/// level 5-17 takes a swap row under the default verdict at a known
/// length <= 128 KiB, and the stock verdict keeps the ladder row. Levels
/// outside the band are verdict-invariant.
#[test]
fn small_src_class_swap_band_rows() {
    use super::{BtDomain, DeepEffort, RowAttempts, SmallSrcRow, Strategy, params_for_row};
    let shape = crate::InputShape {
        len: Some(40 * 1024),
        window_log: None,
    };
    // 11-17 adopt the 18 row ungated: a narrow-alphabet head must not hold
    // them on the ladder rows (json's 32-39-symbol frames read smaller on
    // the 18 row).
    for level in [5i32, 6, 7, 8, 9, 10] {
        let swapped = params_for_row(
            crate::Level::from_zstd(level),
            shape,
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Far,
            DeepEffort::Stock,
        );
        assert!(
            matches!(swapped.strategy, Strategy::BtLazy(_)),
            "l{level}: the class row is the btlazy swap"
        );
    }
    for level in [11i32, 12, 13, 14, 15, 16, 17] {
        let swapped = params_for_row(
            crate::Level::from_zstd(level),
            shape,
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Far,
            DeepEffort::Stock,
        );
        assert!(
            matches!(&swapped.strategy, Strategy::Opt(k) if k.ultra),
            "l{level}: the class row is the ladder's 18 row"
        );
    }
    // Level 4 swaps behind its own 16 KiB boundary (R77): inside it the
    // default verdict takes R8's row and the stock verdict keeps the
    // dfast ladder row; outside it (the 40 KiB shape above) the level is
    // verdict-invariant, which the 1..=22 loop already asserts.
    let small = crate::InputShape {
        len: Some(8 * 1024),
        window_log: None,
    };
    let swapped = params_for_row(
        crate::Level::from_zstd(4),
        small,
        SmallSrcRow::Btlazy,
        RowAttempts::Stock,
        BalancedStore::Chain,
        BtDomain::Far,
        DeepEffort::Stock,
    );
    assert!(
        matches!(swapped.strategy, Strategy::BtLazy(_)),
        "l4 inside the boundary takes the btlazy swap row"
    );
    let stock = params_for_row(
        crate::Level::from_zstd(4),
        small,
        SmallSrcRow::Stock,
        RowAttempts::Stock,
        BalancedStore::Chain,
        BtDomain::Far,
        DeepEffort::Stock,
    );
    assert!(
        matches!(stock.strategy, Strategy::Dfast(_)),
        "l4's stock verdict keeps the dfast ladder row"
    );

    // The stock verdict keeps every ladder row, and the levels outside
    // the band never see a verdict difference at all.
    for level in 1..=22i32 {
        let stock = params_for_row(
            crate::Level::from_zstd(level),
            shape,
            SmallSrcRow::Stock,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Far,
            DeepEffort::Stock,
        );
        let default = params_for_row(
            crate::Level::from_zstd(level),
            shape,
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Far,
            DeepEffort::Stock,
        );
        let differs = stock.strategy != default.strategy;
        assert_eq!(
            differs,
            matches!(level, 5..=17),
            "l{level}: the verdict difference must follow the band"
        );
        if !matches!(level, 5..=17) {
            let stock_row = (stock.hash_log, stock.window, stock.search_depth);
            let default_row = (default.hash_log, default.window, default.search_depth);
            assert_eq!(
                stock_row, default_row,
                "l{level}: outside the band the verdict changes nothing"
            );
        }
    }
}

/// A dictionary frame stands the extended class swap down
/// (`load_dictionary`'s stock resolution) and lands on `small_dict_row`'s
/// own band, not the plain-frame 18 row: 13 keeps the small-dict opt row
/// (tree ring 15, against the 18 row's 23) and 16 the small-dict ultra
/// row. 9/10 keep R8's btlazy swap row on dictionary frames.
#[test]
fn dict_frames_keep_ladder_rows_in_the_class_band() {
    use super::Strategy;
    let load = |level: i32| {
        params_for_row(
            crate::Level::from_zstd(level),
            crate::InputShape {
                len: Some(20 * 1024),
                window_log: None,
            },
            // `load_dictionary`'s stock resolution of the extended band.
            if super::small_src_class_plain_only(level) {
                SmallSrcRow::Stock
            } else {
                SmallSrcRow::Btlazy
            },
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Far,
            DeepEffort::Stock,
        )
        .strategy
    };
    assert!(
        matches!(load(13), Strategy::BtLazy(_)),
        "l13 pure resolution keeps the btlazy2 ladder row"
    );
    assert!(
        matches!(load(16), Strategy::Opt(ref k) if !k.ultra),
        "l16 pure resolution keeps the non-ultra opt ladder row"
    );
    assert!(
        matches!(load(4), Strategy::Dfast(_)),
        "l4 pure resolution keeps the dfast ladder row in the dict band"
    );
}

/// The owned window's poison wall must fire: a byte disturbed past the
/// staged tail (the ASAN-blind overread footprint — the wall is the only
/// witness) panics at the next checkpoint with the checkpoint named.
/// Debug-only with the wall itself (`cargo test --release` compiles none
/// of it).
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "poison margin disturbed")]
fn win_poison_wall_fires_on_a_past_tail_touch() {
    let mut driver = MatchGeneratorDriver::new(128 * 1024);
    let tail = driver.block_tail();
    tail[..8].copy_from_slice(b"aaaaaaaa");
    driver.commit_block(8);
    // Disturb one wall byte through the fill's own widen-write-shrink
    // dance: the committed length stays untouched, exactly like a scan
    // overreading past the block end through the slack.
    let staged_end = driver.win_poison_at;
    let committed = driver.win.len();
    let wide = (staged_end + 2).min(driver.win.capacity());
    // SAFETY: `wide` stays inside the capacity; the restore below shrinks
    // back to the committed length.
    unsafe { driver.win.set_len(wide) };
    driver.win[staged_end + 1] = 0;
    // SAFETY: shrinking back to the committed length, whose bytes were the
    // buffer's live contents all along.
    unsafe { driver.win.set_len(committed) };
    driver.win_poison_assert("test");
}

/// The small-src btlazy swap (levels 9/10, len <= 128 KiB) resolves under
/// a user-forced window exactly like the ladder rows (R73): C applies the
/// forced windowLog after the small-table pick
/// (`ZSTD_getCParamsFromCCtxParams`: table -> `ZSTD_overrideCParams` ->
/// adjustCParams), so the swap's declared window is the forced one with
/// only the source clamp below it, and the swap's own geometry clamps to
/// that final window. Pre-R73 the swap replaced the window wholesale,
/// declaring 1<<17 under a forced w10.
#[test]
fn small_src_swap_honors_a_forced_window() {
    use super::{BtDomain, DeepEffort, RowAttempts, SmallSrcRow, Strategy, params_for_row};
    let len = 100 * 1024u64;
    for level in [9i32, 10] {
        let forced = params_for_row(
            crate::Level::from_zstd(level),
            crate::InputShape {
                len: Some(len),
                window_log: Some(10),
            },
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Far,
            DeepEffort::Stock,
        );
        assert_eq!(forced.window, 1 << 10, "l{level}: declared window");
        let wlog = 10u32;
        match forced.strategy {
            // The swap's bt ring and hash tables clamp under the window
            // (clamp_geometry_to_window's relations, C's cycleLog/
            // hashLog clamps).
            Strategy::BtLazy(knobs) => {
                assert!(knobs.bt_log <= wlog, "l{level}: bt_log {}", knobs.bt_log);
            },
            _ => panic!("l{level}: the swap must keep the btlazy row"),
        }
        assert!(forced.hash_log <= wlog + 1, "l{level}: hash above wlog+1");
        // Control: without a forced window the swap keeps its own
        // geometry (window min(17, srcLog) — byte-identical to the
        // pre-R73 swap).
        let stock = params_for_row(
            crate::Level::from_zstd(level),
            crate::InputShape {
                len: Some(len),
                window_log: None,
            },
            SmallSrcRow::Btlazy,
            RowAttempts::Stock,
            BalancedStore::Chain,
            BtDomain::Far,
            DeepEffort::Stock,
        );
        assert_eq!(stock.window, 1 << 17, "l{level}: stock swap window");
    }
}

/// The domain verdict's margins on the real-axis heads the class frontier
/// was measured on, when those corpora are present (gitignored; built by
/// `bench/gen_real.sh` and `bench/gen_big.sh`). The 32-byte-bar share the
/// verdict reads is 0.34 percent on textreal, 0.83 on text, 10.6 on
/// jsonreal and 3.2 on dll100 (whose compare-volume bar claims it first),
/// against the 2 percent far bar, so every margin asserted below is at
/// least 2x.
#[test]
#[cfg(feature = "std")]
fn bt_domain_class_reads_the_real_heads() {
    use super::params::{BT_DOMAIN_DENSE_SPAN, bt_domain_class, bt_domain_class_frame, head_twins};

    for (name, want) in [
        ("bench/corpus/textreal.raw", BtDomain::Dense),
        ("bench/corpus/text.raw", BtDomain::Dense),
        ("bench/corpus/jsonreal.raw", BtDomain::Far),
        ("bench/big/dll100.raw", BtDomain::DenseCompare),
        ("bench/big/dll32.raw", BtDomain::DenseCompare),
        // The record shape's alphabet takes the shrunk reach first, so the
        // twin scan never decides it.
        ("bench/corpus/json.raw", BtDomain::Near),
        ("bench/corpus/random.raw", BtDomain::Dense),
    ] {
        let Ok(raw) = std::fs::read(alloc::format!("../../{name}")) else {
            continue;
        };
        let head = &raw[..raw.len().min(BT_DOMAIN_DENSE_SPAN)];
        let twins = head_twins(head);
        let shape = crate::InputShape {
            len: Some(raw.len() as u64),
            window_log: None,
        };
        let body_checked = bt_domain_class_frame(
            head,
            &raw,
            crate::Level::Best,
            shape,
            crate::LdmMode::Auto,
            LdmArming::Frame,
        );
        match name {
            // The armed side: the far-repeat bar is cleared with 2x margin.
            "bench/corpus/textreal.raw" | "bench/corpus/text.raw" => assert!(
                twins.mid * 100 < twins.samples,
                "{name}: armed head inside half the far bar"
            ),
            // The far side: over the bar and its margin.
            "bench/corpus/jsonreal.raw" => assert!(
                twins.mid * 20 > twins.samples,
                "{name}: far head under the bar's 2.5x margin"
            ),
            // The compare-volume heads clear their own bar first.
            "bench/big/dll100.raw" | "bench/big/dll32.raw" => assert!(
                twins.long * 64 > twins.samples,
                "{name}: compare-volume head"
            ),
            // No repeat mass at any bar.
            "bench/corpus/random.raw" => assert!(twins.mid == 0 && twins.long == 0, "{name}"),
            _ => {},
        }
        assert_eq!(bt_domain_class(head), want, "{name}");
        assert_eq!(body_checked, want, "{name}: frame class moved");
        if matches!(
            name,
            "bench/corpus/textreal.raw" | "bench/corpus/text.raw" | "bench/corpus/random.raw"
        ) {
            let reading = crate::encoding::far_screen::body_far_reading(&raw);
            assert!(
                reading.far < 16 && reading.far * 128 < reading.anchors.max(1),
                "{name}: body reading over the promotion bar: far {} anchors {}",
                reading.far,
                reading.anchors
            );
        }
    }
}

/// The Best tier's per-block two-row selector, refused by its own oracle
/// (see `docs/src/dev/negative/matchers.md`).
///
/// Both rows run on one block grid, the Best row's fixed 128 KiB cap, each
/// with its own frame-continuous table state: the deep row is the level's
/// stock btlazy2 row, the cheap row the balanced tier's chain row 9. The
/// oracle reads, per block, the cheaper emission and the cheaper wall, so
/// it bounds every selector. What refuses the form is that the deep row's
/// byte win is not block-local: it is denser on 99 to 100 percent of the
/// blocks of both real shapes, so holding the shipped bytes within the
/// 0.3 percent bar escalates 88 to 91 percent of them. Their deep walls
/// then carry 92 to 94 percent of the deep pass, and the cheap pass's own
/// cost lands on top, so the selection spends more wall than the deep row
/// alone.
///
/// The corpus is gitignored and the test is a no-op without it.
#[cfg(feature = "std")]
#[test]
fn best_tier_two_row_selector_is_refused_by_its_oracle() {
    use super::{LevelParams, Strategy};
    use crate::encoding::{
        checksum::SliceChecksum,
        compress_fastest,
        frame_compressor::{CompressState, new_slice_state, reset_slice_state},
    };
    /// Bytes a selector may spend against the shipped frame, in percent.
    const BYTE_BAR: f64 = 0.003;
    /// The wall bar the form had to clear.
    const WALL_BAR: f64 = 0.9;
    let _mem = heavy_mem(HeavyMem::Mid);
    std::println!(
        "{:<9} {:>5} {:>10} {:>10} {:>10} {:>8} {:>8} {:>8} {:>8} {:>6} {:>7} {:>7}",
        "shape",
        "blks",
        "cheap_B",
        "deep_B",
        "oracle_B",
        "cheap_ms",
        "deep_ms",
        "oracle_ms",
        "select_ms",
        "esc%",
        "deepw%",
        "cost"
    );
    for name in [
        "textreal", "text", "jsonreal", "json", "skewed", "random", "zeros",
    ] {
        let path = alloc::format!("../../bench/corpus/{name}.raw");
        let Ok(raw) = std::fs::read(path) else {
            continue;
        };
        let level = crate::Level::from_zstd(13);
        let shape = crate::InputShape {
            len: Some(raw.len() as u64),
            window_log: None,
        };
        let mut deep = new_slice_state();
        reset_slice_state(&mut deep, level, shape, ReachChoice::Keep, LdmArming::Frame);
        let mut cheap = new_slice_state();
        reset_slice_state(
            &mut cheap,
            crate::Level::from_zstd(9),
            shape,
            ReachChoice::Keep,
            LdmArming::Frame,
        );
        let tag = |p: &LevelParams| match p.strategy {
            Strategy::Fast => alloc::string::String::from("fast"),
            Strategy::Dfast(l) => alloc::format!("dfast({l})"),
            Strategy::Chain(l) => alloc::format!("chain({l})"),
            Strategy::Row(l) => alloc::format!("row({l})"),
            Strategy::BtLazy(k) => alloc::format!("btlazy(bt{},h{})", k.bt_log, k.hash3_log),
            Strategy::Opt(k) => alloc::format!("opt(bt{},h{})", k.bt_log, k.hash3_log),
        };
        assert_eq!(tag(&deep.matcher.params), "btlazy(bt23,h0)", "{name}");
        assert_eq!(tag(&cheap.matcher.params), "chain(20)", "{name}");
        let mut deep_out = Vec::new();
        let mut cheap_out = Vec::new();
        let mut deep_hasher = SliceChecksum::new(raw.len(), false);
        let mut cheap_hasher = SliceChecksum::new(raw.len(), false);
        // (cheap bytes, deep bytes, cheap us, deep us) per block.
        let mut rows: Vec<(u32, u32, f64, f64)> = Vec::new();
        let cap = deep.matcher.block_size();
        let window = deep.matcher.window_size() as usize;
        let mut cursor = 0usize;
        while cursor < raw.len() {
            let block_end = (cursor + cap).min(raw.len());
            let last = block_end == raw.len();
            let hist = cursor.saturating_sub(window);
            let run = |state: &mut CompressState<MatchGeneratorDriver>,
                       out: &mut Vec<u8>,
                       hasher: &mut SliceChecksum| {
                state
                    .matcher
                    .adopt_window(&raw[hist..block_end], hist as u64);
                state.matcher.set_block(cursor as u64, block_end as u64);
                let before = out.len();
                let t = std::time::Instant::now();
                compress_fastest(state, last, out, hasher);
                (out.len() - before, t.elapsed().as_secs_f64() * 1e6)
            };
            let (cheap_size, cheap_us) = run(&mut cheap, &mut cheap_out, &mut cheap_hasher);
            let (deep_size, deep_us) = run(&mut deep, &mut deep_out, &mut deep_hasher);
            rows.push((cheap_size as u32, deep_size as u32, cheap_us, deep_us));
            cursor = block_end;
        }
        let cheap_b: f64 = rows.iter().map(|r| r.0 as f64).sum();
        let deep_b: f64 = rows.iter().map(|r| r.1 as f64).sum();
        let oracle_b: f64 = rows.iter().map(|r| r.0.min(r.1) as f64).sum();
        let cheap_ms: f64 = rows.iter().map(|r| r.2).sum::<f64>() / 1e3;
        let deep_ms: f64 = rows.iter().map(|r| r.3).sum::<f64>() / 1e3;
        let oracle_ms: f64 = rows.iter().map(|r| r.2.min(r.3)).sum::<f64>() / 1e3;
        // The blocks carrying the largest cheap-to-deep loss, until the
        // selection holds the shipped bytes inside the bar.
        let loss = |i: usize| rows[i].0 as f64 - rows[i].1 as f64;
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by(|a, b| loss(*b).total_cmp(&loss(*a)));
        let need = cheap_b - (1.0 + BYTE_BAR) * deep_b;
        let mut gained = 0.0;
        let mut picked = 0;
        while picked < order.len() && gained < need {
            gained += loss(order[picked]);
            picked += 1;
        }
        let mut escalated = alloc::vec![false; rows.len()];
        for &i in &order[..picked] {
            escalated[i] = true;
        }
        // Cost: the cheap pass on every block, the deep pass on the picks.
        let select_ms: f64 = rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                if escalated[i] {
                    r.2 + r.3
                } else {
                    r.2
                }
            })
            .sum::<f64>()
            / 1e3;
        let picked_deep: f64 = rows
            .iter()
            .enumerate()
            .filter(|(i, _)| escalated[*i])
            .map(|(_, r)| r.3)
            .sum::<f64>()
            / 1e3;
        std::println!(
            "{:<9} {:>5} {:>10.0} {:>10.0} {:>10.0} {:>8.1} {:>8.1} {:>8.1} {:>8.1} {:>5.1}% \
             {:>6.1}% {:>7.2}",
            name,
            rows.len(),
            cheap_b,
            deep_b,
            oracle_b,
            cheap_ms,
            deep_ms,
            oracle_ms,
            select_ms,
            100.0 * picked as f64 / rows.len() as f64,
            100.0 * picked_deep / deep_ms,
            select_ms / deep_ms,
        );
        match name {
            // The two real shapes hold 51 percent of the grid's wall
            // deficit: the deep row is denser on every block, so the
            // bar needs almost all of them, and those blocks are the
            // deep pass itself.
            "textreal" | "jsonreal" => {
                assert!(deep_b < cheap_b, "{name}: the deep row is sparser");
                let denser = rows.iter().filter(|r| r.1 < r.0).count();
                assert!(
                    denser * 100 >= rows.len() * 95,
                    "{name}: the deep row's win is not block-local ({denser}/{})",
                    rows.len()
                );
                assert!(
                    100.0 * picked as f64 / rows.len() as f64 > 50.0,
                    "{name}: escalation share {picked} is affordable"
                );
                assert!(
                    picked_deep / deep_ms + cheap_ms / deep_ms > WALL_BAR,
                    "{name}: selection could clear the wall bar ({:.2})",
                    picked_deep / deep_ms + cheap_ms / deep_ms
                );
            },
            // The classes the deep row cannot improve: identical bytes, and
            // the cheap pass is a wall tax on top of the deep parse.
            "random" | "zeros" => assert_eq!(cheap_b, deep_b, "{name}"),
            _ => {},
        }
    }
}

/// Deterministic filler for the attached-table tests.
#[cfg(feature = "std")]
fn attach_lcg(len: usize, seed: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut x = seed;
    while out.len() < len {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(len);
    out
}

/// The fast/dfast attached-table representation is a pure representation
/// change: capture and repeated restores emit the same frame bytes as the
/// single-tree fresh seeding, the restore advances the payload generation
/// tag instead of clearing the table, and a plain reset materializes the
/// exact single-tree residue the dictionary frame leaves behind.
#[cfg(feature = "std")]
#[test]
fn dict_attach_dual_state_matches_single_tree() {
    use crate::encoding::{
        dictionary::{self, EncDictionary},
        frame_compressor::{compress_with_state_dictionary, new_owned_state},
    };
    let dict_bytes = attach_lcg(64 * 1024, 0x9e37_79b9);
    // A payload that repeats dictionary substrings so both the probe hits
    // and the covered emits run, with random tails so misses insert too.
    let mut payload = dict_bytes[10_000..14_096].to_vec();
    payload.extend_from_slice(&attach_lcg(2048, 0x1234_5678));
    let dict = alloc::sync::Arc::new(EncDictionary::raw_content(&dict_bytes));
    let shape = crate::InputShape {
        len: Some((dict_bytes.len() + payload.len()) as u64),
        window_log: None,
    };
    for level_raw in [1i32, 3] {
        let level = crate::Level::from_zstd(level_raw);
        let fresh_frame = |p: &[u8]| {
            let mut s = new_owned_state();
            dictionary::reset_with_dictionary_mode(
                &mut s,
                &dict,
                level,
                shape,
                crate::LdmMode::Auto,
            );
            compress_with_state_dictionary(&mut s, p, dict.header_id(), false, None)
        };
        let mut state = new_owned_state();
        dictionary::seed_with_cache(&mut state, &dict, level, shape, crate::LdmMode::Auto);
        assert!(
            state.matcher.dict_attach_tables().is_some(),
            "attached tables must engage at L{level_raw}"
        );
        let first =
            compress_with_state_dictionary(&mut state, &payload, dict.header_id(), false, None);
        assert_eq!(first, fresh_frame(&payload), "capture frame L{level_raw}");
        let mut last_tag = state.matcher.payload_tag;
        for round in 0..6 {
            dictionary::seed_with_cache(&mut state, &dict, level, shape, crate::LdmMode::Auto);
            assert!(
                state.matcher.dict_attach_tables().is_some(),
                "restore must re-attach at L{level_raw}"
            );
            assert!(
                state.matcher.payload_tag > last_tag,
                "restore must advance the payload tag (round {round})"
            );
            last_tag = state.matcher.payload_tag;
            let frame =
                compress_with_state_dictionary(&mut state, &payload, dict.header_id(), false, None);
            assert_eq!(
                frame,
                fresh_frame(&payload),
                "restored frame L{level_raw} round {round}"
            );
        }
        // Plain-frame residue: after one dictionary frame the state's next
        // reset must leave exactly the single-tree table a fresh seeded
        // state leaves.
        let mut fresh = new_owned_state();
        dictionary::reset_with_dictionary_mode(
            &mut fresh,
            &dict,
            level,
            shape,
            crate::LdmMode::Auto,
        );
        let _ = compress_with_state_dictionary(&mut fresh, &payload, dict.header_id(), false, None);
        dictionary::seed_with_cache(&mut state, &dict, level, shape, crate::LdmMode::Auto);
        let _ = compress_with_state_dictionary(&mut state, &payload, dict.header_id(), false, None);
        state.matcher.reset(level);
        fresh.matcher.reset(level);
        assert!(
            state.matcher.dict_attach_tables().is_none(),
            "reset detaches the attached tables"
        );
        assert_eq!(
            state.matcher.tables.buf(),
            fresh.matcher.tables.buf(),
            "plain-frame residue table differs from single-tree at L{level_raw}"
        );
        assert_eq!(
            state.matcher.tables.head_len(),
            fresh.matcher.tables.head_len(),
            "plain-frame residue split differs at L{level_raw}"
        );
        // Re-attaching after the plain-frame reset clears the merged residue
        // once and reproduces the fresh-seeded frame.
        dictionary::seed_with_cache(&mut state, &dict, level, shape, crate::LdmMode::Auto);
        assert!(state.matcher.dict_attach_tables().is_some());
        let reattached =
            compress_with_state_dictionary(&mut state, &payload, dict.header_id(), false, None);
        assert_eq!(
            reattached,
            fresh_frame(&payload),
            "re-attached frame after plain residue L{level_raw}"
        );
    }
}

/// A stale-tag restore whose accumulated bias would overflow the packed u32
/// entry domain clears the payload table once and restarts the tag at zero;
/// the frame stays byte-identical to the fresh single-tree frame.
#[cfg(feature = "std")]
#[test]
fn dict_attach_tag_overflow_clears_payload_table() {
    use crate::encoding::{
        dictionary::{self, EncDictionary},
        frame_compressor::{compress_with_state_dictionary, new_owned_state},
    };
    let dict_bytes = attach_lcg(32 * 1024, 0xabcdef01);
    let payload = dict_bytes[4096..8192].to_vec();
    let dict = alloc::sync::Arc::new(EncDictionary::raw_content(&dict_bytes));
    let shape = crate::InputShape {
        len: Some((dict_bytes.len() + payload.len()) as u64),
        window_log: None,
    };
    let level = crate::Level::Fastest;
    let mut state = new_owned_state();
    dictionary::seed_with_cache(&mut state, &dict, level, shape, crate::LdmMode::Auto);
    assert!(state.matcher.dict_attach_tables().is_some());
    let _ = compress_with_state_dictionary(&mut state, &payload, dict.header_id(), false, None);
    // Simulate a tag that would exceed the reserved entry headroom on the
    // next restore.
    let reserve =
        (super::ATTACH_SPAN_MAX + crate::common::MAX_BLOCK_SIZE as u64 + 2).min(u32::MAX as u64);
    state.matcher.payload_tag = u32::MAX - reserve as u32;
    dictionary::seed_with_cache(&mut state, &dict, level, shape, crate::LdmMode::Auto);
    assert_eq!(state.matcher.payload_tag, 0, "overflow clears and restarts");
    assert!(
        state.matcher.tables.buf().iter().all(|&e| e == 0),
        "the overflow path clears the payload table"
    );
    assert!(state.matcher.dict_attach_tables().is_some());
    let frame = compress_with_state_dictionary(&mut state, &payload, dict.header_id(), false, None);
    let mut fresh = new_owned_state();
    dictionary::reset_with_dictionary_mode(&mut fresh, &dict, level, shape, crate::LdmMode::Auto);
    let reference =
        compress_with_state_dictionary(&mut fresh, &payload, dict.header_id(), false, None);
    assert_eq!(frame, reference, "overflow-cleared frame bytes");
}

/// The attach gate keys on the seeding's own shape/row resolution.
#[cfg(feature = "std")]
#[test]
fn dict_attach_gate_shapes() {
    use crate::encoding::match_generator::{ATTACH_SPAN_MAX, dict_seed_key};
    let key = |level: i32, len: Option<u64>| {
        dict_seed_key(
            crate::Level::from_zstd(level),
            crate::InputShape {
                len,
                window_log: None,
            },
            crate::LdmMode::Auto,
            16 * 1024,
        )
        .attach_ok
    };
    // Fast/dfast small spans attach; unpledged streams and spans past the
    // bound keep the copied seed image; chain/row/btlazy/opt rows do not
    // attach.
    assert!(key(1, Some(24 * 1024)));
    assert!(key(3, Some(24 * 1024)));
    assert!(!key(1, None));
    assert!(!key(1, Some(ATTACH_SPAN_MAX + 1)));
    assert!(!key(3, None));
    assert!(!key(3, Some(ATTACH_SPAN_MAX + 1)));
    // Dfast past the dict-row span ceiling runs the stock row, no attach.
    assert!(!key(3, Some(300 * 1024)));
    for level in [5i32, 9, 13, 19] {
        assert!(!key(level, Some(24 * 1024)), "L{level} keeps its row path");
    }
    // The payload gates are exact edges, per row family, and the span
    // bound caps the fast row too (its gate does not key on the dict row).
    let gate = |level: i32, payload: u64, dict_len: u64| {
        dict_seed_key(
            crate::Level::from_zstd(level),
            crate::InputShape {
                len: Some(dict_len + payload),
                window_log: None,
            },
            crate::LdmMode::Auto,
            dict_len,
        )
        .attach_ok
    };
    let dict_len = 16 * 1024u64;
    assert!(gate(1, 8 * 1024, dict_len));
    assert!(!gate(1, 8 * 1024 + 1, dict_len));
    assert!(gate(3, 32 * 1024, dict_len));
    assert!(!gate(3, 32 * 1024 + 1, dict_len));
    assert!(gate(1, 4096, ATTACH_SPAN_MAX - 4096));
    assert!(!gate(1, 4096, ATTACH_SPAN_MAX - 4095));
}

/// The shared row-strip gate's adopter protocol: a waiter blocks until a
/// snapshot lands or falls back when the gate aborts / the poison slot is
/// set, and an all-gated adopter releases the caller's build without ever
/// demanding tables.
#[cfg(feature = "std")]
#[test]
fn shared_row_strip_gate_abort_poison_and_no_demand_paths() {
    use alloc::{boxed::Box, sync::Arc};

    use crate::common::monitor::Monitor;

    let fresh_share = || {
        Arc::new(Monitor::new(super::SharedStripPublish {
            published: Vec::new(),
            demanded: false,
            aborted: false,
            finished: 0,
            adopters: 1,
        }))
    };

    // Abort while an adopter waits for its boundary snapshot.
    let share = fresh_share();
    let thread_share = Arc::clone(&share);
    let waiter = std::thread::spawn(move || {
        let poison: super::PoisonSlot = std::sync::Mutex::new(None);
        let gate = super::SharedRowStripGate {
            share: &thread_share,
            poison: &poison,
        };
        gate.demand(4096).is_none()
    });
    loop {
        let g = share.lock();
        if g.demanded {
            break;
        }
        drop(g);
        std::thread::yield_now();
    }
    {
        let mut g = share.lock();
        g.aborted = true;
    }
    share.notify_all();
    assert!(
        waiter.join().unwrap(),
        "an aborted demand returns None so the adopter runs the stock fill"
    );
    assert!(
        !super::await_shared_strip_demand(&share, &std::sync::Mutex::new(None),),
        "the caller-side build must stand down on an aborted gate"
    );

    // A populated poison slot makes a fresh demand fall back immediately.
    let share = fresh_share();
    let payload: Box<dyn core::any::Any + Send> = Box::new(7u8);
    let poison: super::PoisonSlot = std::sync::Mutex::new(Some(payload));
    let gate = super::SharedRowStripGate {
        share: &share,
        poison: &poison,
    };
    assert!(gate.demand(1024).is_none());
    assert!(
        !super::await_shared_strip_demand(&share, &poison),
        "the caller-side build must re-check the poison after an adopter fallback"
    );

    // An all-gated adopter finishes without demanding: the caller's build
    // returns false and no snapshot was consumed.
    let share = fresh_share();
    let poison: super::PoisonSlot = std::sync::Mutex::new(None);
    let gate = super::SharedRowStripGate {
        share: &share,
        poison: &poison,
    };
    gate.finish_without_demand();
    {
        let g = share.lock();
        assert_eq!(g.finished, 1);
        assert!(!g.aborted);
        assert!(!g.demanded);
        assert!(g.published.is_empty());
    }
    assert!(!super::await_shared_strip_demand(&share, &poison));
}

/// The AVX-512 row collect must return the same candidate result as the
/// scalar collection across tag 0, sentinel slots, head positions, attempt
/// caps, reach rejects and the 16 MiB position wrap, for the sixteen-lane
/// and eight-attempt L6 lane geometries.
#[cfg(all(target_arch = "x86_64", feature = "std"))]
#[test]
fn avx512_row_collect_matches_scalar() {
    use alloc::vec;

    use super::{
        RampGate, WinPos,
        parse_row::{RowHandle, row_entry, row_search, row_search_avx},
    };
    let mut win = vec![0u8; 8192];
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    for chunk in win.chunks_mut(16) {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let bytes = s.to_le_bytes();
        for (i, b) in chunk.iter_mut().enumerate() {
            *b = bytes[i % 8] ^ (i as u8).wrapping_mul(37);
        }
    }
    // Plant repeat twins at every candidate position for the search at 4096.
    let tail: Vec<u8> = win[4096..4224].to_vec();
    for off in [0usize, 1, 7, 64, 511, 1024, 2048, 4090] {
        win[off..off + 64].copy_from_slice(&tail[..64]);
    }
    let base = 0x00ff_ff00u64;
    let pos_abs = base + 4096;
    let rows = 8usize;
    let mut table = vec![0u32; rows << 4];
    let mut heads = vec![0u8; rows];
    for head in [0u8, 1, 7, 15] {
        for attempts in 0usize..=16 {
            for max_window in [0x200000u64, 0x1000000] {
                for &tag in &[0u32, 0x5a] {
                    table.fill(0);
                    heads.fill(0);
                    let hash = (1u32 << 8) | tag;
                    let row = ((hash >> 8) << 4) as usize;
                    let slots = [
                        row_entry(hash, base + 64),
                        0,
                        row_entry(hash, base + 2048),
                        row_entry(hash, base + 4090),
                        row_entry(hash, base + 7),
                        row_entry(hash, 0x00ff_ffff),
                        row_entry(hash, base + 1024),
                        row_entry(hash, base + 511),
                        row_entry(hash, base + 4095),
                        row_entry(hash, base + 1),
                        row_entry(hash, base + 4096),
                        row_entry(hash, 0x0100_0000),
                        row_entry(hash, base + 2047),
                        row_entry(hash, base),
                        row_entry(hash, base + 4093),
                        row_entry(hash, base + 1023),
                    ];
                    table[row..row + 16].copy_from_slice(&slots);
                    for (r, h) in heads.iter_mut().enumerate() {
                        *h = head.wrapping_add(r as u8 * 3);
                    }
                    let handle = RowHandle::at(table.as_mut_ptr(), heads.as_mut_ptr(), rows);
                    let pos = WinPos::new(base, pos_abs);
                    let scalar = row_search::<4, false, false>(
                        &win,
                        handle,
                        pos,
                        hash,
                        pos_abs + 300,
                        attempts,
                        max_window,
                        RampGate::OFF,
                    );
                    let avx = row_search_avx::<4, false, false, false>(
                        &win,
                        handle,
                        pos,
                        hash,
                        pos_abs + 300,
                        attempts,
                        max_window,
                        RampGate::OFF,
                    );
                    assert_eq!(avx, scalar, "head={head} attempts={attempts} tag={tag}");
                    let avx8 = row_search_avx::<4, false, false, true>(
                        &win,
                        handle,
                        pos,
                        hash,
                        pos_abs + 300,
                        attempts,
                        max_window,
                        RampGate::OFF,
                    );
                    if attempts <= 8 {
                        assert_eq!(
                            avx8, scalar,
                            "lanes8 head={head} attempts={attempts} tag={tag}"
                        );
                    } else {
                        // The lanes8 collect caps its candidate count at eight.
                        let scalar8 = row_search::<4, false, false>(
                            &win,
                            handle,
                            pos,
                            hash,
                            pos_abs + 300,
                            8,
                            max_window,
                            RampGate::OFF,
                        );
                        assert_eq!(
                            avx8, scalar8,
                            "lanes8 cap head={head} attempts={attempts} tag={tag}"
                        );
                    }
                }
            }
        }
    }
    // Also check one rotated-head sweep with the row at index 0.
    for head in 0..16u8 {
        table.fill(0);
        heads.fill(0);
        let hash = 0x00abu32 | (2u32 << 8);
        let row = ((hash >> 8) << 4) as usize;
        for slot in 0..16 {
            let cand_abs = base + 3000 + slot as u64 * 13;
            table[row + slot] = row_entry(hash, cand_abs);
        }
        heads[2] = head;
        let handle = RowHandle::at(table.as_mut_ptr(), heads.as_mut_ptr(), rows);
        let pos = WinPos::new(base, pos_abs);
        let scalar = row_search::<4, false, false>(
            &win,
            handle,
            pos,
            hash,
            pos_abs + 600,
            15,
            0x1000000,
            RampGate::OFF,
        );
        let avx = row_search_avx::<4, false, false, false>(
            &win,
            handle,
            pos,
            hash,
            pos_abs + 600,
            15,
            0x1000000,
            RampGate::OFF,
        );
        let avx8 = row_search_avx::<4, false, false, true>(
            &win,
            handle,
            pos,
            hash,
            pos_abs + 600,
            8,
            0x1000000,
            RampGate::OFF,
        );
        let scalar8 = row_search::<4, false, false>(
            &win,
            handle,
            pos,
            hash,
            pos_abs + 600,
            8,
            0x1000000,
            RampGate::OFF,
        );
        assert_eq!(avx, scalar, "rotated head={head}");
        assert_eq!(avx8, scalar8, "lanes8 rotated head={head}");
    }
    // All sixteen slots match: the pair scan reads the padded slot past count
    // sixteen.
    table.fill(0);
    heads.fill(0);
    let hash = 0x0077u32 | (2u32 << 8);
    let row = ((hash >> 8) << 4) as usize;
    for slot in 0..16 {
        table[row + slot] = row_entry(hash, base + 3000 + slot as u64 * 13);
    }
    let handle = RowHandle::at(table.as_mut_ptr(), heads.as_mut_ptr(), rows);
    let pos = WinPos::new(base, pos_abs);
    let scalar = row_search::<4, false, false>(
        &win,
        handle,
        pos,
        hash,
        pos_abs + 600,
        16,
        0x1000000,
        RampGate::OFF,
    );
    let avx = row_search_avx::<4, false, false, false>(
        &win,
        handle,
        pos,
        hash,
        pos_abs + 600,
        16,
        0x1000000,
        RampGate::OFF,
    );
    assert_eq!(avx, scalar, "sixteen candidates");
}

/// The capped strided screen must return the exact distinct count below its
/// limit and cap at the limit once reached, so every threshold caller keeps
/// its verdict while wide heads stop sampling early.
#[test]
fn sampled_distinct_cap_matches_exact_scan() {
    fn exact(win: &[u8], start: usize, end: usize) -> u32 {
        let stride = ((end - start) >> 11) | 1;
        let mut bitmap = [0u64; 4];
        let mut i = start;
        while i < end {
            let b = win[i] as usize;
            bitmap[b >> 6] |= 1 << (b & 63);
            i += stride;
        }
        bitmap.iter().map(|w| w.count_ones()).sum()
    }
    let mut x = 0x243f_6a88u32;
    for &len in &[0usize, 1, 7, 64, 511, 1024, 4096, 8192, 70000] {
        for &alphabet in &[4usize, 16, 24, 39, 48, 70, 128, 256] {
            let mut win = Vec::with_capacity(len);
            for _ in 0..len {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                win.push(((x >> 24) as usize % alphabet) as u8);
            }
            let want = exact(&win, 0, win.len());
            for &limit in &[24u32, 48, 96, 128] {
                let got = super::params::sampled_distinct(&win, 0, win.len(), limit);
                assert_eq!(
                    got,
                    want.min(limit),
                    "len={len} alphabet={alphabet} limit={limit} want={want}"
                );
            }
        }
    }
}
