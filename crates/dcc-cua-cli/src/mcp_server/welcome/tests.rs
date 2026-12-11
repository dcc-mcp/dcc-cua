use super::recognition::{Decision, Gesture, ImageText, Line, Screen, next, normalize};
use rstest::rstest;
use serde_json::json;

fn observed(rows: &[(&str, f64, f64)]) -> ImageText {
    ImageText {
        width: 1000,
        height: 800,
        lines: rows
            .iter()
            .map(|(text, x, y)| Line {
                words: normalize(text),
                x: *x,
                y: *y,
            })
            .collect(),
    }
}

fn setup() -> ImageText {
    observed(&[
        ("Layout", 180., 12.),
        ("Modeling", 230., 12.),
        ("Quick Setup", 320., 360.),
        ("Language", 450., 390.),
        ("Theme", 450., 415.),
        ("Keymap", 450., 445.),
        ("Spacebar Action", 450., 475.),
        ("Continue", 500., 520.),
    ])
}

#[rstest]
fn recognizes_ordered_setup_and_refuses_a_duplicate_or_moved_button() {
    let mut image = setup();
    assert_eq!(
        image.decide("blender"),
        Decision::Act(Screen::BlenderSetup, Gesture::Click(500., 520.))
    );
    image.lines.last_mut().unwrap().y = 250.;
    assert_eq!(image.decide("blender"), Decision::Unknown);
    image.lines.push(Line {
        words: "continue".into(),
        x: 500.,
        y: 520.,
    });
    assert_eq!(image.decide("blender"), Decision::Unknown);
}

#[rstest]
#[case("Sign In")]
#[case("License Agreement")]
#[case("Save Changes")]
#[case("Anonymous Usage Statistics")]
#[case("Cancel")]
fn overlapping_protected_surface_prevents_input(#[case] text: &str) {
    let mut image = setup();
    image.lines.push(Line {
        words: normalize(text),
        x: 500.,
        y: 400.,
    });
    assert_eq!(image.decide("blender"), Decision::Handoff);
}

#[rstest]
fn unrelated_window_unknown_modal_and_project_choice_are_never_actions() {
    assert_eq!(setup().decide("maya"), Decision::Unknown);
    assert_eq!(
        observed(&[("Continue", 500., 400.)]).decide("blender"),
        Decision::Unknown
    );
    assert_eq!(
        observed(&[("Unreal Project Browser", 500., 40.)]).decide("ue"),
        Decision::Handoff
    );
}

#[rstest]
fn repeated_open_and_unconfirmed_transition_are_idempotent() {
    assert_eq!(Screen::BlenderSetup.name(), "blender_quick_setup");
    let setup = setup().decide("blender");
    assert_eq!(
        next(setup, Some(Screen::BlenderSplash), 1),
        Err("unexpected_transition")
    );
    assert!(
        dcc_cua_semantic_profiles::builtin_profile("houdini")
            .unwrap()
            .matches_window("houdinifx.exe", "Fixture - Houdini FX")
    );
    let splash = observed(&[
        ("New File", 280., 420.),
        ("Recent Files", 620., 420.),
        ("General", 280., 450.),
        ("2D Animation", 300., 470.),
        ("Sculpting", 300., 495.),
        ("Video Editing", 310., 520.),
        ("Layout", 120., 12.),
        ("Modeling", 180., 12.),
    ])
    .decide("blender");
    assert_eq!(next(setup, None, 0).unwrap().0, Screen::BlenderSetup);
    assert_eq!(
        next(setup, Some(Screen::BlenderSetup), 0),
        Err("transition_unverified")
    );
    assert_eq!(
        next(splash, Some(Screen::BlenderSetup), 1),
        Ok((Screen::BlenderSplash, Gesture::Escape))
    );
    assert_eq!(
        next(Decision::Workspace, Some(Screen::BlenderSplash), 2),
        Err("dismissed")
    );
    assert_eq!(
        next(Decision::Workspace, None, 0),
        Err("workspace_observed")
    );
    assert_eq!(next(splash, None, 0).unwrap().0, Screen::BlenderSplash);
    assert_eq!(next(splash, None, 2), Err("budget_exhausted"));
}

