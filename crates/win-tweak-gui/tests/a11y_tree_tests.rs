use std::collections::{HashMap, HashSet};

use eframe::egui;
use eframe::egui::accesskit::{Live, Node, NodeId, Role, TreeUpdate};
use win_tweak_gui::a11y::contains_arabic_presentation_forms;
use win_tweak_gui::{ActiveTab, AppLang, RiskFilter, TweakToolApp};

const ALL_TABS: [ActiveTab; 12] = [
    ActiveTab::Security,
    ActiveTab::Gaming,
    ActiveTab::CpuTune,
    ActiveTab::Cleanup,
    ActiveTab::Network,
    ActiveTab::Win11Ui,
    ActiveTab::Debloat,
    ActiveTab::Apps,
    ActiveTab::Startup,
    ActiveTab::Repair,
    ActiveTab::Hardening,
    ActiveTab::Restore,
];

fn test_raw_input() -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1080.0, 760.0),
        )),
        ..Default::default()
    }
}

fn render_with_accesskit(ctx: &egui::Context, app: &mut TweakToolApp) -> egui::FullOutput {
    ctx.enable_accesskit();
    ctx.run(test_raw_input(), |ctx| {
        app.render_ui(ctx);
    })
}

fn node_map(update: &TreeUpdate) -> HashMap<NodeId, &Node> {
    update.nodes.iter().map(|(id, node)| (*id, node)).collect()
}

fn collect_descendants(root: NodeId, nodes: &HashMap<NodeId, &Node>, out: &mut HashSet<NodeId>) {
    if !out.insert(root) {
        return;
    }
    if let Some(node) = nodes.get(&root) {
        for child_id in node.children() {
            collect_descendants(*child_id, nodes, out);
        }
    }
}

fn collect_visual_text(shape: &egui::Shape, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(ts) => out.push(ts.galley.text().to_string()),
        egui::Shape::Vec(v) => {
            for s in v {
                collect_visual_text(s, out);
            }
        }
        _ => {}
    }
}

