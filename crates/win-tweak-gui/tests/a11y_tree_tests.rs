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

fn assert_no_arabic_presentation_forms_in_tree(update: &TreeUpdate, context: &str) {
    for (id, node) in &update.nodes {
        if let Some(name) = node.name() {
            assert!(
                !contains_arabic_presentation_forms(name),
                "AccessKit node {:?} ({:?}) leaked Arabic presentation forms in name {:?} ({})",
                id,
                node.role(),
                name,
                context
            );
        }
        if let Some(desc) = node.description() {
            assert!(
                !contains_arabic_presentation_forms(desc),
                "AccessKit node {:?} ({:?}) leaked Arabic presentation forms in description {:?} ({})",
                id,
                node.role(),
                desc,
                context
            );
        }
    }
}

#[test]
fn test_semantic_headings_and_levels_across_views_and_modals() {
    let mut app = TweakToolApp::new_without_background_workers();
    let ctx = egui::Context::default();

    for lang in [AppLang::English, AppLang::Arabic] {
        app.set_lang(lang);
        app.close_plan_preview();
        app.set_last_batch_result(None, false);

        // Main window title (level 1) + Snapshots view heading (level 2)
        app.set_active_tab(ActiveTab::Restore);
        let out = render_with_accesskit(&ctx, &mut app);
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let headings: Vec<(Option<usize>, &str)> = update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Heading)
            .map(|(_, n)| (n.level(), n.name().unwrap_or("")))
            .collect();
        assert!(
            headings
                .iter()
                .any(|(lvl, name)| *lvl == Some(1) && !name.trim().is_empty()),
            "Main window must expose a level-1 Heading ({:?}): {:?}",
            lang,
            headings
        );
        assert!(
            headings.iter().any(|(lvl, name)| *lvl == Some(2)
                && (name.contains("Snapshots") || name.contains("اللقطات"))),
            "Snapshots view must expose a level-2 Heading ({:?}): {:?}",
            lang,
            headings
        );
        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(update, "Restore headings");
        }

        // Startup (level 2)
        app.set_active_tab(ActiveTab::Startup);
        let out = render_with_accesskit(&ctx, &mut app);
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        assert!(
            update.nodes.iter().any(|(_, n)| n.role() == Role::Heading
                && n.level() == Some(2)
                && n.name()
                    .is_some_and(|s| s.contains("Startup") || s.contains("بدء التشغيل"))),
            "Startup tab must expose level-2 Heading ({:?})",
            lang
        );

        // Apps (level 2 + level 3 subsections)
        app.set_active_tab(ActiveTab::Apps);
        let out = render_with_accesskit(&ctx, &mut app);
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        assert!(
            update
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Heading && n.level() == Some(2)),
            "Apps tab must expose level-2 Heading ({:?})",
            lang
        );
        let level3_count = update
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Heading && n.level() == Some(3))
            .count();
        assert!(
            level3_count >= 2,
            "Apps tab must expose at least 2 level-3 subsection headings ({:?}), got {}",
            lang,
            level3_count
        );

        // Repair (level 2)
        app.set_active_tab(ActiveTab::Repair);
        let out = render_with_accesskit(&ctx, &mut app);
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        assert!(
            update.nodes.iter().any(|(_, n)| n.role() == Role::Heading
                && n.level() == Some(2)
                && n.name()
                    .is_some_and(|s| s.contains("Repair") || s.contains("إصلاح"))),
            "Repair tab must expose level-2 Heading ({:?})",
            lang
        );

        // Restore Confirm modal (level 2)
        app.open_restore_confirm_modal();
        let out = render_with_accesskit(&ctx, &mut app);
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        assert!(
            update.nodes.iter().any(|(_, n)| n.role() == Role::Heading
                && n.level() == Some(2)
                && n.name()
                    .is_some_and(|s| s.contains("Restore") || s.contains("استرجاع"))),
            "Restore Confirm modal must expose level-2 Heading ({:?})",
            lang
        );
        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(update, "Restore Confirm modal");
        }
    }
}

