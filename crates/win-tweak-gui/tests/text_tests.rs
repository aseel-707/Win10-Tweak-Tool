#[cfg(test)]
mod tests {
    use eframe::egui;
    use std::time::{Duration, Instant};
    use win_tweak_gui::bidi::{shape_arabic, shape_arabic_wrapped};
    use win_tweak_gui::{is_compact_viewport, ActiveTab, AppLang, TweakToolApp};

    #[test]
    fn test_arabic_reshaping_and_bidi() {
        let sample1 = "تطبيق التعديلات المختارة";
        let res1 = shape_arabic(sample1);
        assert!(!res1.is_empty());
        println!("Sample 1: '{}' -> '{}'", sample1, res1);

        let sample2 = "🚀 أداة تحسين ويندوز 10 و 11 (نسخة Rust الأصلية)";
        let res2 = shape_arabic(sample2);
        assert!(!res2.is_empty());
        println!("Sample 2: '{}' -> '{}'", sample2, res2);

        let sample3 = "الأمان والخصوصية";
        let res3 = shape_arabic(sample3);
        assert!(!res3.is_empty());
        println!("Sample 3: '{}' -> '{}'", sample3, res3);
    }

    #[test]
    fn test_rtl_layout_in_egui() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut val = true;
                    let resp = ui.checkbox(&mut val, shape_arabic("الخصوصية والأداء الأساسي"));
                    assert!(resp.rect.width() > 0.0);
                });
            });
        });
    }

    #[test]
    fn test_bidi_parentheses_and_brackets_not_inverted() {
        // Test pure Arabic with parentheses
        let ar_parens = shape_arabic("حظر البرامج (غير الموثوقة)");
        println!("ar_parens: {}", ar_parens);
        // Test mixed Arabic + English with parentheses
        let mixed_parens = shape_arabic("🚀 أداة تحسين ويندوز 10 و 11 (نسخة Rust الأصلية)");
        println!("mixed_parens: {}", mixed_parens);
        // Test tab badge with Arabic
        let badge = shape_arabic("🛡️ الأمان والخصوصية (5)");
        println!("tab_badge: {}", badge);
        // Test status badge
        let pass_badge = shape_arabic("[PASS - آمن للعب]");
        println!("pass_badge: {}", pass_badge);

        // In visual left-to-right order, an opening '(' must appear to the LEFT of its matching ')'
        // whenever they belong to the same pair!
        let check_paren_order = |s: &str, label: &str| {
            let open_pos = s
                .find('(')
                .unwrap_or_else(|| panic!("{}: missing '(' in {:?}", label, s));
            let close_pos = s
                .find(')')
                .unwrap_or_else(|| panic!("{}: missing ')' in {:?}", label, s));
            assert!(
                open_pos < close_pos,
                "{}: inverted parentheses in visual string {:?} (open={}, close={})",
                label,
                s,
                open_pos,
                close_pos
            );
        };
        check_paren_order(&ar_parens, "ar_parens");
        check_paren_order(&mixed_parens, "mixed_parens");
        check_paren_order(&badge, "tab_badge");

        let open_sq = pass_badge.find('[').unwrap();
        let close_sq = pass_badge.find(']').unwrap();
        assert!(
            open_sq < close_sq,
            "pass_badge: inverted brackets in {:?} (open={}, close={})",
            pass_badge,
            open_sq,
            close_sq
        );
    }

    #[test]
    fn test_shape_arabic_ascii_fast_path_and_cache_hit_latency() {
        let ascii_sample = "CPU: 14.2% | RAM: 8.4 / 16.0 GB (52%) | Selected: 12 tweaks";
        let ar_sample = "تطبيق التعديلات المختارة وحفظ لقطة الاسترجاع الآمن";

        // Warm up the Arabic cache entry once
        let expected_ar = shape_arabic(ar_sample);
        assert!(!expected_ar.is_empty());

        let t_ascii = Instant::now();
        for _ in 0..10_000 {
            let out = shape_arabic(ascii_sample);
            assert_eq!(out, ascii_sample);
        }
        let ascii_elapsed = t_ascii.elapsed();

        let t_ar = Instant::now();
        for _ in 0..10_000 {
            let out = shape_arabic(ar_sample);
            assert_eq!(out, expected_ar);
        }
        let ar_elapsed = t_ar.elapsed();

        println!(
            "shape_arabic 10,000 calls: ASCII fast-path = {:?}, Arabic cache-hit = {:?}",
            ascii_elapsed, ar_elapsed
        );
        assert!(
            ascii_elapsed < Duration::from_secs(2),
            "ASCII fast-path too slow: {:?}",
            ascii_elapsed
        );
        assert!(
            ar_elapsed < Duration::from_secs(2),
            "Arabic cache-hit too slow: {:?}",
            ar_elapsed
        );
    }

    #[test]
    fn test_shape_arabic_wrapped_repeated_frame_and_bounded_cache() {
        let paragraph = "تقوم الأداة بإنشاء لقطة احتياطية تلقائياً لكل مفتاح سجل أو خدمة قبل تعديلها لضمان إمكانية الاسترجاع الكامل بدون فقدان أي بيانات.";
        let first = shape_arabic_wrapped(paragraph, 55);
        assert!(first.lines().count() >= 2);

        let t_repeat = Instant::now();
        for _ in 0..1_000 {
            let out = shape_arabic_wrapped(paragraph, 55);
            assert_eq!(out, first);
        }
        let repeat_elapsed = t_repeat.elapsed();
        println!(
            "shape_arabic_wrapped 1,000 repeated cache-hit calls = {:?}",
            repeat_elapsed
        );
        assert!(
            repeat_elapsed < Duration::from_secs(2),
            "shape_arabic_wrapped repeated cache-hit too slow: {:?}",
            repeat_elapsed
        );

        // Stress bounded caches with 5,000 unique dynamic telemetry strings
        let t_stress = Instant::now();
        for i in 0..5_000 {
            let dynamic_tel = format!(
                "الذاكرة: {:.2} / 32.00 جيجابايت | المعالج: {:.1}% | دورة {}",
                4.0 + (i as f32) * 0.001,
                (i % 100) as f32 * 0.7,
                i
            );
            let s1 = shape_arabic(&dynamic_tel);
            assert!(!s1.is_empty());
            let s2 = shape_arabic_wrapped(&dynamic_tel, 44);
            assert!(!s2.is_empty());
        }
        let stress_elapsed = t_stress.elapsed();
        println!(
            "Bounded cache stress (5,000 unique dynamic strings x2) = {:?}",
            stress_elapsed
        );
        assert!(
            stress_elapsed < Duration::from_secs(15),
            "Bounded cache stress took too long: {:?}",
            stress_elapsed
        );
    }

    fn collect_text_shapes<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::epaint::TextShape>) {
        match shape {
            egui::Shape::Text(ts) => out.push(ts),
            egui::Shape::Vec(v) => {
                for s in v {
                    collect_text_shapes(s, out);
                }
            }
            _ => {}
        }
    }

    fn find_text_center_filtered(
        shapes: &[egui::epaint::ClippedShape],
        needle: &str,
        x_bounds: Option<(f32, f32)>,
    ) -> Option<egui::Pos2> {
        let mut texts = Vec::new();
        for clipped in shapes {
            collect_text_shapes(&clipped.shape, &mut texts);
        }
        texts
            .into_iter()
            .find(|ts| {
                let center = ts.visual_bounding_rect().center();
                let x_ok = match x_bounds {
                    Some((min_x, max_x)) => center.x >= min_x && center.x <= max_x,
                    None => true,
                };
                x_ok && ts.galley.text().contains(needle)
            })
            .map(|ts| ts.visual_bounding_rect().center())
    }

    fn click_point(
        ctx: &egui::Context,
        app: &mut TweakToolApp,
        size: egui::Vec2,
        pos: egui::Pos2,
    ) -> egui::FullOutput {
        let press = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(press, |ctx| app.render_ui(ctx));

        let release = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        ctx.run(release, |ctx| app.render_ui(ctx))
    }

    #[test]
    fn test_headless_render_ui_frame_times_all_tabs_and_apps_no_stall() {
        let mut app = TweakToolApp::default();
        let ctx = egui::Context::default();
        let size = egui::vec2(1040.0, 720.0);
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };

        // Warm up initial frames: in default Arabic mode, the category sidebar must dock to the right edge
        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
        let ar_sidebar_bounds = Some((size.x - 260.0, size.x));
        let ar_gaming = shape_arabic("الألعاب");
        assert!(
            find_text_center_filtered(&out.shapes, &ar_gaming, ar_sidebar_bounds).is_some(),
            "Arabic sidebar tab must render on the right edge (x >= {})",
            size.x - 260.0
        );

        // Toggle to English and verify sidebar mirrors to the left edge
        let en_pos = find_text_center_filtered(&out.shapes, "English", None)
            .expect("English toggle button must be rendered");
        let mut last_out = click_point(&ctx, &mut app, size, en_pos);

        let tab_needles = [
            "Security & Privacy",
            "Gaming & Boost",
            "CPU Tuning",
            "Disk & Cache",
            "Network & DNS",
            "Windows 11 UI",
            "Deep Debloat",
            "App Manager",
            "Startup & Services",
            "System Repair",
            "Hardening & ASR",
            "Snapshots & Rollback",
        ];

        let en_sidebar_bounds = Some((0.0, 260.0));
        let all_tabs_start = Instant::now();
        for needle in tab_needles {
            let pos = find_text_center_filtered(&last_out.shapes, needle, en_sidebar_bounds)
                .unwrap_or_else(|| {
                    panic!("Sidebar tab '{}' must be rendered on left edge", needle)
                });
            let _ = click_point(&ctx, &mut app, size, pos);
            let frame_start = Instant::now();
            last_out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
            let frame_elapsed = frame_start.elapsed();
            assert!(
                !last_out.shapes.is_empty(),
                "Expected non-empty UI shapes on tab '{}'",
                needle
            );
            assert!(
                frame_elapsed < Duration::from_secs(2),
                "Tab '{}' frame render stalled: {:?}",
                needle,
                frame_elapsed
            );
        }
        let all_tabs_elapsed = all_tabs_start.elapsed();
        println!("Rendered all 12 tabs headlessly in {:?}", all_tabs_elapsed);

        // Specifically verify Apps tab does NOT stall across 15 consecutive frames (WinGet probe is async/cached)
        let apps_pos =
            find_text_center_filtered(&last_out.shapes, "App Manager", en_sidebar_bounds)
                .expect("App Manager sidebar tab must be rendered");
        let _ = click_point(&ctx, &mut app, size, apps_pos);

        let apps_start = Instant::now();
        for _ in 0..15 {
            let out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
            assert!(!out.shapes.is_empty());
        }
        let apps_elapsed = apps_start.elapsed();
        println!(
            "Apps tab 15 consecutive frames = {:?} ({:?}/frame)",
            apps_elapsed,
            apps_elapsed / 15
        );
        assert!(
            apps_elapsed < Duration::from_secs(3),
            "Apps tab appears to stall per-frame (WinGet probe not cached/async): {:?}",
            apps_elapsed
        );
    }

    #[test]
    fn test_latency_rating_labels_bilingual() {
        use win_tweak_core::LatencyRating;
        use win_tweak_gui::a11y::contains_arabic_presentation_forms;
        use win_tweak_gui::{latency_rating_label, AppLang};

        let cases = [
            (LatencyRating::Optimal, "Optimal", "ممتاز"),
            (LatencyRating::Good, "Good", "جيد"),
            (LatencyRating::Acceptable, "Acceptable", "مقبول"),
            (LatencyRating::HighLatency, "High Latency", "تأخير مرتفع"),
            (LatencyRating::SevereStutter, "Severe Stutter", "تقطيع شديد"),
        ];

        for (rating, expected_en, expected_ar) in cases {
            let en = latency_rating_label(AppLang::English, &rating);
            assert_eq!(en.logical(), expected_en);
            assert_eq!(en.visual(), expected_en);

            let ar = latency_rating_label(AppLang::Arabic, &rating);
            assert_eq!(ar.logical(), expected_ar);
            assert!(!contains_arabic_presentation_forms(ar.logical()));
            assert!(contains_arabic_presentation_forms(ar.visual()));
        }
    }

    #[test]
    fn test_format_cpu_banner_bilingual() {
        use win_tweak_core::{CpuArchitectureInfo, CpuVendor, HardwareProfile, SystemCapabilities};
        use win_tweak_gui::{format_cpu_banner, AppLang};

        let base_sys = SystemCapabilities {
            total_ram_mb: 32768,
            total_ram_gb: 32.0,
            is_laptop: false,
            is_on_battery: false,
            windows_build: 22631,
            is_windows_11: true,
        };

        let hybrid = HardwareProfile {
            cpu: CpuArchitectureInfo {
                vendor: CpuVendor::Intel,
                brand_name: "Intel Core i9-14900K".to_string(),
                logical_cores: 32,
                physical_cores: 24,
                is_intel_hybrid: true,
                p_cores: 8,
                e_cores: 16,
                is_amd_x3d: false,
                l3_cache_kb: 36864,
            },
            system: base_sys.clone(),
        };
        assert_eq!(
            format_cpu_banner(&hybrid, AppLang::English),
            "Intel Hybrid (P: 8, E: 16)"
        );
        assert_eq!(
            format_cpu_banner(&hybrid, AppLang::Arabic),
            "معالج Intel هجين (P: 8, E: 16)"
        );

        let x3d = HardwareProfile {
            cpu: CpuArchitectureInfo {
                vendor: CpuVendor::Amd,
                brand_name: "AMD Ryzen 7 7800X3D".to_string(),
                logical_cores: 16,
                physical_cores: 8,
                is_intel_hybrid: false,
                p_cores: 0,
                e_cores: 0,
                is_amd_x3d: true,
                l3_cache_kb: 98304,
            },
            system: base_sys.clone(),
        };
        assert_eq!(
            format_cpu_banner(&x3d, AppLang::English),
            "AMD 3D V-Cache (Gaming)"
        );
        assert_eq!(
            format_cpu_banner(&x3d, AppLang::Arabic),
            "معالج AMD 3D V-Cache (للألعاب)"
        );

        let fallback = HardwareProfile {
            cpu: CpuArchitectureInfo {
                vendor: CpuVendor::Amd,
                brand_name: String::new(),
                logical_cores: 12,
                physical_cores: 6,
                is_intel_hybrid: false,
                p_cores: 0,
                e_cores: 0,
                is_amd_x3d: false,
                l3_cache_kb: 32768,
            },
            system: base_sys,
        };
        assert_eq!(
            format_cpu_banner(&fallback, AppLang::English),
            "AMD (12 Cores)"
        );
        assert_eq!(
            format_cpu_banner(&fallback, AppLang::Arabic),
            "AMD (12 نواة)"
        );
    }

    #[test]
    fn test_anticheat_check_item_serde_defaults_for_legacy_json() {
        use win_tweak_core::anticheat::{AntiCheatCheckItem, ComplianceStatus};

        let legacy_json = r#"{
            "id": "secure_boot",
            "name": "UEFI SecureBoot",
            "status": "Compliant",
            "current_value": "Enabled (1)",
            "requirement": "Required on Windows 11",
            "details_ar": "مفعّل",
            "details_en": "Enabled"
        }"#;

        let item: AntiCheatCheckItem =
            serde_json::from_str(legacy_json).expect("Legacy JSON without *_ar fields must parse");
        assert_eq!(item.status, ComplianceStatus::Compliant);
        assert_eq!(item.current_value, "Enabled (1)");
        assert!(item.current_value_ar.is_empty());
        assert_eq!(item.requirement, "Required on Windows 11");
        assert!(item.requirement_ar.is_empty());
    }

    #[test]
    fn test_rtl_mirroring_live_switch_and_multi_resolution_scaling() {
        let mut app = TweakToolApp::default();
        app.set_active_tab(ActiveTab::Restore);

        let viewports = [
            (1024.0_f32, 768.0_f32),
            (1280.0_f32, 720.0_f32),
            (1366.0_f32, 768.0_f32),
            (1920.0_f32, 1080.0_f32),
            (2560.0_f32, 1440.0_f32),
        ];
        let scales = [1.0_f32, 1.25_f32, 1.5_f32, 2.0_f32];
        let ar_security = shape_arabic("الأمان");
        let ar_gaming = shape_arabic("الألعاب");
        let mut was_compact = false;

        for (w, h) in viewports {
            for scale in scales {
                let ctx = egui::Context::default();
                let logical_size = egui::vec2(w / scale, h / scale);
                let is_compact = is_compact_viewport(logical_size);
                let mut raw_input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, logical_size)),
                    ..Default::default()
                };

                // Supply native DPI as the window integration does. A queued
                // zoom change would overwrite the first frame's screen rect.
                raw_input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .expect("root viewport must be present")
                    .native_pixels_per_point = Some(scale);

                // Arabic RTL: sidebar sits on right edge
                app.set_lang(AppLang::Arabic);
                let _ = ctx.run(raw_input.clone(), |ctx| {
                    assert_eq!(ctx.pixels_per_point(), scale);
                    assert_eq!(ctx.screen_rect().size(), logical_size);
                    app.render_ui(ctx);
                });
                if is_compact {
                    if !was_compact {
                        assert!(
                            !app.is_sidebar_open(),
                            "Compact viewport must auto-collapse sidebar on entry at {}x{} @ {}x",
                            w,
                            h,
                            scale
                        );
                    }
                    // Explicitly open the sidebar in compact mode to verify RTL/LTR edge docking
                    app.set_sidebar_open(true);
                    let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                }
                was_compact = is_compact;
                let out_ar = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                assert!(!out_ar.shapes.is_empty());
                if logical_size.x >= 500.0 {
                    let right_edge = Some((logical_size.x - 380.0, logical_size.x));
                    assert!(
                        find_text_center_filtered(&out_ar.shapes, &ar_gaming, right_edge)
                            .or_else(|| {
                                find_text_center_filtered(&out_ar.shapes, &ar_security, right_edge)
                            })
                            .is_some(),
                        "Arabic sidebar must dock on right edge at {}x{} @ {}x",
                        w,
                        h,
                        scale
                    );
                }

                // Live switch to English LTR: sidebar moves to left edge
                app.set_lang(AppLang::English);
                let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                let out_en = ctx.run(raw_input, |ctx| app.render_ui(ctx));
                assert!(!out_en.shapes.is_empty());
                if logical_size.x >= 500.0 {
                    assert!(
                        find_text_center_filtered(
                            &out_en.shapes,
                            "Gaming & Boost",
                            Some((0.0, 380.0)),
                        )
                        .is_some(),
                        "English sidebar must dock on left edge at {}x{} @ {}x",
                        w,
                        h,
                        scale
                    );
                }
            }
        }
    }
}