#[rstest]
fn product_specific_dismissal_controls_and_semantic_tutorial_identity() {
    let mut maya = observed(&[
        ("Recent Files", 100., 200.),
        ("Getting Started", 100., 240.),
        ("Learning", 100., 280.),
        ("Community", 100., 320.),
        ("Go to Maya", 800., 60.),
    ]);
    assert_eq!(
        maya.decide("maya"),
        Decision::Act(Screen::MayaHome, Gesture::Click(800., 60.))
    );
    maya.lines.pop();
    assert_eq!(maya.decide("maya"), Decision::Handoff);
    let houdini = observed(&[
        ("Houdini Foundations", 200., 140.),
        ("Learning Paths", 200., 220.),
        ("Content Library", 200., 300.),
        ("SideFX Labs", 200., 380.),
        ("Close", 350., 620.),
    ]);
    assert_eq!(
        houdini.decide("houdini"),
        Decision::Act(Screen::HoudiniStart, Gesture::Click(350., 620.))
    );
    let ue = observed(&[
        ("Welcome to Unreal Editor", 320., 150.),
        ("Tutorial", 300., 200.),
    ]);
    assert_eq!(
        ue.decide("ue"),
        Decision::Act(Screen::UnrealTutorial, Gesture::TutorialClose)
    );
    let button = json!({"role":"Button","name":"Close this Message","element_token":"current","enabled":true});
    let mut obs = json!({"accessibility_state_id":"fresh","root":{"elements":[button.clone()]}});
    assert_eq!(
        super::semantic_button(&obs, &["Close this Message"]),
        Some("current")
    );
    obs["root"]["elements"].as_array_mut().unwrap().push(button);
    assert_eq!(super::semantic_button(&obs, &["Close this Message"]), None);
}

#[cfg(windows)]
#[rstest]
#[ignore = "requires local, already recorded before.png and after.png exact-window fixtures"]
fn native_ocr_recognizes_recorded_blender_transition() {
    let directory = std::path::PathBuf::from(
        std::env::var_os("DCC_CUA_WELCOME_FIXTURES").expect("set local fixture directory"),
    );
    for (file, screen) in [
        ("before.png", Screen::BlenderSetup),
        ("after.png", Screen::BlenderSplash),
    ] {
        let image =
            super::windows::image_text(&std::fs::read(directory.join(file)).unwrap()).unwrap();
        assert!(
            matches!(image.decide("blender"),Decision::Act(s,_) if s==screen),
            "recognized screen differs for {file}"
        );
    }
}

#[cfg(windows)]
#[rstest]
fn native_welcome_workflows_do_not_overlap_and_release_on_drop() {
    let name = format!(r"Local\DCC-CUA.welcome.fixture.{}", uuid::Uuid::new_v4());
    let first = super::windows::WelcomeSlot::named(&name).unwrap();
    assert!(super::windows::WelcomeSlot::named(&name).is_err());
    drop(first);
    assert!(super::windows::WelcomeSlot::named(&name).is_ok());
}

#[cfg(windows)]
#[rstest]
#[ignore = "requires a local already recorded workspace after splash dismissal"]
fn native_ocr_verifies_ordered_recovery_and_repeated_workspace_observation() {
    let pair = std::path::PathBuf::from(
        std::env::var_os("DCC_CUA_WELCOME_FIXTURES").expect("set local fixture directory"),
    );
    let workspace = std::path::PathBuf::from(
        std::env::var_os("DCC_CUA_WELCOME_WORKSPACE").expect("set local workspace fixture"),
    );
    let mut pending = None;
    let mut actions = Vec::new();
    for frame in [
        pair.join("before.png"),
        pair.join("after.png"),
        workspace.clone(),
    ] {
        let image = super::windows::image_text(&std::fs::read(frame).unwrap()).unwrap();
        // The same genuine pixels do not match a different application's startup rule.
        assert_eq!(next(image.decide("houdini"), None, 0), Err("unrecognized"));
        match next(image.decide("blender"), pending, actions.len()) {
            Ok((screen, gesture)) => {
                pending = Some(screen);
                actions.push((screen, gesture));
            }
            Err(status) => {
                assert_eq!(status, "dismissed");
                pending = None;
            }
        }
    }
    // A new invocation on the same task has a fresh per-call action budget.
    let repeated = super::windows::image_text(&std::fs::read(workspace).unwrap()).unwrap();
    assert_eq!(
        next(repeated.decide("blender"), pending, 0),
        Err("workspace_observed")
    );
    assert!(matches!(
        actions.as_slice(),
        [
            (Screen::BlenderSetup, Gesture::Click(..)),
            (Screen::BlenderSplash, Gesture::Escape)
        ]
    ));
}