#[test]
fn test_status_live_region_node_id_stable_when_has_batch_errors_toggles_true() {
    use win_tweak_core::operations::{BatchItemStatus, BatchResult, BatchResultItem};

    let mut app = TweakToolApp::new_without_background_workers();
    let ctx = egui::Context::default();

    for lang in [AppLang::English, AppLang::Arabic] {
        app.set_lang(lang);
        app.set_last_batch_result(None, false);
        app.set_status("جاهز.", "Ready.", false);

        let out_ok = render_with_accesskit(&ctx, &mut app);
        let upd_ok = out_ok.platform_output.accesskit_update.as_ref().unwrap();
        let (status_id, status_node) = upd_ok
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Status)
            .expect("Initial status region must have Role::Status");
        assert_eq!(status_node.live(), Some(Live::Polite));
        let status_id = *status_id;

        // Transition to has_batch_errors == true (wraps status region in horizontal_wrapped)
        let failed_batch = BatchResult {
            success: false,
            results: vec![BatchResultItem {
                key: "gamemode".to_string(),
                status: BatchItemStatus::Failed,
                success: false,
                message: "Access is denied".to_string(),
                reversible: true,
                verified: false,
                block_cause: None,
            }],
            snapshot_path: None,
            message: "1 failed".to_string(),
            title: "Batch failed".to_string(),
            icon: "error".to_string(),
            verified_count: 0,
            blocked_count: 0,
            partial_rollback_key: None,
        };
        app.set_last_batch_result(Some(failed_batch), false);
        app.set_status(
            "فشل تنفيذ الدفعة (1 خطأ).",
            "Batch execution failed (1 error).",
            true,
        );

        let out_err = render_with_accesskit(&ctx, &mut app);
        let upd_err = out_err.platform_output.accesskit_update.as_ref().unwrap();
        let (alert_id, alert_node) = upd_err
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Alert)
            .expect("Batch error status must expose Role::Alert");
        assert_eq!(
            *alert_id, status_id,
            "Live-region NodeId must remain identical when has_batch_errors becomes true ({:?})",
            lang
        );
        assert_eq!(alert_node.live(), Some(Live::Assertive));
        assert!(alert_node.is_live_atomic());
        assert!(
            upd_err.nodes.iter().any(|(_, n)| n.role() == Role::Button
                && n.name().is_some_and(
                    |s| s.contains("View Batch Results") || s.contains("عرض نتائج الدفعة")
                )),
            "View Batch Results button must render when has_batch_errors is true ({:?})",
            lang
        );
        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(upd_err, "has_batch_errors == true");
        }
    }
}