#[test]
fn test_landmarks_tab_roles_and_logical_arabic_across_all_12_tabs() {
    let mut app = TweakToolApp::default();
    let ctx = egui::Context::default();

    for lang in [AppLang::English, AppLang::Arabic] {
        app.set_lang(lang);
        for tab in ALL_TABS {
            app.set_active_tab(tab);
            let out = render_with_accesskit(&ctx, &mut app);
            let update = out
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("AccessKit TreeUpdate must be generated when enabled");
            let nodes = node_map(update);

            let root_id = update
                .tree
                .as_ref()
                .map(|t| t.root)
                .expect("Initial or full AccessKit update should include tree root");
            let mut reachable = HashSet::new();
            collect_descendants(root_id, &nodes, &mut reachable);

            // Verify all semantic landmarks exist and are attached to the accessibility tree
            let find_by_role = |role: Role| -> Vec<(NodeId, &Node)> {
                update
                    .nodes
                    .iter()
                    .filter(|(_, n)| n.role() == role)
                    .map(|(id, n)| (*id, n))
                    .collect()
            };

            let banners = find_by_role(Role::Banner);
            assert_eq!(
                banners.len(),
                1,
                "Expected exactly 1 Banner landmark on {:?} ({:?})",
                tab,
                lang
            );
            assert!(reachable.contains(&banners[0].0));

            let navs = find_by_role(Role::Navigation);
            assert_eq!(
                navs.len(),
                1,
                "Expected exactly 1 Navigation landmark on {:?} ({:?})",
                tab,
                lang
            );
            assert!(reachable.contains(&navs[0].0));

            let tablists = find_by_role(Role::TabList);
            assert_eq!(
                tablists.len(),
                1,
                "Expected exactly 1 TabList on {:?} ({:?})",
                tab,
                lang
            );
            assert!(
                navs[0].1.children().contains(&tablists[0].0),
                "TabList must be a child of Navigation landmark"
            );

            let mains = find_by_role(Role::Main);
            assert_eq!(
                mains.len(),
                1,
                "Expected exactly 1 Main landmark on {:?} ({:?})",
                tab,
                lang
            );
            assert!(reachable.contains(&mains[0].0));

            let toolbars = find_by_role(Role::Toolbar);
            assert_eq!(
                toolbars.len(),
                1,
                "Expected exactly 1 Toolbar landmark on {:?} ({:?})",
                tab,
                lang
            );
            assert!(reachable.contains(&toolbars[0].0));

            // Verify all 12 tabs have Role::Tab inside TabList and exactly one is selected
            let tab_nodes = find_by_role(Role::Tab);
            assert_eq!(
                tab_nodes.len(),
                12,
                "Expected 12 Tab nodes on {:?} ({:?})",
                tab,
                lang
            );
            let mut selected_count = 0usize;
            for (tab_id, tab_node) in &tab_nodes {
                assert!(
                    tablists[0].1.children().contains(tab_id),
                    "Every Tab must be a child of TabList"
                );
                let name = tab_node.name().unwrap_or("");
                assert!(!name.trim().is_empty(), "Tab name must be non-empty");
                if tab_node.is_selected() == Some(true) {
                    selected_count += 1;
                    assert!(
                        name.contains(tab.title(lang)),
                        "Selected tab name {:?} should contain logical title {:?}",
                        name,
                        tab.title(lang)
                    );
                }
            }
            assert_eq!(
                selected_count, 1,
                "Exactly one Tab must be selected on {:?} ({:?})",
                tab, lang
            );

            // Verify every interactive button has a non-empty accessible name
            for (_, btn_node) in find_by_role(Role::Button) {
                let name = btn_node.name().unwrap_or("");
                assert!(
                    !name.trim().is_empty(),
                    "Button must have a non-empty accessible name on {:?} ({:?})",
                    tab,
                    lang
                );
            }

            // In Arabic mode: zero Presentation Forms in AccessKit names/descriptions,
            // while visual shapes still contain shaped Arabic presentation forms.
            if lang == AppLang::Arabic {
                for (id, node) in &update.nodes {
                    if let Some(name) = node.name() {
                        assert!(
                            !contains_arabic_presentation_forms(name),
                            "AccessKit node {:?} ({:?}) exposed shaped Arabic presentation forms in name {:?} on {:?}",
                            id,
                            node.role(),
                            name,
                            tab
                        );
                    }
                    if let Some(desc) = node.description() {
                        assert!(
                            !contains_arabic_presentation_forms(desc),
                            "AccessKit node {:?} ({:?}) exposed shaped Arabic presentation forms in description {:?} on {:?}",
                            id,
                            node.role(),
                            desc,
                            tab
                        );
                    }
                }

                let mut visual_texts = Vec::new();
                for clipped in &out.shapes {
                    collect_visual_text(&clipped.shape, &mut visual_texts);
                }
                assert!(
                    visual_texts
                        .iter()
                        .any(|t| contains_arabic_presentation_forms(t)),
                    "Visual rendering on {:?} must preserve shaped Arabic text",
                    tab
                );
            }
        }
    }
}

