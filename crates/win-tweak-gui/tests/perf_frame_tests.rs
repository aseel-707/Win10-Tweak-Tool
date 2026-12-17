//! Headless GUI frame rendering, Arabic RTL shaping, and idle repaint benchmarks.
//!
//! Drives `egui::Context::default()` directly without a GPU or display server and records
//! structured metrics into `WIN_TWEAK_BENCH_JSON` when configured.

use std::time::{Duration, Instant};

use eframe::egui;
use win_tweak_core::bench_baseline::{record_metrics, BenchmarkMetric};
use win_tweak_gui::bidi::{shape_arabic, shape_arabic_wrapped};
use win_tweak_gui::{install_steady_state_windows_fonts, ActiveTab, AppLang, TweakToolApp};

const ALL_TABS: [(ActiveTab, &str); 12] = [
    (ActiveTab::Security, "security"),
    (ActiveTab::Gaming, "gaming"),
    (ActiveTab::CpuTune, "cpu_tune"),
    (ActiveTab::Cleanup, "cleanup"),
    (ActiveTab::Network, "network"),
    (ActiveTab::Win11Ui, "win11_ui"),
    (ActiveTab::Debloat, "debloat"),
    (ActiveTab::Apps, "apps"),
    (ActiveTab::Startup, "startup"),
    (ActiveTab::Repair, "repair"),
    (ActiveTab::Hardening, "hardening"),
    (ActiveTab::Restore, "restore"),
];

fn headless_raw_input(time_secs: f64) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1080.0, 760.0),
        )),
        time: Some(time_secs),
        ..Default::default()
    }
}

#[test]
fn test_headless_gui_all_12_tabs_english_and_arabic_frame_times() {
    let mut app = TweakToolApp::default();
    let ctx = egui::Context::default();
    install_steady_state_windows_fonts(&ctx);

    const WARMUP_FRAMES: usize = 2;
    const MEASURED_FRAMES_PER_TAB: usize = 10;

    let mut sim_time = 0.0f64;
    let mut recorded_metrics = Vec::with_capacity(26);

    for (lang, lang_slug) in [(AppLang::English, "en"), (AppLang::Arabic, "ar")] {
        app.set_lang(lang);
        let mut aggregate_ms = Vec::with_capacity(ALL_TABS.len() * MEASURED_FRAMES_PER_TAB);

        for (tab, tab_slug) in ALL_TABS {
            app.set_active_tab(tab);

            for _ in 0..WARMUP_FRAMES {
                sim_time += 0.016;
                let out = ctx.run(headless_raw_input(sim_time), |ctx| {
                    app.render_ui(ctx);
                });
                assert!(
                    !out.shapes.is_empty(),
                    "Warmup frame must produce shapes on {:?} ({:?})",
                    tab,
                    lang
                );
            }

            let mut tab_ms = Vec::with_capacity(MEASURED_FRAMES_PER_TAB);
            for _ in 0..MEASURED_FRAMES_PER_TAB {
                sim_time += 0.016;
                let start = Instant::now();
                let out = ctx.run(headless_raw_input(sim_time), |ctx| {
                    app.render_ui(ctx);
                });
                let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                assert!(
                    !out.shapes.is_empty(),
                    "Measured frame must produce shapes on {:?} ({:?})",
                    tab,
                    lang
                );
                tab_ms.push(elapsed_ms);
                aggregate_ms.push(elapsed_ms);
            }

            let tab_metric = BenchmarkMetric::from_samples(
                format!("gui_tab_{tab_slug}_{lang_slug}"),
                "gui",
                "ms",
                &tab_ms,
            );
            assert!(
                tab_metric.max < 3_000.0,
                "Headless GUI tab {:?} ({:?}) frame exceeded 3s sanity ceiling: {:.2} ms",
                tab,
                lang,
                tab_metric.max
            );
            recorded_metrics.push(tab_metric);
        }

        let agg_metric = BenchmarkMetric::from_samples(
            format!("gui_frames_all_tabs_{lang_slug}"),
            "gui",
            "ms",
            &aggregate_ms,
        );
        println!(
            "[PERF][GUI] All 12 tabs ({:?}, {} frames): p50={:.2} ms, p95={:.2} ms, max={:.2} ms, ws={:.2} MB",
            lang,
            agg_metric.sample_count,
            agg_metric.p50,
            agg_metric.p95,
            agg_metric.max,
            agg_metric.memory.working_set_mb
        );
        assert!(
            agg_metric.p95 < 500.0,
            "Headless GUI all-tabs ({:?}) p95 exceeded 500ms sanity ceiling: {:.2} ms",
            lang,
            agg_metric.p95
        );
        assert!(
            agg_metric.max < 3_000.0,
            "Headless GUI all-tabs ({:?}) max exceeded 3s sanity ceiling: {:.2} ms",
            lang,
            agg_metric.max
        );
        recorded_metrics.push(agg_metric);
    }

    record_metrics(&recorded_metrics);
}