#[test]
fn test_registry_diffs_and_batch_results_expose_semantic_table_roles() {
    use win_tweak_core::models::{ProfileDiffReport, RegistryDiffItem};
    use win_tweak_core::operations::{BatchItemStatus, BatchResult, BatchResultItem};

    let mut app = TweakToolApp::new_without_background_workers();
    let ctx = egui::Context::default();

    let diff_report = ProfileDiffReport {
        profile_path: None,
        total_options: 1,
        checksum_verified: None,
        expected_checksum: None,
        calculated_checksum: None,
        items: vec![RegistryDiffItem {
            tweak_key: "gamemode".to_string(),
            path: r"HKCU\Software\Microsoft\GameBar".to_string(),
            name: "AutoGameModeEnabled".to_string(),
            kind: "DWORD".to_string(),
            current_value: Some(serde_json::json!(0)),
            proposed_value: serde_json::json!(1),
            will_change: true,
        }],
        changes_count: 1,
        unchanged_count: 0,
        uncovered_operations: Vec::new(),
    };

    let batch_result = BatchResult {
        success: false,
        results: vec![
            BatchResultItem {
                key: "gamemode".to_string(),
                status: BatchItemStatus::Applied,
                success: true,
                message: "Applied successfully".to_string(),
                reversible: true,
                verified: true,
                block_cause: None,
            },
            BatchResultItem {
                key: "telemetry".to_string(),
                status: BatchItemStatus::Failed,
                success: false,
                message: "Access is denied".to_string(),
                reversible: true,
                verified: false,
                block_cause: None,
            },
        ],
        snapshot_path: None,
        message: "1 applied, 1 failed".to_string(),
        title: "Batch Execution Results".to_string(),
        icon: "warning".to_string(),
        verified_count: 1,
        blocked_count: 0,
        partial_rollback_key: None,
    };

    for lang in [AppLang::English, AppLang::Arabic] {
        app.set_lang(lang);

        // 1. Registry Diffs table inside Plan Review modal
        app.set_last_batch_result(None, false);
        app.open_plan_diffs_with_report(vec!["gamemode".to_string()], diff_report.clone());
        let out_diff = render_with_accesskit(&ctx, &mut app);
        let upd_diff = out_diff.platform_output.accesskit_update.as_ref().unwrap();

        let (_, diff_table) = upd_diff
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Table)
            .expect("Registry Diffs must expose Role::Table");
        assert_eq!(diff_table.row_count(), Some(2));
        assert_eq!(diff_table.column_count(), Some(4));

        let diff_rows = upd_diff
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Row)
            .count();
        assert_eq!(
            diff_rows, 2,
            "Expected header + 1 data row in Registry Diffs"
        );

        let diff_headers = upd_diff
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::ColumnHeader)
            .count();
        assert_eq!(
            diff_headers, 4,
            "Expected 4 ColumnHeaders in Registry Diffs"
        );

        let diff_cells = upd_diff
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Cell)
            .count();
        assert_eq!(diff_cells, 4, "Expected 4 data Cells in Registry Diffs");

        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(upd_diff, "Registry Diffs table");
        }

        // 2. Batch Execution Results table
        app.close_plan_preview();
        app.set_last_batch_result(Some(batch_result.clone()), true);
        let out_batch = render_with_accesskit(&ctx, &mut app);
        let upd_batch = out_batch.platform_output.accesskit_update.as_ref().unwrap();

        let (_, batch_table) = upd_batch
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Table)
            .expect("Batch Execution Results must expose Role::Table");
        assert_eq!(batch_table.row_count(), Some(3));
        assert_eq!(batch_table.column_count(), Some(3));

        let batch_headers = upd_batch
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::ColumnHeader)
            .count();
        assert_eq!(batch_headers, 3);

        let batch_cells = upd_batch
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Cell)
            .count();
        assert_eq!(batch_cells, 6);

        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(upd_batch, "Batch Results table");
        }
    }
}