#[test]
fn test_tweak_card_groups_expose_checkbox_and_badge_descriptions() {
    let mut app = TweakToolApp::default();
    let ctx = egui::Context::default();

    for lang in [AppLang::English, AppLang::Arabic] {
        app.set_lang(lang);
        app.set_active_tab(ActiveTab::Gaming);
        let out = render_with_accesskit(&ctx, &mut app);
        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit TreeUpdate must be present");
        let nodes = node_map(update);

        let groups: Vec<(NodeId, &Node)> = update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Group)
            .map(|(id, n)| (*id, n))
            .collect();
        assert!(
            !groups.is_empty(),
            "Gaming tab must render semantic Role::Group tweak cards ({:?})",
            lang
        );

        let expected_rev = match lang {
            AppLang::English => ("[Reversible]", "[Irreversible]"),
            AppLang::Arabic => ("[قابل للتراجع]", "[غير قابل للتراجع]"),
        };

        let mut verified_cards = 0usize;
        for (group_id, group_node) in groups {
            let group_name = group_node.name().unwrap_or("");
            assert!(!group_name.trim().is_empty(), "Group must have a name");
            if lang == AppLang::Arabic {
                assert!(!contains_arabic_presentation_forms(group_name));
            }

            let mut descendants = HashSet::new();
            collect_descendants(group_id, &nodes, &mut descendants);
            let checkboxes: Vec<&Node> = descendants
                .iter()
                .filter_map(|id| nodes.get(id).copied())
                .filter(|n| n.role() == Role::CheckBox)
                .collect();
            assert_eq!(
                checkboxes.len(),
                1,
                "Each tweak card Group ({:?}) must contain its CheckBox",
                group_name
            );

            let cb = checkboxes[0];
            let cb_name = cb.name().unwrap_or("");
            let cb_desc = cb.description().unwrap_or("");
            assert_eq!(cb_name, group_name);
            assert!(
                cb_desc.contains(expected_rev.0) || cb_desc.contains(expected_rev.1),
                "Checkbox description {:?} must include reversibility badge ({:?})",
                cb_desc,
                lang
            );
            if lang == AppLang::Arabic {
                assert!(!contains_arabic_presentation_forms(cb_name));
                assert!(!contains_arabic_presentation_forms(cb_desc));
            }
            verified_cards += 1;
        }
        assert!(
            verified_cards >= 5,
            "Expected multiple verified tweak cards"
        );
    }
}

#[test]
fn test_search_input_and_clear_icon_button_have_accessible_labels() {
    let mut app = TweakToolApp::default();
    let ctx = egui::Context::default();
    app.set_search_query("telemetry");

    for (lang, expected_clear) in [
        (AppLang::English, "Clear search"),
        (AppLang::Arabic, "مسح البحث"),
    ] {
        app.set_lang(lang);
        let out = render_with_accesskit(&ctx, &mut app);
        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit TreeUpdate must be present");

        let has_clear_btn = update
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Button && n.name() == Some(expected_clear));
        assert!(
            has_clear_btn,
            "Clear search icon button must expose accessible name {:?} in {:?}",
            expected_clear, lang
        );

        let has_raw_x_btn = update
            .nodes
            .iter()
            .any(|(_, n)| n.role() == Role::Button && n.name() == Some("✖"));
        assert!(
            !has_raw_x_btn,
            "Icon-only clear button must not expose raw '✖' symbol as its accessible name"
        );

        let has_named_search = update.nodes.iter().any(|(_, n)| {
            n.role() == Role::TextInput
                && n.name().is_some_and(|name| {
                    !name.trim().is_empty() && !contains_arabic_presentation_forms(name)
                })
        });
        assert!(
            has_named_search,
            "Search TextInput must have a non-empty logical accessible name in {:?}",
            lang
        );
    }
}

