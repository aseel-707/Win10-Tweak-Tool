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
fn test_dpi_matrix_and_compact_sidebar_preserve_landmarks_and_logical_arabic() {
    use win_tweak_gui::{is_compact_viewport, AppTheme};

    let mut app = TweakToolApp::default();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();

    let resolutions = [
        (1024.0_f32, 768.0_f32),
        (1280.0, 720.0),
        (1366.0, 768.0),
        (1920.0, 1080.0),
        (2560.0, 1440.0),
    ];
    let scales = [1.0_f32, 1.25, 1.5, 2.0];
    let themes = [
        AppTheme::DarkObsidian,
        AppTheme::MidnightOled,
        AppTheme::CyberNeon,
    ];

    for (phys_w, phys_h) in resolutions {
        for scale in scales {
            let logical_size = egui::vec2(phys_w / scale, phys_h / scale);
            let mut raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, logical_size)),
                ..Default::default()
            };
            raw_input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(scale);

            for theme in themes {
                app.set_theme(theme);
                for lang in [AppLang::English, AppLang::Arabic] {
                    app.set_lang(lang);
                    app.set_active_tab(ActiveTab::Gaming);

                    // Warmup frame then assertion frame
                    let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                    let out = ctx.run(raw_input.clone(), |ctx| {
                        assert!((ctx.pixels_per_point() - scale).abs() < f32::EPSILON);
                        assert_eq!(ctx.screen_rect().size(), logical_size);
                        app.render_ui(ctx);
                    });

                    let expect_compact = is_compact_viewport(logical_size);
                    if expect_compact {
                        assert!(
                            !app.is_sidebar_open(),
                            "Sidebar should auto-collapse on compact viewport {}x{}@{}% ({:?})",
                            phys_w,
                            phys_h,
                            (scale * 100.0) as u32,
                            lang
                        );
                    }

                    let update = out
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("AccessKit TreeUpdate must be generated");
                    let nodes = node_map(update);
                    let root_id = update
                        .tree
                        .as_ref()
                        .map(|t| t.root)
                        .expect("AccessKit update must include tree root");
                    let mut reachable = HashSet::new();
                    collect_descendants(root_id, &nodes, &mut reachable);

                    let find_by_role = |role: Role| -> Vec<(NodeId, &Node)> {
                        update
                            .nodes
                            .iter()
                            .filter(|(_, n)| n.role() == role)
                            .map(|(id, n)| (*id, n))
                            .collect()
                    };

                    let banners = find_by_role(Role::Banner);
                    let navs = find_by_role(Role::Navigation);
                    let tablists = find_by_role(Role::TabList);
                    let mains = find_by_role(Role::Main);
                    let toolbars = find_by_role(Role::Toolbar);

                    assert_eq!(banners.len(), 1);
                    assert_eq!(navs.len(), 1);
                    assert_eq!(tablists.len(), 1);
                    assert_eq!(mains.len(), 1);
                    assert_eq!(toolbars.len(), 1);
                    assert!(reachable.contains(&banners[0].0));
                    assert!(reachable.contains(&navs[0].0));
                    assert!(navs[0].1.children().contains(&tablists[0].0));
                    assert!(reachable.contains(&mains[0].0));
                    assert!(reachable.contains(&toolbars[0].0));

                    if lang == AppLang::Arabic {
                        for (id, node) in &update.nodes {
                            if let Some(name) = node.name() {
                                assert!(
                                    !contains_arabic_presentation_forms(name),
                                    "AccessKit node {:?} leaked presentation forms in name {:?} at {}x{}@{}%",
                                    id,
                                    name,
                                    phys_w,
                                    phys_h,
                                    (scale * 100.0) as u32
                                );
                            }
                            if let Some(desc) = node.description() {
                                assert!(
                                    !contains_arabic_presentation_forms(desc),
                                    "AccessKit node {:?} leaked presentation forms in desc {:?} at {}x{}@{}%",
                                    id,
                                    desc,
                                    phys_w,
                                    phys_h,
                                    (scale * 100.0) as u32
                                );
                            }
                        }
                    }

                    // In compact mode, verify toggling sidebar open restores all 12 Role::Tab nodes inside TabList
                    if expect_compact && theme == AppTheme::DarkObsidian {
                        app.set_sidebar_open(true);
                        let _ = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                        let open_out = ctx.run(raw_input.clone(), |ctx| app.render_ui(ctx));
                        let open_update = open_out
                            .platform_output
                            .accesskit_update
                            .as_ref()
                            .expect("AccessKit update expected when compact sidebar is opened");
                        let tab_count = open_update
                            .nodes
                            .iter()
                            .filter(|(_, n)| n.role() == Role::Tab)
                            .count();
                        assert_eq!(
                            tab_count, 12,
                            "Opening compact sidebar must expose all 12 Role::Tab nodes"
                        );
                        app.set_sidebar_open(false);
                    }
                }
            }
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