#[test]
fn test_expandable_live_probe_details_and_checkbox_probe_summary() {
    use win_tweak_core::{TweakLiveState, TweakLiveStatus, TweakProbeEntry, TweakScope};

    let mut app = TweakToolApp::new_without_background_workers();
    let ctx = egui::Context::default();
    app.set_active_tab(ActiveTab::Gaming);
    app.set_risk_filter(RiskFilter::All);
    app.set_search_query("");

    let probe_detail = "AutoGameModeEnabled is disabled";
    let probe_target = r"HKCU\Software\Microsoft\GameBar\AutoGameModeEnabled";
    app.set_live_state(
        "gamemode",
        TweakLiveState {
            key: "gamemode".to_string(),
            status: TweakLiveStatus::Partial,
            scope: TweakScope::Hkcu,
            total_checks: 2,
            matched_checks: 1,
            mismatched_checks: 1,
            block_cause: None,
            detail: Some(probe_detail.to_string()),
            entries: vec![TweakProbeEntry {
                scope: "HKCU".to_string(),
                target: probe_target.to_string(),
                current: Some("0".to_string()),
                expected: "1".to_string(),
                matched: false,
            }],
        },
    );

    for lang in [AppLang::English, AppLang::Arabic] {
        app.set_lang(lang);
        app.set_probe_details_expanded("gamemode", false);

        let out_collapsed = render_with_accesskit(&ctx, &mut app);
        let upd_collapsed = out_collapsed
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap();

        // Checkbox description includes concise probe summary and detail
        let expected_probe_token = match lang {
            AppLang::English => "Probe 1/2 (HKCU)",
            AppLang::Arabic => "الفحص 1/2 (HKCU)",
        };
        assert!(
            upd_collapsed
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::CheckBox
                    && n.description().is_some_and(
                        |d| d.contains(expected_probe_token) && d.contains(probe_detail)
                    )),
            "Tweak checkbox description must include concise probe summary ({:?})",
            lang
        );

        // Disclosure toggle button exists with is_expanded() == Some(false)
        let toggle_node = upd_collapsed
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == Role::Button
                    && n.name().is_some_and(|s| {
                        s.contains("Probe details (1/2)") || s.contains("تفاصيل الفحص (1/2)")
                    })
            })
            .map(|(_, n)| n)
            .expect("Probed tweak card must expose a disclosure toggle button");
        assert_eq!(toggle_node.is_expanded(), Some(false));
        let collapsed_state_token = match lang {
            AppLang::English => "Collapsed",
            AppLang::Arabic => "مطوي",
        };
        assert!(
            toggle_node
                .name()
                .is_some_and(|s| s.contains(collapsed_state_token)),
            "Collapsed disclosure button name {:?} must include localized state {:?}",
            toggle_node.name(),
            collapsed_state_token
        );
        let bounds = toggle_node
            .bounds()
            .expect("Disclosure button must have bounds");
        assert!(
            (bounds.x1 - bounds.x0) >= 24.0 && (bounds.y1 - bounds.y0) >= 24.0,
            "Disclosure toggle button must meet >= 24x24 MIN_TARGET_SIZE"
        );

        // Expand inline probe details and verify st.detail & st.entries appear in tree
        app.set_probe_details_expanded("gamemode", true);
        let out_expanded = render_with_accesskit(&ctx, &mut app);
        let upd_expanded = out_expanded
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap();

        let toggle_expanded = upd_expanded
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == Role::Button
                    && n.name().is_some_and(|s| {
                        s.contains("Probe details (1/2)") || s.contains("تفاصيل الفحص (1/2)")
                    })
            })
            .map(|(_, n)| n)
            .expect("Disclosure toggle button must remain present when expanded");
        assert_eq!(toggle_expanded.is_expanded(), Some(true));
        let expanded_state_token = match lang {
            AppLang::English => "Expanded",
            AppLang::Arabic => "موسّع",
        };
        assert!(
            toggle_expanded
                .name()
                .is_some_and(|s| s.contains(expanded_state_token)),
            "Expanded disclosure button name {:?} must include localized state {:?}",
            toggle_expanded.name(),
            expanded_state_token
        );

        assert!(
            upd_expanded
                .nodes
                .iter()
                .any(|(_, n)| n.name().is_some_and(|s| s.contains(probe_detail))),
            "Expanded probe panel must render st.detail inline ({:?})",
            lang
        );
        assert!(
            upd_expanded
                .nodes
                .iter()
                .any(|(_, n)| n.name().is_some_and(|s| s.contains(probe_target))),
            "Expanded probe panel must render per-key st.entries inline ({:?})",
            lang
        );

        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(upd_expanded, "Expanded probe details");
        }
    }
}