#[test]
fn test_status_live_region_roles_and_busy_repaint_deduplication() {
    let mut app = TweakToolApp::default();
    let ctx = egui::Context::default();

    // 1. Polite status update (Arabic)
    app.set_lang(AppLang::Arabic);
    let polite_ar = "جارٍ تطبيق التعديلات المختارة بأمان...";
    app.set_status(polite_ar, "Applying selected tweaks safely...", false);
    app.set_is_busy(true);

    let out1 = render_with_accesskit(&ctx, &mut app);
    let rev_after_polite = app.status_revision();
    let update1 = out1
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit TreeUpdate must be present");

    let (status_id_1, status_node_1) = update1
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Status)
        .expect("Normal status must expose Role::Status");
    assert_eq!(status_node_1.live(), Some(Live::Polite));
    assert!(status_node_1.is_live_atomic());
    assert_eq!(status_node_1.name(), Some(polite_ar));
    assert!(!contains_arabic_presentation_forms(
        status_node_1.name().unwrap()
    ));

    // 2. Simulate 10 consecutive 50 ms busy repaints with the same status message
    for _ in 0..10 {
        let out_rep = render_with_accesskit(&ctx, &mut app);
        assert_eq!(
            app.status_revision(),
            rev_after_polite,
            "Status revision must NOT increment during unchanged busy repaints"
        );
        let upd_rep = out_rep.platform_output.accesskit_update.as_ref().unwrap();
        let (sid, snode) = upd_rep
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Status)
            .expect("Status node must remain present");
        assert_eq!(
            sid, status_id_1,
            "Status node ID must stay stable across repaints"
        );
        assert_eq!(snode.live(), Some(Live::Polite));
        assert_eq!(snode.name(), Some(polite_ar));
    }

    // 3. Transition to an assertive error alert
    let error_ar = "فشل تطبيق التعديل: صلاحيات غير كافية.";
    app.set_status(error_ar, "Apply failed: insufficient privileges.", true);
    app.set_is_busy(false);

    let out_err = render_with_accesskit(&ctx, &mut app);
    let rev_after_error = app.status_revision();
    assert_eq!(
        rev_after_error,
        rev_after_polite + 1,
        "Status revision must increment exactly once on status/severity change"
    );

    let update_err = out_err
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit TreeUpdate must be present");
    let (alert_id, alert_node) = update_err
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Alert)
        .expect("Error status must expose Role::Alert");
    assert_eq!(
        alert_id, status_id_1,
        "Live status container ID should remain stable when switching Status -> Alert"
    );
    assert_eq!(alert_node.live(), Some(Live::Assertive));
    assert!(alert_node.is_live_atomic());
    assert_eq!(alert_node.name(), Some(error_ar));
    assert!(!contains_arabic_presentation_forms(
        alert_node.name().unwrap()
    ));

    // 4. Subsequent idle repaints with the same error do not bump revision
    for _ in 0..5 {
        let _ = render_with_accesskit(&ctx, &mut app);
        assert_eq!(
            app.status_revision(),
            rev_after_error,
            "Status revision must NOT increment during unchanged error repaints"
        );
    }
}