#[test]
fn test_headless_gui_arabic_rtl_shaping_cost() {
    const UNCACHED_SAMPLES: usize = 100;
    let mut uncached_us = Vec::with_capacity(UNCACHED_SAMPLES);
    for i in 0..UNCACHED_SAMPLES {
        let label = format!(
            "تطبيق تحسينات الألعاب والأمان (دفعة رقم {}) - المعالج: {:.1}% | الذاكرة: {:.2} جيجابايت",
            i,
            (i % 100) as f32 * 0.85,
            6.0 + (i as f32) * 0.03
        );
        let paragraph = format!(
            "تقوم الأداة بإنشاء لقطة احتياطية تلقائياً قبل تعديل مفاتيح السجل أو الخدمات في الدورة {} لضمان الاسترجاع الآمن.",
            i
        );
        let start = Instant::now();
        let shaped = shape_arabic(&label);
        let wrapped = shape_arabic_wrapped(&paragraph, 52);
        uncached_us.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        assert!(!shaped.is_empty());
        assert!(wrapped.lines().count() >= 2);
    }
    let uncached_metric =
        BenchmarkMetric::from_samples("gui_arabic_rtl_shaping_uncached", "gui", "us", &uncached_us);
    assert!(
        uncached_metric.p95 < 50_000.0,
        "Uncached Arabic RTL shaping p95 exceeded 50ms sanity ceiling: {:.2} us",
        uncached_metric.p95
    );

    let cached_label = "تطبيق التعديلات المختارة وحفظ لقطة الاسترجاع الآمن (وضع الألعاب)";
    let expected = shape_arabic(cached_label);
    assert!(!expected.is_empty());

    const CACHED_SAMPLES: usize = 200;
    let mut cached_us = Vec::with_capacity(CACHED_SAMPLES);
    for _ in 0..CACHED_SAMPLES {
        let start = Instant::now();
        let out = shape_arabic(cached_label);
        cached_us.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        assert_eq!(out, expected);
    }
    let cached_metric =
        BenchmarkMetric::from_samples("gui_arabic_rtl_shaping_cached", "gui", "us", &cached_us);
    assert!(
        cached_metric.p95 < 5_000.0,
        "Cached Arabic RTL shaping p95 exceeded 5ms sanity ceiling: {:.2} us",
        cached_metric.p95
    );

    println!(
        "[PERF][GUI] Arabic RTL shaping uncached ({}x): p50={:.1} µs, p95={:.1} µs, max={:.1} µs | \
         cached ({}x): p50={:.1} µs, p95={:.1} µs",
        UNCACHED_SAMPLES,
        uncached_metric.p50,
        uncached_metric.p95,
        uncached_metric.max,
        CACHED_SAMPLES,
        cached_metric.p50,
        cached_metric.p95
    );

    record_metrics(&[uncached_metric, cached_metric]);
}

#[test]
fn test_headless_gui_idle_repaint_behavior() {
    let mut app = TweakToolApp::default();
    app.set_lang(AppLang::English);
    app.set_active_tab(ActiveTab::Security);
    let ctx = egui::Context::default();
    install_steady_state_windows_fonts(&ctx);

    // Wait (bounded) for initial background startup probes to finish so the UI enters steady-state idle.
    let settle_deadline = Instant::now() + Duration::from_secs(15);
    let mut sim_time = 0.0f64;
    let mut settled = false;
    while Instant::now() < settle_deadline {
        sim_time += 0.05;
        let out = ctx.run(headless_raw_input(sim_time), |ctx| {
            app.render_ui(ctx);
        });
        let delay = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::ZERO);
        if delay >= Duration::from_secs(1) {
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    assert!(settled, "GUI did not reach idle within the settle window");

    // Run 2 extra settle frames after probes complete so egui layout converges
    for _ in 0..2 {
        sim_time += 0.05;
        let _ = ctx.run(headless_raw_input(sim_time), |ctx| {
            app.render_ui(ctx);
        });
    }

    const IDLE_FRAMES: usize = 20;
    let mut immediate_repaints = 0usize;
    let mut repaint_delays_ms = Vec::with_capacity(IDLE_FRAMES);
    let mut idle_frame_ms = Vec::with_capacity(IDLE_FRAMES);

    for _ in 0..IDLE_FRAMES {
        sim_time += 0.05;
        let start = Instant::now();
        let out = ctx.run(headless_raw_input(sim_time), |ctx| {
            app.render_ui(ctx);
        });
        idle_frame_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        assert!(!out.shapes.is_empty());

        let delay = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::ZERO);
        if delay.is_zero() {
            immediate_repaints += 1;
        }
        repaint_delays_ms.push(delay.as_secs_f64() * 1000.0);
    }

    let immediate_metric = BenchmarkMetric::from_samples(
        "gui_idle_immediate_repaints",
        "gui",
        "count",
        &[immediate_repaints as f64],
    );
    let delay_metric =
        BenchmarkMetric::from_samples("gui_idle_repaint_delay", "gui", "ms", &repaint_delays_ms);
    let frame_metric =
        BenchmarkMetric::from_samples("gui_idle_frame_latency", "gui", "ms", &idle_frame_ms);

    println!(
        "[PERF][GUI] Idle steady-state ({} frames, settled={}): immediate_repaints={}, \
         repaint_delay p50={:.1} ms, frame p50={:.2} ms, p95={:.2} ms",
        IDLE_FRAMES,
        settled,
        immediate_repaints,
        delay_metric.p50,
        frame_metric.p50,
        frame_metric.p95
    );

    assert!(
        immediate_repaints <= 1,
        "Steady-state idle GUI must not spam immediate repaints (got {} / {})",
        immediate_repaints,
        IDLE_FRAMES
    );
    assert!(
        frame_metric.max < 2_000.0,
        "Idle GUI frame exceeded 2s sanity ceiling: {:.2} ms",
        frame_metric.max
    );

    record_metrics(&[immediate_metric, delay_metric, frame_metric]);
}