#[test]
fn test_preset_tooltips_visible_on_keyboard_focus_without_hover() {
    let mut app = TweakToolApp::new_without_background_workers();
    let ctx = egui::Context::default();

    for (lang, preset_btn_name, expected_tooltip_substr) in [
        (AppLang::English, "Balanced", "tweaks)"),
        (AppLang::Arabic, "المتوازن", "خيار)"),
    ] {
        app.set_lang(lang);
        let warmup = render_with_accesskit(&ctx, &mut app);
        let upd = warmup.platform_output.accesskit_update.as_ref().unwrap();
        let (btn_node_id, btn_node) = upd
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::Button && n.name() == Some(preset_btn_name))
            .unwrap_or_else(|| panic!("Expected preset button {:?} ({:?})", preset_btn_name, lang));
        assert!(
            btn_node
                .description()
                .is_some_and(|d| d.contains(expected_tooltip_substr)),
            "Preset button must expose tooltip description in AccessKit ({:?})",
            lang
        );

        // Focus the preset button via keyboard/AccessKit Focus action with no pointer hover
        let raw_focus = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1080.0, 760.0),
            )),
            events: vec![
                egui::Event::PointerGone,
                egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target: *btn_node_id,
                    data: None,
                }),
            ],
            ..Default::default()
        };
        let _ = ctx.run(raw_focus, |ctx| {
            app.render_ui(ctx);
        });
        // Render one more frame with no pointer hover so the focus-triggered tooltip is laid out
        let raw_hold = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1080.0, 760.0),
            )),
            events: vec![egui::Event::PointerGone],
            ..Default::default()
        };
        let focused_out = ctx.run(raw_hold, |ctx| {
            app.render_ui(ctx);
        });
        let focused_upd = focused_out
            .platform_output
            .accesskit_update
            .expect("AccessKit update expected while focused");
        assert_eq!(
            focused_upd.focus, *btn_node_id,
            "Preset button {:?} must hold keyboard focus ({:?})",
            preset_btn_name, lang
        );
        assert!(
            focused_upd
                .nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Label
                    && n.name()
                        .is_some_and(|s| s.contains(expected_tooltip_substr))),
            "Focused preset button must display localized tooltip without pointer hover ({:?})",
            lang
        );
        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(&focused_upd, "Preset keyboard focus");
        }
    }
}

#[test]
fn test_dns_benchmark_and_timer_widgets_expose_bilingual_text_badges() {
    use win_tweak_core::network::DnsBenchmarkResult;
    use win_tweak_core::TimerResolutionInfo;

    let mut app = TweakToolApp::new_without_background_workers();
    let ctx = egui::Context::default();

    // 1. DNS Benchmark badges on Network tab
    app.set_active_tab(ActiveTab::Network);
    app.set_dns_benchmarks(Some(vec![
        DnsBenchmarkResult {
            id: "cloudflare".to_string(),
            name: "Cloudflare".to_string(),
            primary_ip: "1.1.1.1".to_string(),
            ping_ms: Some(11.4),
            reachable: true,
            supports_doh: true,
        },
        DnsBenchmarkResult {
            id: "google".to_string(),
            name: "Google".to_string(),
            primary_ip: "8.8.8.8".to_string(),
            ping_ms: Some(22.8),
            reachable: true,
            supports_doh: true,
        },
        DnsBenchmarkResult {
            id: "offline_dns".to_string(),
            name: "UnreachableDNS".to_string(),
            primary_ip: "198.51.100.1".to_string(),
            ping_ms: None,
            reachable: false,
            supports_doh: false,
        },
    ]));

    for (lang, expected_fastest, expected_offline) in [
        (AppLang::English, "[Fastest]", "[Offline]"),
        (AppLang::Arabic, "[الأسرع]", "[غير متصل]"),
    ] {
        app.set_lang(lang);
        let out = render_with_accesskit(&ctx, &mut app);
        let upd = out.platform_output.accesskit_update.as_ref().unwrap();
        assert!(
            upd.nodes
                .iter()
                .any(|(_, n)| n.name().is_some_and(|s| s.contains(expected_fastest))),
            "Fastest DNS server must include explicit text badge {:?} ({:?})",
            expected_fastest,
            lang
        );
        assert!(
            upd.nodes
                .iter()
                .any(|(_, n)| n.name().is_some_and(|s| s.contains(expected_offline))),
            "Offline DNS server must include explicit text badge {:?} ({:?})",
            expected_offline,
            lang
        );
        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(upd, "DNS benchmark badges");
        }
    }

    // 2. Anti-cheat Timer Resolution badges on Gaming tab
    app.set_active_tab(ActiveTab::Gaming);
    app.refresh_anticheat_audit();

    for (is_high_res, en_badge, ar_badge) in [
        (true, "[High-Res Active]", "[دقة عالية نشطة]"),
        (false, "[Standard]", "[قياسي]"),
    ] {
        app.set_timer_info(Some(TimerResolutionInfo {
            min_resolution_ms: 0.5,
            max_resolution_ms: 15.625,
            current_resolution_ms: if is_high_res { 0.5 } else { 15.625 },
            is_high_resolution: is_high_res,
        }));

        for (lang, expected_badge) in [(AppLang::English, en_badge), (AppLang::Arabic, ar_badge)] {
            app.set_lang(lang);
            let out = render_with_accesskit(&ctx, &mut app);
            let upd = out.platform_output.accesskit_update.as_ref().unwrap();
            assert!(
                upd.nodes
                    .iter()
                    .any(|(_, n)| n.name().is_some_and(|s| s.contains(expected_badge))),
                "Timer widget must expose explicit text badge {:?} ({:?})",
                expected_badge,
                lang
            );
            if lang == AppLang::Arabic {
                assert_no_arabic_presentation_forms_in_tree(upd, "Timer badge");
            }
        }
    }
}