#[test]
fn test_tweak_card_descriptions_risk_filter_and_plan_review_modal() {
    let mut app = TweakToolApp::default();
    let ctx = egui::Context::default();

    for lang in [AppLang::English, AppLang::Arabic] {
        app.close_plan_preview();
        app.set_lang(lang);
        app.set_active_tab(ActiveTab::Gaming);
        app.set_risk_filter(RiskFilter::All);
        app.set_search_query("");

        let out = render_with_accesskit(&ctx, &mut app);
        let update = out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit TreeUpdate must be present");

        let expected_risk_tokens = match lang {
            AppLang::English => ["[Safe]", "[Caution]", "[Advanced]"],
            AppLang::Arabic => ["[آمن]", "[حذر]", "[متقدم]"],
        };
        let expected_restart = match lang {
            AppLang::English => "[Restart]",
            AppLang::Arabic => "[إعادة تشغيل]",
        };

        let mut saw_restart = false;
        for (_, node) in &update.nodes {
            if node.role() == Role::CheckBox {
                let desc = node.description().unwrap_or("");
                if desc.contains(" — ") {
                    assert!(
                        expected_risk_tokens.iter().any(|tok| desc.contains(tok)),
                        "Checkbox description {:?} must include risk tier badge ({:?})",
                        desc,
                        lang
                    );
                    if desc.contains(expected_restart) {
                        saw_restart = true;
                    }
                    if lang == AppLang::Arabic {
                        assert!(!contains_arabic_presentation_forms(desc));
                    }
                }
            }
        }
        assert!(
            saw_restart,
            "Gaming tab must include at least one restart-flagged tweak card ({:?})",
            lang
        );

        // Risk filter narrows Gaming tab to Advanced only (hags_boost)
        app.set_risk_filter(RiskFilter::Advanced);
        let filtered_out = render_with_accesskit(&ctx, &mut app);
        let filtered_update = filtered_out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit TreeUpdate must be present");
        let filtered_groups: Vec<&str> = filtered_update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Group)
            .filter_map(|(_, n)| n.name())
            .collect();
        assert_eq!(
            filtered_groups.len(),
            1,
            "Gaming tab with RiskFilter::Advanced should show only HAGS ({:?}): {:?}",
            lang,
            filtered_groups
        );

        // Search by description text across catalog
        app.set_risk_filter(RiskFilter::All);
        app.set_search_query("Controlled Folder Access");
        let search_out = render_with_accesskit(&ctx, &mut app);
        let search_update = search_out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit TreeUpdate must be present");
        let search_groups = search_update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Group)
            .count();
        assert!(
            search_groups >= 1,
            "Description search must match tweaks by description_en ({:?})",
            lang
        );

        // Open Plan Review modal with targeted advisories and restart items
        app.set_search_query("");
        app.set_selected_keys(
            ["gamemode", "hags_boost", "harden_ransomware"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        );
        app.open_plan_preview();
        assert!(app.is_plan_modal_open());

        let modal_out = render_with_accesskit(&ctx, &mut app);
        let modal_update = modal_out
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit TreeUpdate must be present");

        let expected_heading = match lang {
            AppLang::English => "Review Selected Changes",
            AppLang::Arabic => "مراجعة التعديلات المختارة",
        };
        let expected_cancel = match lang {
            AppLang::English => "Cancel",
            AppLang::Arabic => "إلغاء",
        };

        assert!(
            modal_update
                .nodes
                .iter()
                .any(|(_, n)| n.name() == Some(expected_heading)),
            "Plan review modal must expose heading {:?} ({:?})",
            expected_heading,
            lang
        );
        assert!(
            modal_update
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Button && n.name() == Some(expected_cancel)),
            "Plan review modal must expose Cancel button {:?} ({:?})",
            expected_cancel,
            lang
        );

        if lang == AppLang::Arabic {
            for (id, node) in &modal_update.nodes {
                if let Some(name) = node.name() {
                    assert!(
                        !contains_arabic_presentation_forms(name),
                        "Modal AccessKit node {:?} leaked presentation forms in name {:?}",
                        id,
                        name
                    );
                }
                if let Some(desc) = node.description() {
                    assert!(
                        !contains_arabic_presentation_forms(desc),
                        "Modal AccessKit node {:?} leaked presentation forms in desc {:?}",
                        id,
                        desc
                    );
                }
            }
        }
    }
}

