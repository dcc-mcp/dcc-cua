use super::*;
use rstest::rstest;

#[rstest]
#[tokio::test]
async fn windows_endpoint_sessions_deliver_parallel_background_uia_without_raw_input() {
    let binary = std::env::var_os("DCC_CUA_E2E_BINARY")
        .map(PathBuf::from)
        .expect("DCC_CUA_E2E_BINARY must point to dcc-cua");
    let fixture_path = wpf_fixture();
    assert!(
        fixture_path.is_file(),
        "official CUA WPF fixture is missing: {}",
        fixture_path.display()
    );

    let mut fixture_reaper = ChildReaper::new();
    let mut fixture_pids = Vec::new();
    let mut fixture_state_dirs = Vec::new();
    for _ in 0..2 {
        let (pid, state_dir) = launch_wpf_fixture(&fixture_path, &mut fixture_reaper);
        fixture_pids.push(pid);
        fixture_state_dirs.push(state_dir);
    }

    let (mut clients, endpoint_directory) = start_endpoint_clients(
        &binary,
        &mut fixture_reaper,
        "windows-background-uia-parallel-e2e",
    )
    .await;
    let mut window_targets = Vec::new();
    for (index, pid) in fixture_pids.into_iter().enumerate() {
        let ready = client_request(
            &mut clients[index],
            "wait_for_window",
            json!({
                "query": {"process_id": pid, "on_screen_only": true},
                "timeout_ms": 30_000,
                "interval_ms": 100
            }),
        )
        .await;
        let window = first_window(&ready.value);
        let window_handle = window["window_id"].as_u64().expect("window id");
        eprintln!(
            "provider=dcc-cua runtime={} target_pid={pid} target_hwnd={window_handle}",
            env!("CARGO_PKG_VERSION")
        );
        window_targets.push((
            pid,
            window_handle,
            window["title"].as_str().expect("window title").to_owned(),
            window["app_name"]
                .as_str()
                .expect("window application")
                .to_owned(),
        ));
    }

    let mut sessions = Vec::new();
    for (index, (pid, window_handle, window_title, _)) in window_targets.iter().enumerate() {
        let session_id = "parallel-windows-background-session".to_owned();
        let grant_id = format!("windows-background-uia-grant-{index}");
        let opened = client_request(
            &mut clients[index],
            "open_session",
            json!({
                "session_id": session_id,
                "grant": {
                    "task_grant_id": grant_id,
                    "application_label": "WPF",
                    "process_id": pid,
                    "window_handle": window_handle,
                    "window_title": window_title,
                    "allow_raw_input": false,
                    "allow_session_escalation": false
                }
            }),
        )
        .await;
        windows_fixture_layout::assert_banner_visible(&opened.value);
        sessions.push((
            index,
            session_id,
            grant_id,
            opened.value["window_capability"]
                .as_str()
                .expect("window capability")
                .to_owned(),
            *window_handle,
        ));
    }
    windows_fixture_layout::arrange_wpf_frames(&mut clients, &sessions, &window_targets).await;

    // Keep a third
    // disposable fixture foreground while both background clients issue edits.
    let mut guard_reaper = ChildReaper::new();
    let (guard_pid, _guard_dir) = launch_wpf_fixture(&fixture_path, &mut guard_reaper);
    let ready = client_request(
        &mut clients[0],
        "wait_for_window",
        json!({"query": {"process_id": guard_pid, "on_screen_only": true}, "timeout_ms": 30_000}),
    )
    .await;
    let guard_window = first_window(&ready.value)["window_id"].as_u64().unwrap();
    assert!(
        window_targets
            .iter()
            .all(|(pid, hwnd, ..)| *pid != guard_pid && *hwnd != guard_window)
    );
    let cursor_position = || {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut point = POINT::default();
        assert_ne!(unsafe { GetCursorPos(&mut point) }, 0);
        (point.x, point.y)
    };
    let mut edits = Vec::new();
    for (index, (client_index, session_id, grant_id, capability, _)) in sessions.iter().enumerate()
    {
        let scope = json!({
            "session_id": session_id,
            "task_grant_id": grant_id,
            "window_capability": capability,
        });
        let client = &mut clients[*client_index];
        let mut request = scope.clone();
        request["max_nodes"] = json!(1_000);
        request["max_depth"] = json!(20);
        let initial_snapshot =
            client_request(client, "accessibility_snapshot", request.clone()).await;
        assert_eq!(initial_snapshot.value["root"]["backend"], "windows_uia");
        let mut find = scope.clone();
        find["query"] = json!({"text": "chk-agreed", "max_results": 1});
        let initial_found = client_request(client, "find", find).await;
        let initial_checkbox = &initial_found.value["matches"][0];
        assert_eq!(
            initial_checkbox["checked"], false,
            "WPF checkbox did not start unchecked: {initial_checkbox}"
        );

        // Run the two concurrent actions from opposite initial states. Each
        // process then has a distinct expected post-state, so delivery to the
        // wrong scoped fixture cannot satisfy the final assertions.
        if index == 0 {
            let mut action = semantic_locator(initial_checkbox);
            action["action"] = json!("toggle");
            action["input_kind"] = json!("semantic");
            action["intent"] = json!("ordinary_edit");
            action["delivery_mode"] = json!("background");
            let mut prepared = scope.clone();
            prepared["observation_id"] = initial_snapshot.value["observation_id"].clone();
            prepared["accessibility_state_id"] =
                initial_snapshot.value["accessibility_state_id"].clone();
            prepared["action"] = action;
            prepared["capture_after"] = json!(false);
            let seeded = client_request(client, "execute_action", prepared).await;
            assert_eq!(seeded.value["success"], true, "{}", seeded.value);
        }

        let snapshot = client_request(client, "accessibility_snapshot", request).await;
        assert_eq!(snapshot.value["root"]["backend"], "windows_uia");
        let mut find = scope.clone();
        find["query"] = json!({"text": "chk-agreed", "max_results": 1});
        let found = client_request(client, "find", find).await;
        let checkbox = &found.value["matches"][0];
        assert_eq!(
            checkbox["checked"],
            index == 0,
            "scoped WPF checkbox seed state is wrong: {checkbox}"
        );
        let mut action = semantic_locator(checkbox);
        action["action"] = json!("toggle");
        action["input_kind"] = json!("semantic");
        action["intent"] = json!("ordinary_edit");
        action["delivery_mode"] = json!("background");
        let mut request = scope;
        request["observation_id"] = snapshot.value["observation_id"].clone();
        request["accessibility_state_id"] = snapshot.value["accessibility_state_id"].clone();
        request["action"] = action;
        request["capture_after"] = json!(false);
        edits.push((*client_index, request, index != 0));
    }
    assert_eq!((edits[0].0, edits[1].0), (0, 1));
    // Focus the disposable guard only after every target observation is ready.
    // This removes fixture startup defocus from the measured concurrent window.
    windows_activation::physically_focus_exact_window(guard_pid, guard_window);
    let guard_binding = windows_activation::foreground_window_binding()
        .expect("foreground binding must be readable before dispatch");
    assert_eq!(
        guard_binding
            .as_ref()
            .map(|binding| (binding.process_id, binding.window_handle)),
        Some((guard_pid, guard_window)),
        "isolated foreground fixture precondition is not established"
    );
    let cursor_before = cursor_position();
    assert_eq!(cursor_position(), cursor_before, "setup moved the cursor");
    let foreground_window = || unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as usize as u64
    };
    let (first, second, first_drift) = {
        let (left, right) = clients.split_at_mut(1);
        let started = Instant::now();
        let actions = async {
            tokio::join!(
                tokio::time::timeout(
                    Duration::from_secs(90),
                    left[0].request("execute_action", edits[0].1.clone())
                ),
                tokio::time::timeout(
                    Duration::from_secs(90),
                    right[0].request("execute_action", edits[1].1.clone())
                ),
            )
        };
        tokio::pin!(actions);
        let mut first_drift = None;
        let (first, second) = loop {
            let window = foreground_window();
            let cursor = cursor_position();
            if first_drift.is_none() && (window != guard_window || cursor != cursor_before) {
                first_drift = Some((started.elapsed(), window, cursor));
            }
            tokio::select! {
                results = &mut actions => break results,
                _ = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
        };
        (first, second, first_drift)
    };
    let final_state = (foreground_window(), cursor_position());
    let first_receipt = first
        .as_ref()
        .ok()
        .and_then(|result| result.as_ref().ok())
        .map(|response| &response.value["windows_uia"]);
    let second_receipt = second
        .as_ref()
        .ok()
        .and_then(|result| result.as_ref().ok())
        .map(|response| &response.value["windows_uia"]);
    assert!(
        first_drift.is_none() && final_state == (guard_window, cursor_before),
        "background isolation failed: expected_hwnd={guard_window:#x} cursor={cursor_before:?}, \
         first_drift={first_drift:?}, final={final_state:?}, \
         first_uia={first_receipt:?}, second_uia={second_receipt:?}"
    );
    let first = first
        .expect("first background request timed out")
        .expect("first background request failed");
    let second = second
        .expect("second background request timed out")
        .expect("second background request failed");
    for receipt in [first, second] {
        assert_eq!(receipt.value["success"], true, "{}", receipt.value);
        let evidence = &receipt.value["windows_uia"];
        assert_eq!(evidence["delivery_mode"], "background", "{evidence}");
        for field in [
            "focus_mutation_attempted",
            "foreground_changed",
            "cursor_moved",
        ] {
            assert_eq!(evidence[field], false, "{evidence}");
        }
    }
    for (index, (client_index, session_id, grant_id, capability, _)) in sessions.iter().enumerate()
    {
        let snapshot = client_request(
            &mut clients[*client_index],
            "accessibility_snapshot",
            json!({
                "session_id": session_id,
                "task_grant_id": grant_id,
                "window_capability": capability,
                "max_nodes": 1_000,
                "max_depth": 20,
            }),
        )
        .await;
        assert_eq!(snapshot.value["root"]["backend"], "windows_uia");
        let found = client_request(
            &mut clients[*client_index],
            "find",
            json!({
                "session_id": session_id,
                "task_grant_id": grant_id,
                "window_capability": capability,
                "query": {"text": "chk-agreed", "max_results": 1}
            }),
        )
        .await;
        let checkbox = &found.value["matches"][0];
        assert_eq!(
            checkbox["checked"], edits[index].2,
            "wrong background edit target: {checkbox}"
        );
    }
    windows_activation::assert_exact_foreground_window(guard_pid, guard_window);
    assert_eq!(cursor_position(), cursor_before);
    drop(guard_reaper);
    for (client_index, session_id, ..) in &sessions {
        client_request(
            &mut clients[*client_index],
            "stop_session",
            json!({"session_id": session_id}),
        )
        .await;
    }
    drop(clients);
    drop(fixture_reaper);
    drop(endpoint_directory);
}