#[rstest]
#[tokio::test]
async fn welcome_is_discoverable_and_cannot_operate_without_a_task() {
    let mut server = super::super::TaskAuthorizationServer::automatic();
    let response = server
        .handle_rpc(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .await
        .unwrap();
    let tools = response["result"]["tools"].as_array().unwrap();
    let tool = tools
        .iter()
        .find(|t| t["name"] == "dismiss_welcome")
        .unwrap();
    assert_eq!(
        tool["inputSchema"]["required"],
        json!(["task_id", "profile"])
    );
    let rejected = server
        .handle_rpc(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
        "name":"dismiss_welcome","arguments":{"task_id":"missing-task","profile":"blender"}}}),
        )
        .await
        .unwrap();
    assert_eq!(rejected["result"]["isError"], true);
}

#[rstest]
fn localized_maya_home_requires_its_named_exit_and_navigation() {
    let mut image = observed(&[
        ("最 近", 80., 90.),
        ("快 速 入 门", 84., 130.),
        ("学习", 81., 170.),
        ("社 区", 82., 190.),
        ("转 到 Maya", 810., 65.),
    ]);
    assert_eq!(
        image.decide("maya"),
        Decision::Act(Screen::MayaHome, Gesture::Click(810., 65.))
    );
    image.lines[4].words = normalize("关闭");
    assert_ne!(
        image.decide("maya"),
        Decision::Act(Screen::MayaHome, Gesture::Click(810., 65.))
    );
    image.lines[4].words = normalize("转到 Maya");
    image.lines.push(Line {
        words: normalize("是否保存更改"),
        x: 500.,
        y: 360.,
    });
    assert_eq!(image.decide("maya"), Decision::Handoff);
}

#[rstest]
fn localized_unreal_chooser_and_generic_confirmation_receive_no_input() {
    let chooser = observed(&[
        ("虚 幻 项 目 浏 览 器", 500., 70.),
        ("最近打开的项目", 250., 90.),
        ("确定", 520., 410.),
    ]);
    assert_eq!(chooser.decide("ue"), Decision::Handoff);
    let generic = observed(&[("关闭", 40., 50.), ("确定", 70., 80.)]);
    assert_eq!(generic.decide("ue"), Decision::Handoff);
    let workspace = observed(&[
        ("大 纲", 760., 60.),
        ("细节", 760., 280.),
        ("内容侧滑菜单", 90., 750.),
    ]);
    assert_eq!(workspace.decide("ue"), Decision::Workspace);
}

#[rstest]
fn preparation_selects_only_the_actual_dcc_profile() {
    assert_eq!(
        super::supported_profile("blender.exe", "Fixture - Blender"),
        Some("blender")
    );
    assert_eq!(
        super::supported_profile("houdinifx.exe", "Fixture - Houdini FX"),
        Some("houdini")
    );
    assert_eq!(
        super::supported_profile("editor.exe", "Fixture - Blender"),
        None
    );
}

#[rstest]
#[tokio::test]
async fn workspace_preparation_on_a_read_only_task_returns_without_opening_a_host() {
    let mut server = super::super::TaskAuthorizationServer::automatic();
    let task=server.prepare_task(json!({
        "application_label":"fixture","target_process_id":42,"target_window_handle":7,
        "surface":"window","observation_mode":"pixels_only","allowed_methods":["get_window_state","snapshot"],"allowed_actions":[]
    })).unwrap();
    let answer = server
        .handle_rpc(
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"prepare_workspace","arguments":{"task_id":task["task_id"]}}}),
        )
        .await
        .unwrap();
    assert_eq!(
        answer["result"]["structuredContent"]["status"],
        "not_interactive"
    );
    assert!(
        server.proposals[task["task_id"].as_str().unwrap()]
            .session
            .is_none()
    );
}

#[cfg(windows)]
#[rstest]
#[ignore = "requires local Simplified Chinese OCR label fixtures"]
fn native_ocr_recognizes_localized_labels_without_generic_confirmation() {
    let dir = std::path::PathBuf::from(
        std::env::var_os("DCC_CUA_WELCOME_ZH_FIXTURES").expect("set local fixture directory"),
    );
    let maya =
        super::windows::image_text(&std::fs::read(dir.join("maya-home.synthetic.png")).unwrap())
            .unwrap();
    assert!(matches!(
        maya.decide("maya"),
        Decision::Act(Screen::MayaHome, Gesture::Click(..))
    ));
    let ue = super::windows::image_text(
        &std::fs::read(dir.join("unreal-browser.synthetic.png")).unwrap(),
    )
    .unwrap();
    assert_eq!(ue.decide("ue"), Decision::Handoff);
}