#[test]
fn test_arabic_localization_theme_cpu_banner_diagnostics_anticheat_and_diff_a11y() {
    use win_tweak_core::anticheat::{AntiCheatCheckItem, AntiCheatComplianceReport};
    use win_tweak_core::models::{ProfileDiffReport, RegistryDiffItem};
    use win_tweak_core::network::DnsBenchmarkResult;
    use win_tweak_core::{
        ComplianceStatus, CpuArchitectureInfo, CpuVendor, DpcLatencyReport, HardwareProfile,
        LatencyRating, SystemCapabilities,
    };

    let mut app = TweakToolApp::default();
    let ctx = egui::Context::default();

    let hw = HardwareProfile {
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
        system: SystemCapabilities {
            total_ram_mb: 32768,
            total_ram_gb: 32.0,
            is_laptop: false,
            is_on_battery: false,
            windows_build: 22631,
            is_windows_11: true,
        },
    };
    app.set_cpu_banner_from_profile(&hw);
    // Install the fixture before the Security tab can start a real audit.
    app.set_anticheat_report(Some(AntiCheatComplianceReport {
        is_safe_to_play: true,
        is_fully_compliant: true,
        compliance_score: 100,
        supported_anticheats: vec!["Riot Vanguard".to_string()],
        checks: vec![
            AntiCheatCheckItem {
                id: "secure_boot".to_string(),
                name: "UEFI SecureBoot".to_string(),
                status: ComplianceStatus::Compliant,
                current_value: "Enabled (1)".to_string(),
                current_value_ar: "مفعّل (1)".to_string(),
                requirement: "Required on Windows 11".to_string(),
                requirement_ar: "مطلوب على Windows 11".to_string(),
                details_ar: "الإقلاع الآمن مفعّل.".to_string(),
                details_en: "SecureBoot is enabled.".to_string(),
            },
            AntiCheatCheckItem {
                id: "legacy_check".to_string(),
                name: "Legacy Check".to_string(),
                status: ComplianceStatus::Warning,
                current_value: "Fallback Value".to_string(),
                current_value_ar: String::new(),
                requirement: "Fallback Requirement".to_string(),
                requirement_ar: String::new(),
                details_ar: "تفاصيل الفحص القديم.".to_string(),
                details_en: "Legacy check details.".to_string(),
            },
        ],
        summary_ar: "النظام متوافق.".to_string(),
        summary_en: "System compliant.".to_string(),
        disclaimer_en: String::new(),
        disclaimer_ar: String::new(),
    }));

    // 1. Live switching CPU banner + Theme ComboBox value
    app.set_lang(AppLang::English);
    app.set_active_tab(ActiveTab::Security);
    let en_out = render_with_accesskit(&ctx, &mut app);
    let en_update = en_out.platform_output.accesskit_update.as_ref().unwrap();
    assert!(en_update.nodes.iter().any(|(_, n)| n
        .name()
        .is_some_and(|s| s.contains("Intel Hybrid (P: 8, E: 16)"))));
    assert!(en_update
        .nodes
        .iter()
        .any(|(_, n)| n.role() == Role::ComboBox && n.value() == Some("Dark Obsidian")));

    app.set_lang(AppLang::Arabic);
    let ar_out = render_with_accesskit(&ctx, &mut app);
    let ar_update = ar_out.platform_output.accesskit_update.as_ref().unwrap();
    assert!(ar_update.nodes.iter().any(|(_, n)| n
        .name()
        .is_some_and(|s| s.contains("معالج Intel هجين (P: 8, E: 16)"))));
    assert!(ar_update
        .nodes
        .iter()
        .any(|(_, n)| n.role() == Role::ComboBox && n.value() == Some("داكن أوبسيديان")));

    // 2. Anti-Cheat card Arabic fields + fallback when legacy *_ar fields are empty
    let ac_out = render_with_accesskit(&ctx, &mut app);
    let ac_update = ac_out.platform_output.accesskit_update.as_ref().unwrap();
    assert!(ac_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("مفعّل (1)")));
    assert!(ac_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("مطلوب على Windows 11")));
    assert!(ac_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("Fallback Value")));
    assert!(ac_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("Fallback Requirement")));

    // 3. DPC Latency rating, Max Spike, Avg in Gaming tab
    app.set_active_tab(ActiveTab::Gaming);
    app.set_dpc_report(Some(DpcLatencyReport {
        samples_count: 500,
        elapsed_ms: 500,
        max_latency_us: 1250.5,
        avg_latency_us: 320.2,
        rating: LatencyRating::HighLatency,
        responsiveness_score: 55,
        message_ar: "زمن الاستجابة مرتفع.".to_string(),
        message_en: "Latency is elevated.".to_string(),
    }));
    let dpc_out = render_with_accesskit(&ctx, &mut app);
    let dpc_update = dpc_out.platform_output.accesskit_update.as_ref().unwrap();
    assert!(dpc_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("التقييم: 55/100 (تأخير مرتفع)")));
    assert!(dpc_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("أقصى ارتفاع: 1250.5 µs")));
    assert!(dpc_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("المتوسط: 320.2 µs")));

    // 4. DNS Benchmark Offline in Network tab
    app.set_active_tab(ActiveTab::Network);
    app.set_dns_benchmarks(Some(vec![DnsBenchmarkResult {
        id: "dns_offline".to_string(),
        name: "Quad9 (9.9.9.9)".to_string(),
        primary_ip: "9.9.9.9".to_string(),
        ping_ms: None,
        reachable: false,
        supports_doh: true,
    }]));
    let dns_out = render_with_accesskit(&ctx, &mut app);
    let dns_update = dns_out.platform_output.accesskit_update.as_ref().unwrap();
    assert!(dns_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("Quad9 (9.9.9.9): غير متصل")));

    // 5. Profile Diff modal Arabic tokens
    app.open_profile_diff_report(ProfileDiffReport {
        profile_path: Some("sample_profile.json".to_string()),
        total_options: 2,
        checksum_verified: Some(true),
        expected_checksum: None,
        calculated_checksum: None,
        items: vec![
            RegistryDiffItem {
                tweak_key: "disable_telemetry".to_string(),
                path: "HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection".to_string(),
                name: String::new(),
                kind: "DWord".to_string(),
                current_value: None,
                proposed_value: serde_json::json!(0),
                will_change: true,
            },
            RegistryDiffItem {
                tweak_key: "game_mode".to_string(),
                path: "HKCU:\\Software\\Microsoft\\GameBar".to_string(),
                name: "AllowAutoGameMode".to_string(),
                kind: "DWord".to_string(),
                current_value: Some(serde_json::json!(1)),
                proposed_value: serde_json::json!(1),
                will_change: false,
            },
        ],
        changes_count: 1,
        unchanged_count: 1,
        uncovered_operations: Vec::new(),
    });
    let diff_out = render_with_accesskit(&ctx, &mut app);
    let diff_update = diff_out.platform_output.accesskit_update.as_ref().unwrap();
    assert!(diff_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("[تغيير]")));
    assert!(diff_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("[متطابق]")));
    assert!(diff_update
        .nodes
        .iter()
        .any(|(_, n)| n.name().is_some_and(|s| s.contains("<غير محدد>"))));
    assert!(diff_update
        .nodes
        .iter()
        .any(|(_, n)| n.name() == Some("(افتراضي)")));

    for (id, node) in &diff_update.nodes {
        if let Some(name) = node.name() {
            assert!(
                !contains_arabic_presentation_forms(name),
                "Profile diff AccessKit node {:?} leaked presentation forms in name {:?}",
                id,
                name
            );
        }
        if let Some(val) = node.value() {
            assert!(
                !contains_arabic_presentation_forms(val),
                "Profile diff AccessKit node {:?} leaked presentation forms in value {:?}",
                id,
                val
            );
        }
    }
}