#[test]
fn test_snapshot_cards_have_no_unnamed_wrappers_and_controls_expose_descriptions() {
    use win_tweak_core::SnapshotSummary;

    let mut app = TweakToolApp::new_without_background_workers();
    let ctx = egui::Context::default();

    app.set_snapshots_for_display(vec![SnapshotSummary {
        filename: "snapshot_2026_12_17.json".to_string(),
        path: std::path::PathBuf::from("snapshot_2026_12_17.json"),
        created_at: Some("2026-12-17T10:00:00Z".to_string()),
        version: Some(3),
        status: "Completed".to_string(),
        options: vec!["gamemode".to_string(), "telemetry".to_string()],
        restored_keys: vec!["telemetry".to_string()],
        pending_keys: vec!["gamemode".to_string()],
        error: None,
    }]);

    for lang in [AppLang::English, AppLang::Arabic] {
        app.set_lang(lang);

        // Snapshots view
        app.set_active_tab(ActiveTab::Restore);
        let out_snap = render_with_accesskit(&ctx, &mut app);
        let upd_snap = out_snap.platform_output.accesskit_update.as_ref().unwrap();

        for (_, btn) in upd_snap
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Button)
        {
            assert!(
                btn.name().is_some_and(|s| !s.trim().is_empty()),
                "Snapshot view must not contain unnamed Role::Button wrappers ({:?})",
                lang
            );
        }

        let snap_checkboxes: Vec<&Node> = upd_snap
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::CheckBox)
            .map(|(_, n)| n)
            .collect();
        assert_eq!(
            snap_checkboxes.len(),
            2,
            "Expected 2 snapshot option checkboxes ({:?})",
            lang
        );
        for cb in snap_checkboxes {
            assert!(
                cb.description().is_some_and(|d| !d.trim().is_empty()),
                "Snapshot checkbox {:?} must have a non-empty AccessKit description ({:?})",
                cb.name(),
                lang
            );
        }
        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(upd_snap, "Snapshots view");
        }

        // Repair view
        app.set_active_tab(ActiveTab::Repair);
        let out_repair = render_with_accesskit(&ctx, &mut app);
        let upd_repair = out_repair
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap();

        let repair_btns_with_desc = upd_repair
            .nodes
            .iter()
            .filter(|(_, n)| {
                n.role() == Role::Button
                    && n.name().is_some_and(|s| {
                        s.contains("Repair ") || s.contains("إصلاح ") || s.contains("فحص وإصلاح")
                    })
                    && n.description().is_some_and(|d| !d.trim().is_empty())
            })
            .count();
        assert_eq!(
            repair_btns_with_desc, 5,
            "All 5 repair action buttons must expose AccessKit descriptions ({:?})",
            lang
        );
        if lang == AppLang::Arabic {
            assert_no_arabic_presentation_forms_in_tree(upd_repair, "Repair view");
        }
    }
}

#[test]
fn test_rtl_landmark_mirroring_and_modal_header_direction() {
    let mut app = TweakToolApp::new_without_background_workers();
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