#[test]
fn test_rtl_landmark_mirroring_and_modal_header_direction() {
    let mut app = TweakToolApp::default();
    let ctx = egui::Context::default();

    // Arabic mode: Navigation landmark docks on the right, Main landmark sits to its left
    app.set_lang(AppLang::Arabic);
    app.set_active_tab(ActiveTab::Security);
    let _ = render_with_accesskit(&ctx, &mut app);
    let out_ar = render_with_accesskit(&ctx, &mut app);
    let upd_ar = out_ar
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit TreeUpdate must be present");
    let nav_ar = upd_ar
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Navigation)
        .and_then(|(_, n)| n.bounds())
        .expect("Arabic Navigation landmark must expose bounds");
    let main_ar = upd_ar
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Main)
        .and_then(|(_, n)| n.bounds())
        .expect("Arabic Main landmark must expose bounds");
    assert!(
        nav_ar.x0 >= main_ar.x1 - 4.0,
        "In Arabic RTL mode, Navigation ({:?}) must dock to the right of Main ({:?})",
        nav_ar,
        main_ar
    );

    // English mode: Navigation landmark docks on the left, Main landmark sits to its right
    app.set_lang(AppLang::English);
    let _ = render_with_accesskit(&ctx, &mut app);
    let out_en = render_with_accesskit(&ctx, &mut app);
    let upd_en = out_en
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit TreeUpdate must be present");
    let nav_en = upd_en
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Navigation)
        .and_then(|(_, n)| n.bounds())
        .expect("English Navigation landmark must expose bounds");
    let main_en = upd_en
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Main)
        .and_then(|(_, n)| n.bounds())
        .expect("English Main landmark must expose bounds");
    assert!(
        nav_en.x1 <= main_en.x0 + 4.0,
        "In English LTR mode, Navigation ({:?}) must dock to the left of Main ({:?})",
        nav_en,
        main_en
    );
}
